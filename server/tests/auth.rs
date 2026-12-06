//! Local accounts end to end: setup, login, sessions, API keys, admin user
//! management, CSRF, and per-user isolation. Real router, real Postgres.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // test helpers

use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Request, StatusCode, header};
use hornbill_server::auth::rate_limit::LoginLimiter;
use hornbill_server::state::AuthSettings;
use hornbill_server::{AppState, Auth, app};
use hornbill_storage::LocalFs;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;

const PUBLIC_URL: &str = "https://hornbill.example.com";

fn state(pool: PgPool) -> AppState {
    AppState::new(pool, LocalFs::new(std::env::temp_dir()), Auth::Local)
}

fn local_app(pool: PgPool) -> Router {
    app(state(pool))
}

struct Reply {
    status: StatusCode,
    headers: HeaderMap,
    body: Value,
}

impl Reply {
    /// `hornbill_session=…` from `Set-Cookie`, ready to send back.
    fn session_cookie(&self) -> String {
        let set_cookie = self
            .headers
            .get(header::SET_COOKIE)
            .expect("Set-Cookie")
            .to_str()
            .unwrap();
        set_cookie.split(';').next().unwrap().to_owned()
    }
}

/// Credentials for one request.
#[derive(Default, Clone, Copy)]
struct As<'a> {
    cookie: Option<&'a str>,
    api_key: Option<&'a str>,
    origin: Option<&'a str>,
}

const ANON: As<'static> = As {
    cookie: None,
    api_key: None,
    origin: None,
};

fn cookie(cookie: &str) -> As<'_> {
    As {
        cookie: Some(cookie),
        ..As::default()
    }
}

async fn send(app: &Router, method: &str, uri: &str, who: As<'_>, body: Option<Value>) -> Reply {
    let mut request = Request::builder().method(method).uri(uri);
    if let Some(cookie) = who.cookie {
        request = request.header(header::COOKIE, cookie);
    }
    if let Some(key) = who.api_key {
        request = request.header("x-api-key", key);
    }
    if let Some(origin) = who.origin {
        request = request.header(header::ORIGIN, origin);
    }
    let body = match body {
        Some(json) => {
            request = request.header(header::CONTENT_TYPE, "application/json");
            Body::from(json.to_string())
        }
        None => Body::empty(),
    };
    let response = app
        .clone()
        .oneshot(request.body(body).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let body = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap()
    };
    Reply {
        status,
        headers,
        body,
    }
}

/// Run first-run setup and return the admin's session cookie.
async fn setup_admin(app: &Router) -> String {
    let reply = send(
        app,
        "POST",
        "/api/auth/setup",
        ANON,
        Some(json!({ "email": "Admin@Home.lan", "password": "admin-password", "displayName": "Admin" })),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    reply.session_cookie()
}

/// Admin creates a user; returns (user id, session cookie for that user).
async fn add_user(app: &Router, admin: &str, email: &str) -> (String, String) {
    let created = send(
        app,
        "POST",
        "/api/admin/users",
        cookie(admin),
        Some(json!({ "email": email, "password": "user-password", "displayName": "User" })),
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    let login = send(
        app,
        "POST",
        "/api/auth/login",
        ANON,
        Some(json!({ "email": email, "password": "user-password" })),
    )
    .await;
    assert_eq!(login.status, StatusCode::OK, "{}", login.body);
    (
        created.body["id"].as_str().unwrap().to_owned(),
        login.session_cookie(),
    )
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn first_run_setup_creates_the_admin_once(pool: PgPool) {
    let app = local_app(pool);

    let status = send(&app, "GET", "/api/auth/status", ANON, None).await;
    assert_eq!(
        status.body,
        json!({ "mode": "local", "setupRequired": true, "user": null })
    );

    let reply = send(
        &app,
        "POST",
        "/api/auth/setup",
        ANON,
        Some(json!({ "email": " Admin@Home.lan ", "password": "admin-password", "displayName": " Admin " })),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    assert_eq!(reply.body["email"], "admin@home.lan");
    assert_eq!(reply.body["displayName"], "Admin");
    assert_eq!(reply.body["isAdmin"], true);
    assert!(reply.body.get("passwordHash").is_none());
    let set_cookie = reply
        .headers
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap();
    for attribute in ["HttpOnly", "SameSite=Lax", "Secure", "Path=/"] {
        assert!(set_cookie.contains(attribute), "{set_cookie}");
    }
    let session = reply.session_cookie();

    let status = send(&app, "GET", "/api/auth/status", cookie(&session), None).await;
    assert_eq!(status.body["setupRequired"], false);
    assert_eq!(status.body["user"]["email"], "admin@home.lan");

    let again = send(
        &app,
        "POST",
        "/api/auth/setup",
        ANON,
        Some(json!({ "email": "evil@x.lan", "password": "evil-password", "displayName": "Evil" })),
    )
    .await;
    assert_eq!(again.status, StatusCode::CONFLICT, "setup only works once");
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn setup_validates_input(pool: PgPool) {
    let app = local_app(pool);
    for body in [
        json!({ "email": "not-an-email", "password": "long-enough", "displayName": "A" }),
        json!({ "email": "a@b.lan", "password": "short", "displayName": "A" }),
        json!({ "email": "a@b.lan", "password": "long-enough", "displayName": "  " }),
    ] {
        let reply = send(&app, "POST", "/api/auth/setup", ANON, Some(body.clone())).await;
        assert_eq!(
            reply.status,
            StatusCode::BAD_REQUEST,
            "{body} → {}",
            reply.body
        );
    }
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn login_logout_and_session_lifecycle(pool: PgPool) {
    let app = local_app(pool);
    setup_admin(&app).await;

    // Wrong password and unknown email look identical.
    let wrong = send(
        &app,
        "POST",
        "/api/auth/login",
        ANON,
        Some(json!({ "email": "admin@home.lan", "password": "nope-nope" })),
    )
    .await;
    let unknown = send(
        &app,
        "POST",
        "/api/auth/login",
        ANON,
        Some(json!({ "email": "ghost@home.lan", "password": "nope-nope" })),
    )
    .await;
    assert_eq!(wrong.status, StatusCode::UNAUTHORIZED);
    assert_eq!(unknown.status, StatusCode::UNAUTHORIZED);
    assert_eq!(wrong.body["detail"], unknown.body["detail"]);

    let login = send(
        &app,
        "POST",
        "/api/auth/login",
        ANON,
        Some(json!({ "email": "ADMIN@home.lan", "password": "admin-password" })),
    )
    .await;
    assert_eq!(login.status, StatusCode::OK, "{}", login.body);
    let session = login.session_cookie();

    assert_eq!(
        send(&app, "GET", "/api/auth/me", cookie(&session), None)
            .await
            .status,
        StatusCode::OK
    );
    assert_eq!(
        send(&app, "GET", "/api/projects", cookie(&session), None)
            .await
            .status,
        StatusCode::OK
    );
    assert_eq!(
        send(&app, "GET", "/api/projects", ANON, None).await.status,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        send(
            &app,
            "GET",
            "/api/projects",
            cookie("hornbill_session=forged"),
            None
        )
        .await
        .status,
        StatusCode::UNAUTHORIZED
    );

    let logout = send(&app, "POST", "/api/auth/logout", cookie(&session), None).await;
    assert_eq!(logout.status, StatusCode::NO_CONTENT);
    assert!(
        logout
            .headers
            .get(header::SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap()
            .contains("Max-Age=0")
    );
    assert_eq!(
        send(&app, "GET", "/api/projects", cookie(&session), None)
            .await
            .status,
        StatusCode::UNAUTHORIZED,
        "the old cookie is dead server-side"
    );
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn failed_logins_are_rate_limited(pool: PgPool) {
    let app = app(state(pool).with_login_limiter(LoginLimiter::new(2, Duration::from_secs(900))));
    setup_admin(&app).await;
    let attempt = |password: &'static str| {
        let app = app.clone();
        async move {
            send(
                &app,
                "POST",
                "/api/auth/login",
                ANON,
                Some(json!({ "email": "admin@home.lan", "password": password })),
            )
            .await
        }
    };
    assert_eq!(attempt("wrong-one").await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(attempt("wrong-two").await.status, StatusCode::UNAUTHORIZED);
    let limited = attempt("admin-password").await;
    assert_eq!(
        limited.status,
        StatusCode::TOO_MANY_REQUESTS,
        "even the right password waits"
    );
    let retry_after: u64 = limited.headers[header::RETRY_AFTER]
        .to_str()
        .unwrap()
        .parse()
        .unwrap();
    assert!(retry_after > 0 && retry_after <= 900);
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn admins_manage_users_and_others_cannot(pool: PgPool) {
    let app = local_app(pool);
    let admin = setup_admin(&app).await;
    let (kid_id, kid) = add_user(&app, &admin, "kid@home.lan").await;

    // Regular users can't reach admin endpoints.
    assert_eq!(
        send(&app, "GET", "/api/admin/users", cookie(&kid), None)
            .await
            .status,
        StatusCode::FORBIDDEN
    );
    let users = send(&app, "GET", "/api/admin/users", cookie(&admin), None).await;
    assert_eq!(users.body.as_array().unwrap().len(), 2);

    let duplicate = send(
        &app,
        "POST",
        "/api/admin/users",
        cookie(&admin),
        Some(json!({ "email": "KID@home.lan", "password": "whatever-1", "displayName": "Dup" })),
    )
    .await;
    assert_eq!(duplicate.status, StatusCode::CONFLICT);

    // Disabling signs the user out and blocks login.
    let path = format!("/api/admin/users/{kid_id}");
    let disabled = send(
        &app,
        "PATCH",
        &path,
        cookie(&admin),
        Some(json!({ "disabled": true })),
    )
    .await;
    assert_eq!(disabled.status, StatusCode::OK, "{}", disabled.body);
    assert_eq!(disabled.body["disabled"], true);
    assert_eq!(
        send(&app, "GET", "/api/auth/me", cookie(&kid), None)
            .await
            .status,
        StatusCode::UNAUTHORIZED
    );
    let blocked = send(
        &app,
        "POST",
        "/api/auth/login",
        ANON,
        Some(json!({ "email": "kid@home.lan", "password": "user-password" })),
    )
    .await;
    assert_eq!(blocked.status, StatusCode::UNAUTHORIZED);

    // Re-enable with a reset password.
    let reset = send(
        &app,
        "PATCH",
        &path,
        cookie(&admin),
        Some(json!({ "disabled": false, "password": "new-user-password" })),
    )
    .await;
    assert_eq!(reset.status, StatusCode::OK);
    let relogin = send(
        &app,
        "POST",
        "/api/auth/login",
        ANON,
        Some(json!({ "email": "kid@home.lan", "password": "new-user-password" })),
    )
    .await;
    assert_eq!(relogin.status, StatusCode::OK);

    // Guard rails on yourself.
    let me = send(&app, "GET", "/api/auth/me", cookie(&admin), None).await;
    let my_path = format!("/api/admin/users/{}", me.body["id"].as_str().unwrap());
    for body in [json!({ "disabled": true }), json!({ "isAdmin": false })] {
        let reply = send(&app, "PATCH", &my_path, cookie(&admin), Some(body)).await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST);
    }
    assert_eq!(
        send(&app, "DELETE", &my_path, cookie(&admin), None)
            .await
            .status,
        StatusCode::BAD_REQUEST
    );

    assert_eq!(
        send(&app, "DELETE", &path, cookie(&admin), None)
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        send(&app, "DELETE", &path, cookie(&admin), None)
            .await
            .status,
        StatusCode::NOT_FOUND
    );
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn change_password_keeps_this_session_only(pool: PgPool) {
    let app = local_app(pool);
    let first = setup_admin(&app).await;
    let second = send(
        &app,
        "POST",
        "/api/auth/login",
        ANON,
        Some(json!({ "email": "admin@home.lan", "password": "admin-password" })),
    )
    .await
    .session_cookie();

    let wrong = send(
        &app,
        "POST",
        "/api/auth/password",
        cookie(&first),
        Some(json!({ "currentPassword": "not-it-at-all", "newPassword": "brand-new-password" })),
    )
    .await;
    assert_eq!(wrong.status, StatusCode::FORBIDDEN);

    let changed = send(
        &app,
        "POST",
        "/api/auth/password",
        cookie(&first),
        Some(json!({ "currentPassword": "admin-password", "newPassword": "brand-new-password" })),
    )
    .await;
    assert_eq!(changed.status, StatusCode::NO_CONTENT, "{}", changed.body);
    assert_eq!(
        send(&app, "GET", "/api/auth/me", cookie(&first), None)
            .await
            .status,
        StatusCode::OK
    );
    assert_eq!(
        send(&app, "GET", "/api/auth/me", cookie(&second), None)
            .await
            .status,
        StatusCode::UNAUTHORIZED
    );
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn api_keys_authenticate_until_revoked(pool: PgPool) {
    let app = local_app(pool);
    let admin = setup_admin(&app).await;

    let created = send(
        &app,
        "POST",
        "/api/api-keys",
        cookie(&admin),
        Some(json!({ "name": "backup script" })),
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    let secret = created.body["secret"].as_str().unwrap().to_owned();
    assert!(secret.starts_with("hbk_"));
    assert!(secret.starts_with(created.body["key"]["prefix"].as_str().unwrap()));

    let with_key = As {
        api_key: Some(&secret),
        ..As::default()
    };
    assert_eq!(
        send(&app, "GET", "/api/projects", with_key, None)
            .await
            .status,
        StatusCode::OK
    );
    let listed = send(&app, "GET", "/api/api-keys", with_key, None).await;
    assert_eq!(listed.body[0]["name"], "backup script");
    assert!(
        listed.body[0].get("secret").is_none(),
        "secret is never shown again"
    );

    let bad = As {
        api_key: Some("hbk_wrong"),
        ..As::default()
    };
    assert_eq!(
        send(&app, "GET", "/api/projects", bad, None).await.status,
        StatusCode::UNAUTHORIZED
    );

    let id = created.body["key"]["id"].as_str().unwrap();
    let revoked = send(
        &app,
        "DELETE",
        &format!("/api/api-keys/{id}"),
        cookie(&admin),
        None,
    )
    .await;
    assert_eq!(revoked.status, StatusCode::NO_CONTENT);
    assert_eq!(
        send(&app, "GET", "/api/projects", with_key, None)
            .await
            .status,
        StatusCode::UNAUTHORIZED
    );
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn cookie_writes_must_come_from_the_public_origin(pool: PgPool) {
    let app = app(state(pool).with_auth_settings(AuthSettings {
        public_url: Some(PUBLIC_URL.to_owned()),
        ..AuthSettings::default()
    }));
    let admin = setup_admin(&app).await; // no cookie yet: not subject to the check
    let body = Some(json!({ "name": "Trip" }));

    let cross_site = As {
        cookie: Some(&admin),
        origin: Some("https://evil.example.com"),
        ..As::default()
    };
    assert_eq!(
        send(&app, "POST", "/api/projects", cross_site, body.clone())
            .await
            .status,
        StatusCode::FORBIDDEN
    );
    let no_origin = cookie(&admin);
    assert_eq!(
        send(&app, "POST", "/api/projects", no_origin, body.clone())
            .await
            .status,
        StatusCode::FORBIDDEN
    );
    let same_site = As {
        cookie: Some(&admin),
        origin: Some(PUBLIC_URL),
        ..As::default()
    };
    assert_eq!(
        send(&app, "POST", "/api/projects", same_site, body.clone())
            .await
            .status,
        StatusCode::CREATED
    );
    // Reads aren't checked.
    assert_eq!(
        send(&app, "GET", "/api/projects", no_origin, None)
            .await
            .status,
        StatusCode::OK
    );

    // API keys are never attached by browsers, so no origin is required.
    let key = send(
        &app,
        "POST",
        "/api/api-keys",
        same_site,
        Some(json!({ "name": "cli" })),
    )
    .await;
    let secret = key.body["secret"].as_str().unwrap().to_owned();
    let with_key = As {
        api_key: Some(&secret),
        ..As::default()
    };
    assert_eq!(
        send(&app, "POST", "/api/projects", with_key, body)
            .await
            .status,
        StatusCode::CREATED
    );
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn users_only_see_their_own_projects(pool: PgPool) {
    let app = local_app(pool);
    let admin = setup_admin(&app).await;
    let (_, mum) = add_user(&app, &admin, "mum@home.lan").await;

    let created = send(
        &app,
        "POST",
        "/api/projects",
        cookie(&mum),
        Some(json!({ "name": "Mum's trip" })),
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED);
    let path = format!("/api/projects/{}", created.body["id"].as_str().unwrap());

    assert_eq!(
        send(&app, "GET", &path, cookie(&mum), None).await.status,
        StatusCode::OK
    );
    assert_eq!(
        send(&app, "GET", &path, cookie(&admin), None).await.status,
        StatusCode::NOT_FOUND
    );
    let admin_list = send(&app, "GET", "/api/projects", cookie(&admin), None).await;
    assert_eq!(
        admin_list.body,
        json!([]),
        "admins don't see other people's projects either"
    );
}

#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
async fn dev_mode_reports_itself_and_needs_no_sign_in(pool: PgPool) {
    let user = hornbill_db::users::upsert_dev_user(&pool).await.unwrap();
    let app = app(AppState::new(
        pool,
        LocalFs::new(std::env::temp_dir()),
        Auth::Dev(user),
    ));
    let status = send(&app, "GET", "/api/auth/status", ANON, None).await;
    assert_eq!(status.body["mode"], "dev");
    assert_eq!(status.body["setupRequired"], false);
    assert_eq!(status.body["user"]["email"], "dev@hornbill.local");
    let login = send(
        &app,
        "POST",
        "/api/auth/login",
        ANON,
        Some(json!({ "email": "dev@hornbill.local", "password": "anything" })),
    )
    .await;
    assert_eq!(login.status, StatusCode::BAD_REQUEST);
}

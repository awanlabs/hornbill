//! Configuration for Hornbill binaries, read from `HORNBILL_*` environment
//! variables, plus tracing initialisation.
//!
//! | Variable | Default | Used by |
//! |---|---|---|
//! | `DATABASE_URL` | required | all |
//! | `HORNBILL_STORAGE_ROOT` | `./data` | all |
//! | `HORNBILL_BIND` | `0.0.0.0:3283` | server |
//! | `HORNBILL_AUTH_MODE` | `local` | server |
//! | `HORNBILL_PUBLIC_URL` | unset | server (enables the CSRF origin check) |
//! | `HORNBILL_COOKIE_SECURE` | `true` | server |
//! | `HORNBILL_MAX_UPLOAD_BYTES` | `21474836480` (20 GiB) | server |
//! | `HORNBILL_WORKER_ID` | `<role>-<hostname>` | workers |
//! | `HORNBILL_LOG_FORMAT` | `pretty` | all |
//! | `HORNBILL_ROLE` | — | image entrypoint; checked against the binary |
//! | `RUST_LOG` | `info` | all |

use std::net::SocketAddr;
use std::path::PathBuf;
use std::str::FromStr;

use hornbill_core::WorkerRole;
use thiserror::Error;

pub const DEFAULT_BIND: &str = "0.0.0.0:3283";
/// Largest accepted upload: 20 GiB (long 4K phone videos fit).
pub const DEFAULT_MAX_UPLOAD_BYTES: u64 = 20 * 1024 * 1024 * 1024;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ConfigError {
    #[error("{0} is required")]
    Missing(&'static str),
    #[error("{name} is invalid: {reason}")]
    Invalid { name: &'static str, reason: String },
    #[error("HORNBILL_ROLE is {configured:?} but this binary is the {binary} role")]
    RoleMismatch {
        configured: String,
        binary: WorkerRole,
    },
}

/// How the API authenticates requests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthMode {
    /// Local accounts: email + password, browser sessions, API keys.
    Local,
    /// Every request acts as a single local development user. Never expose
    /// a server running in this mode.
    Dev,
}

impl FromStr for AuthMode {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "local" => Ok(Self::Local),
            "dev" => Ok(Self::Dev),
            other => Err(format!("{other:?} (expected \"local\" or \"dev\")")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogFormat {
    Pretty,
    Json,
}

impl FromStr for LogFormat {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "pretty" => Ok(Self::Pretty),
            "json" => Ok(Self::Json),
            other => Err(format!("{other:?} (expected \"pretty\" or \"json\")")),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Config {
    pub role: WorkerRole,
    pub database_url: String,
    pub storage_root: PathBuf,
    pub bind: SocketAddr,
    pub auth_mode: AuthMode,
    pub worker_id: String,
    pub log_format: LogFormat,
    pub max_upload_bytes: u64,
    /// Public origin of the web app, e.g. `https://hornbill.example.com`.
    /// When set, cookie-authenticated writes must come from this origin.
    pub public_url: Option<String>,
    /// Mark the session cookie `Secure` (HTTPS only). Disable only for
    /// plain-HTTP setups other than localhost.
    pub cookie_secure: bool,
}

impl Config {
    /// Load configuration for the binary that runs `role`.
    pub fn from_env(role: WorkerRole) -> Result<Self, ConfigError> {
        Self::from_lookup(role, |name| std::env::var(name).ok())
    }

    /// Load configuration from any key/value source (used by tests).
    pub fn from_lookup(
        role: WorkerRole,
        lookup: impl Fn(&str) -> Option<String>,
    ) -> Result<Self, ConfigError> {
        let get = |name: &str| lookup(name).filter(|value| !value.is_empty());

        if let Some(configured) = get("HORNBILL_ROLE")
            && configured != role.as_str()
        {
            return Err(ConfigError::RoleMismatch {
                configured,
                binary: role,
            });
        }

        let database_url = get("DATABASE_URL").ok_or(ConfigError::Missing("DATABASE_URL"))?;
        let storage_root =
            get("HORNBILL_STORAGE_ROOT").map_or_else(|| PathBuf::from("./data"), PathBuf::from);
        let bind = parse(
            "HORNBILL_BIND",
            get("HORNBILL_BIND").as_deref().unwrap_or(DEFAULT_BIND),
        )?;
        let auth_mode = parse(
            "HORNBILL_AUTH_MODE",
            get("HORNBILL_AUTH_MODE").as_deref().unwrap_or("local"),
        )?;
        let log_format = parse(
            "HORNBILL_LOG_FORMAT",
            get("HORNBILL_LOG_FORMAT").as_deref().unwrap_or("pretty"),
        )?;
        let max_upload_bytes = match get("HORNBILL_MAX_UPLOAD_BYTES") {
            Some(value) => parse("HORNBILL_MAX_UPLOAD_BYTES", &value)?,
            None => DEFAULT_MAX_UPLOAD_BYTES,
        };
        let public_url = get("HORNBILL_PUBLIC_URL").map(|url| url.trim_end_matches('/').to_owned());
        let cookie_secure = match get("HORNBILL_COOKIE_SECURE").as_deref() {
            None | Some("true" | "1") => true,
            Some("false" | "0") => false,
            Some(other) => {
                return Err(ConfigError::Invalid {
                    name: "HORNBILL_COOKIE_SECURE",
                    reason: format!("{other:?} (expected true or false)"),
                });
            }
        };
        let worker_id = get("HORNBILL_WORKER_ID").unwrap_or_else(|| {
            let host = get("HOSTNAME").unwrap_or_else(|| "local".to_owned());
            format!("{role}-{host}")
        });

        Ok(Self {
            role,
            database_url,
            storage_root,
            bind,
            auth_mode,
            worker_id,
            log_format,
            max_upload_bytes,
            public_url,
            cookie_secure,
        })
    }
}

fn parse<T>(name: &'static str, value: &str) -> Result<T, ConfigError>
where
    T: FromStr,
    T::Err: ToString,
{
    value.parse().map_err(|err: T::Err| ConfigError::Invalid {
        name,
        reason: err.to_string(),
    })
}

/// Initialise the global tracing subscriber. Filter with `RUST_LOG`
/// (default `info`).
pub fn init_tracing(format: LogFormat) {
    use tracing_subscriber::EnvFilter;

    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let builder = tracing_subscriber::fmt().with_env_filter(filter);
    // `try_init` so tests that call this twice do not abort.
    let _ = match format {
        LogFormat::Pretty => builder.try_init(),
        LogFormat::Json => builder.json().try_init(),
    };
}

/// Resolves on Ctrl-C or SIGTERM (what Kubernetes sends on pod shutdown).
pub async fn shutdown_signal() {
    let ctrl_c = async {
        if let Err(err) = tokio::signal::ctrl_c().await {
            eprintln!("failed to listen for Ctrl-C: {err}");
            std::future::pending::<()>().await;
        }
    };
    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut signal) => {
                signal.recv().await;
            }
            Err(err) => {
                eprintln!("failed to listen for SIGTERM: {err}");
                std::future::pending::<()>().await;
            }
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        () = ctrl_c => {}
        () = terminate => {}
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn load(role: WorkerRole, vars: &[(&str, &str)]) -> Result<Config, ConfigError> {
        let map: HashMap<String, String> = vars
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        Config::from_lookup(role, |name| map.get(name).cloned())
    }

    #[test]
    fn applies_safe_defaults() {
        let config = load(
            WorkerRole::Server,
            &[("DATABASE_URL", "postgres://db/hornbill")],
        )
        .unwrap();
        assert_eq!(config.bind, DEFAULT_BIND.parse().unwrap());
        assert_eq!(
            config.auth_mode,
            AuthMode::Local,
            "real accounts by default"
        );
        assert!(config.cookie_secure);
        assert_eq!(config.public_url, None);
        assert_eq!(config.storage_root, PathBuf::from("./data"));
        assert_eq!(config.worker_id, "server-local");
        assert_eq!(config.max_upload_bytes, DEFAULT_MAX_UPLOAD_BYTES);
    }

    #[test]
    fn requires_database_url() {
        assert_eq!(
            load(WorkerRole::Media, &[]).unwrap_err(),
            ConfigError::Missing("DATABASE_URL")
        );
    }

    #[test]
    fn rejects_role_mismatch_and_bad_values() {
        let err = load(
            WorkerRole::Media,
            &[
                ("DATABASE_URL", "postgres://x"),
                ("HORNBILL_ROLE", "render"),
            ],
        )
        .unwrap_err();
        assert!(matches!(err, ConfigError::RoleMismatch { .. }));

        let err = load(
            WorkerRole::Server,
            &[
                ("DATABASE_URL", "postgres://x"),
                ("HORNBILL_AUTH_MODE", "open"),
            ],
        )
        .unwrap_err();
        assert!(matches!(
            err,
            ConfigError::Invalid {
                name: "HORNBILL_AUTH_MODE",
                ..
            }
        ));
    }
}

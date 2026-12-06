//! CSRF defence in depth: when the public URL is known, state-changing
//! requests authenticated by cookie must come from that origin.

/// Whether the request's `Origin` header is acceptable for `public_url`.
/// A missing `Origin` is rejected (browsers send it on cross-origin and
/// on all POST/PUT/PATCH/DELETE fetches).
#[must_use]
pub fn origin_allowed(origin: Option<&str>, public_url: &str) -> bool {
    let Some(origin) = origin else {
        return false;
    };
    normalise(origin) == normalise(public_url)
}

/// `scheme://host[:port]`, lowercase, default ports and trailing slash/path removed.
fn normalise(url: &str) -> String {
    let url = url.trim().to_ascii_lowercase();
    let (scheme, rest) = url.split_once("://").unwrap_or(("", url.as_str()));
    let authority = rest.split('/').next().unwrap_or_default();
    let authority = match (scheme, authority.rsplit_once(':')) {
        ("https", Some((host, "443"))) | ("http", Some((host, "80"))) => host,
        _ => authority,
    };
    format!("{scheme}://{authority}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_scheme_host_and_port() {
        let public = "https://hornbill.example.com/";
        assert!(origin_allowed(Some("https://hornbill.example.com"), public));
        assert!(origin_allowed(
            Some("https://HORNBILL.example.com:443"),
            public
        ));
        assert!(
            !origin_allowed(Some("http://hornbill.example.com"), public),
            "scheme"
        );
        assert!(!origin_allowed(Some("https://evil.example.com"), public));
        assert!(!origin_allowed(
            Some("https://hornbill.example.com.evil.com"),
            public
        ));
        assert!(!origin_allowed(None, public));
        assert!(origin_allowed(
            Some("http://localhost:3000"),
            "http://localhost:3000"
        ));
        assert!(!origin_allowed(
            Some("http://localhost:3001"),
            "http://localhost:3000"
        ));
    }
}

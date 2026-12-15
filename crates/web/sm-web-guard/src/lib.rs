//! Loopback `Host` and same-origin request guards for local web tools and APIs.
//!
//! A server bound to `127.0.0.1` is unreachable from the network, so what remains is another tab in
//! the user's own browser:
//!
//! - **DNS rebinding**: a page on an attacker's domain that resolves to `127.0.0.1` arrives with a
//!   non-loopback `Host` header. [`is_loopback_host`] and [`loopback_host`] refuse it.
//! - **Cross-site writes (CSRF)**: an HTML form or `fetch(..., { mode: "no-cors" })` sends a
//!   `POST` without a preflight. [`is_cross_site`] and [`same_origin`] refuse state-changing
//!   requests whose `Sec-Fetch-Site` or `Origin` header names another site, while still allowing
//!   command-line clients (`curl`, scripts) that send neither header.
//!
//! A server reachable from the LAN guards with a password instead, behind the `password` feature:
//! `PasswordGate` exchanges one for a bearer token, and `require_token` refuses a request without a
//! valid one. A read gate is open until its password is set; an admin gate is closed until then,
//! and never accepts a read token.

#[cfg(feature = "password")]
pub mod password;

#[cfg(feature = "password")]
pub use password::{
    Grant, LoginError, PasswordGate, WhenUnset, bearer_token, hash_password, require_token,
};

use std::net::{Ipv4Addr, Ipv6Addr};

use axum::extract::Request;
use axum::http::{HeaderMap, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

/// Returns whether a `Host` header value names the loopback interface: `localhost`, `127.0.0.0/8`,
/// or `[::1]`, with an optional `:port`.
#[must_use]
pub fn is_loopback_host(host: &str) -> bool {
    if let Some(rest) = host.strip_prefix('[') {
        let Some((addr, after)) = rest.split_once(']') else {
            return false;
        };
        if !after.is_empty() {
            let Some(port) = after.strip_prefix(':') else {
                return false;
            };
            if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
                return false;
            }
        }
        return addr.parse::<Ipv6Addr>().is_ok_and(|ip| ip.is_loopback());
    }

    let name = match host.rsplit_once(':') {
        Some((name, port)) => {
            if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
                return false;
            }
            name
        }
        None => host,
    };

    if name.eq_ignore_ascii_case("localhost") {
        return true;
    }
    name.parse::<Ipv4Addr>().is_ok_and(|ip| ip.is_loopback())
}

/// Returns whether a state-changing request appears to come from another site.
///
/// `GET`, `HEAD`, and `OPTIONS` are never considered cross-site because they do not change state.
/// For all other methods:
///
/// - If `Sec-Fetch-Site` is present, only `same-origin` and `none` are allowed.
/// - Otherwise, if `Origin` is present, its host must match the `Host` header (ignoring the
///   `http://` or `https://` scheme prefix).
/// - If neither header is present, the request is allowed (for CLI tools and scripts).
#[must_use]
pub fn is_cross_site(request: &Request) -> bool {
    is_cross_site_headers(request.method(), request.headers())
}

/// Header-only form of [`is_cross_site`] for callers that do not hold an [`axum::extract::Request`].
#[must_use]
pub fn is_cross_site_headers(method: &Method, headers: &HeaderMap) -> bool {
    if matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS) {
        return false;
    }
    if let Some(site) = headers.get("sec-fetch-site") {
        return match site.to_str() {
            Ok(value) => !matches!(value.trim(), "same-origin" | "none"),
            Err(_) => true,
        };
    }
    let Some(origin) = headers.get(header::ORIGIN) else {
        return false;
    };
    let Ok(origin) = origin.to_str() else {
        return true;
    };
    let host = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    origin
        .strip_prefix("http://")
        .or_else(|| origin.strip_prefix("https://"))
        != Some(host)
}

/// Axum middleware that refuses any request whose `Host` header is present and does not name the
/// loopback interface.
pub async fn loopback_host(request: Request, next: Next) -> Response {
    if let Some(host) = request.headers().get(header::HOST) {
        let allowed = host.to_str().is_ok_and(is_loopback_host);
        if !allowed {
            let label = host.to_str().unwrap_or("<non-utf8>");
            tracing::warn!(host = label, "refused a request for a non-loopback host");
            return plain_forbidden(format!("not served to {label}"));
        }
    }
    next.run(request).await
}

/// Axum middleware that refuses state-changing requests coming from another site.
pub async fn same_origin(request: Request, next: Next) -> Response {
    if is_cross_site(&request) {
        tracing::warn!(
            path = %request.uri().path(),
            "refused a state-changing request that came from another site"
        );
        return plain_forbidden("this request came from another site and was refused");
    }
    next.run(request).await
}

/// Axum middleware combining [`loopback_host`] and [`same_origin`].
pub async fn loopback_and_same_origin(request: Request, next: Next) -> Response {
    if let Some(host) = request.headers().get(header::HOST) {
        let allowed = host.to_str().is_ok_and(is_loopback_host);
        if !allowed {
            let label = host.to_str().unwrap_or("<non-utf8>");
            tracing::warn!(host = label, "refused a request for a non-loopback host");
            return plain_forbidden(format!("not served to {label}"));
        }
    }
    if is_cross_site(&request) {
        tracing::warn!(
            path = %request.uri().path(),
            "refused a state-changing request that came from another site"
        );
        return plain_forbidden("this request came from another site and was refused");
    }
    next.run(request).await
}

fn plain_forbidden(message: impl Into<String>) -> Response {
    (
        StatusCode::FORBIDDEN,
        [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        message.into(),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    use axum::Router;
    use axum::body::Body;
    use axum::http::Request as HttpRequest;
    use axum::routing::{get, post};
    use tower::ServiceExt;

    #[test]
    fn loopback_hosts_are_recognized_and_others_rejected() {
        for host in [
            "127.0.0.1",
            "127.0.0.1:7370",
            "localhost",
            "LOCALHOST:7370",
            "[::1]",
            "[::1]:7370",
            "127.4.5.6:1",
        ] {
            assert!(is_loopback_host(host), "expected loopback: {host}");
        }
        for host in [
            "",
            "evil.example",
            "evil.example:7370",
            "192.168.1.2:7370",
            "localhost.example.com",
            "127.0.0.1.nip.io",
            "[fe80::1]:7370",
            "127.0.0.1:",
            "127.0.0.1:abc",
            "[::1]extra",
            "[::1]:",
            "[::1]:abc",
            "[::1",
        ] {
            assert!(!is_loopback_host(host), "expected non-loopback: {host}");
        }
    }

    #[test]
    fn cross_site_check_allows_safe_methods_and_same_origin_writes() {
        let mut headers = HeaderMap::new();
        headers.insert("sec-fetch-site", "cross-site".parse().unwrap());
        assert!(!is_cross_site_headers(&Method::GET, &headers));
        assert!(!is_cross_site_headers(&Method::HEAD, &headers));
        assert!(!is_cross_site_headers(&Method::OPTIONS, &headers));
        assert!(is_cross_site_headers(&Method::POST, &headers));

        for allowed in ["same-origin", "none", " same-origin "] {
            let mut headers = HeaderMap::new();
            headers.insert("sec-fetch-site", allowed.parse().unwrap());
            assert!(
                !is_cross_site_headers(&Method::POST, &headers),
                "expected allowed for {allowed}"
            );
        }

        for refused in ["cross-site", "same-site", ""] {
            let mut headers = HeaderMap::new();
            headers.insert("sec-fetch-site", refused.parse().unwrap());
            assert!(
                is_cross_site_headers(&Method::POST, &headers),
                "expected refused for {refused}"
            );
        }
    }

    #[test]
    fn cross_site_falls_back_to_origin_against_host() {
        // Neither Sec-Fetch-Site nor Origin: CLI client, allowed.
        assert!(!is_cross_site_headers(&Method::POST, &HeaderMap::new()));

        let mut matching = HeaderMap::new();
        matching.insert(header::HOST, "127.0.0.1:8178".parse().unwrap());
        matching.insert(header::ORIGIN, "http://127.0.0.1:8178".parse().unwrap());
        assert!(!is_cross_site_headers(&Method::POST, &matching));

        let mut mismatched = HeaderMap::new();
        mismatched.insert(header::HOST, "127.0.0.1:8178".parse().unwrap());
        mismatched.insert(header::ORIGIN, "https://evil.example".parse().unwrap());
        assert!(is_cross_site_headers(&Method::POST, &mismatched));
    }

    #[tokio::test]
    async fn middleware_enforces_host_and_origin_guards() {
        let app = Router::new()
            .route("/", get(|| async { "ok" }))
            .route("/write", post(|| async { "ok" }))
            .layer(axum::middleware::from_fn(loopback_and_same_origin));

        // Good loopback GET
        let resp = app
            .clone()
            .oneshot(
                HttpRequest::builder()
                    .uri("/")
                    .header(header::HOST, "127.0.0.1:8178")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        // Non-loopback Host refused
        let resp = app
            .clone()
            .oneshot(
                HttpRequest::builder()
                    .uri("/")
                    .header(header::HOST, "evil.example:8178")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::FORBIDDEN);

        // Cross-site POST refused
        let resp = app
            .clone()
            .oneshot(
                HttpRequest::builder()
                    .method(Method::POST)
                    .uri("/write")
                    .header(header::HOST, "localhost:8178")
                    .header("sec-fetch-site", "cross-site")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::FORBIDDEN);

        // Same-origin POST allowed
        let resp = app
            .oneshot(
                HttpRequest::builder()
                    .method(Method::POST)
                    .uri("/write")
                    .header(header::HOST, "localhost:8178")
                    .header("sec-fetch-site", "same-origin")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
    }
}

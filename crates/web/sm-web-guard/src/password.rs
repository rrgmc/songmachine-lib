//! A password exchanged for a bearer token, one [`PasswordGate`] per access level.
//!
//! The threat model is a home LAN: a guest with the Wi-Fi password, not a determined attacker. A
//! gate holds one optional password, stored only as an `argon2` hash, and exchanges it for a token
//! that carries its own scope and expiry and is verified by recomputation:
//!
//! - **There is no token table.** A token is `sm1.<scope>.<expiry>.<nonce>.<mac>`, the MAC being
//!   HMAC-SHA256 keyed on the stored hash, over the scope, the epoch, the expiry and the nonce.
//!   Nothing is held per session, and a restart keeps every client signed in.
//! - **Changing the password ends every token issued against the old one**, because the hash is the
//!   key. [`PasswordGate::set_epoch`] ends them all without changing the password.
//! - **A token opens only the gate whose scope it names.** The scope is inside the signed message,
//!   so a read token is refused by an admin gate even where both happen to share a password.
//! - **Logins are rate-limited per address and for the gate as a whole**, before the password is
//!   checked, so a flood costs the caller the wait rather than our CPU.
//!
//! What a gate does with no password set is its [`WhenUnset`]: a read gate is open, an admin gate is
//! closed.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use argon2::Argon2;
use argon2::password_hash::phc::PasswordHash;
use argon2::password_hash::{PasswordHasher, PasswordVerifier};
use axum::extract::{Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use ctutils::CtEq;
use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;

/// How long an admin token stays valid.
pub const ADMIN_TOKEN_TTL: Duration = Duration::from_secs(12 * 60 * 60);

/// Failed logins allowed from one address inside [`RATE_WINDOW`].
pub const MAX_FAILED_LOGINS: u32 = 5;

/// Failed logins allowed from every address together inside [`RATE_WINDOW`].
///
/// On a LAN source addresses cost nothing, so the per-address budget alone does not bound guessing.
pub const MAX_FAILED_LOGINS_GLOBAL: u32 = 20;

/// The window over which failures are counted.
pub const RATE_WINDOW: Duration = Duration::from_secs(60);

/// The scope a read token names.
pub const READ_SCOPE: &str = "read";

/// The scope an admin token names.
pub const ADMIN_SCOPE: &str = "admin";

/// The one token format this build issues and accepts. Signed, so a later format cannot be made to
/// verify by relabelling this one.
const TOKEN_VERSION: &str = "sm1";

/// Bytes of random nonce in a token.
const NONCE_BYTES: usize = 16;

/// Bytes of MAC kept in a token: 128 bits.
const MAC_BYTES: usize = 16;

/// What a gate does while no password is set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WhenUnset {
    /// Every request passes. Reading a library nobody protected.
    Open,
    /// Every request is refused. Changing anything always needs a password.
    Closed,
}

/// A successful login.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grant {
    /// The bearer token. Opaque to a client.
    pub token: String,
    /// Seconds until it stops working, or `None` for a token that lasts until the password or the
    /// epoch changes.
    ///
    /// A duration rather than a timestamp, so a client need not trust the server's clock.
    pub expires_in_secs: Option<u64>,
}

/// Why a login failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LoginError {
    /// No password is set, so there is nothing to log in with. On an open gate nothing is needed.
    #[error("no password is set")]
    NotConfigured,
    /// Wrong password.
    #[error("incorrect password")]
    Rejected,
    /// Too many recent failures, from this address or from everywhere.
    #[error("too many attempts; try again in {retry_after_secs}s")]
    RateLimited {
        /// When to try again.
        retry_after_secs: u64,
    },
    /// The stored hash could not be parsed: a corrupt settings file.
    #[error("the stored password hash is unreadable")]
    BadStoredHash,
}

/// Why a password could not be hashed.
#[derive(Debug, thiserror::Error)]
#[error("the password could not be hashed: {0}")]
pub struct HashError(String);

/// Hashes a password for storage: Argon2id at the crate's default parameters, with a salt drawn
/// from OS entropy.
///
/// # Errors
///
/// When `argon2` refuses the input or the OS gives no entropy.
pub fn hash_password(password: &str) -> Result<String, HashError> {
    Argon2::default()
        .hash_password(password.as_bytes())
        .map(|hash| hash.to_string())
        .map_err(|error| HashError(error.to_string()))
}

/// Pulls a bearer token out of an `Authorization` header value. The scheme is case-insensitive.
#[must_use]
pub fn bearer_token(value: &str) -> Option<&str> {
    let (scheme, token) = value.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("bearer") {
        return None;
    }
    let token = token.trim();
    (!token.is_empty()).then_some(token)
}

/// One access level's password, and the tokens it issues.
///
/// Share it as an `Arc<PasswordGate>`: every method takes `&self`, so the password and epoch can
/// change while the server runs.
#[derive(Debug)]
pub struct PasswordGate {
    scope: &'static str,
    when_unset: WhenUnset,
    /// PHC-format `argon2` hash. It doubles as the HMAC key.
    hash: RwLock<Option<String>>,
    epoch: RwLock<u64>,
    ttl: Option<Duration>,
    attempts: Mutex<HashMap<IpAddr, Attempts>>,
    everywhere: Mutex<Attempts>,
}

impl PasswordGate {
    /// A gate for `scope`, with no password set.
    ///
    /// # Panics
    ///
    /// If `scope` is empty or holds a `.`, which would break the token's shape.
    #[must_use]
    pub fn new(scope: &'static str, when_unset: WhenUnset, ttl: Option<Duration>) -> Self {
        assert!(
            !scope.is_empty() && !scope.contains('.'),
            "a gate's scope must be non-empty and hold no `.`"
        );
        Self {
            scope,
            when_unset,
            hash: RwLock::new(None),
            epoch: RwLock::new(0),
            ttl,
            attempts: Mutex::new(HashMap::new()),
            everywhere: Mutex::new(Attempts::new()),
        }
    }

    /// The read level: open while no password is set, and its tokens last until the password or the
    /// epoch changes, so a client can keep one.
    #[must_use]
    pub fn read() -> Self {
        Self::new(READ_SCOPE, WhenUnset::Open, None)
    }

    /// The admin level: closed while no password is set, and its tokens last [`ADMIN_TOKEN_TTL`].
    #[must_use]
    pub fn admin() -> Self {
        Self::new(ADMIN_SCOPE, WhenUnset::Closed, Some(ADMIN_TOKEN_TTL))
    }

    /// Sets the stored hash, as loaded from settings. Chainable.
    #[must_use]
    pub fn with_hash(self, hash: Option<String>) -> Self {
        self.set_hash(hash);
        self
    }

    /// Sets the epoch, as loaded from settings. Chainable.
    #[must_use]
    pub fn with_epoch(self, epoch: u64) -> Self {
        self.set_epoch(epoch);
        self
    }

    /// Overrides the token lifetime; `None` is a token with no expiry. Chainable.
    #[must_use]
    pub fn with_ttl(mut self, ttl: Option<Duration>) -> Self {
        self.ttl = ttl;
        self
    }

    /// The scope this gate's tokens name.
    #[must_use]
    pub fn scope(&self) -> &'static str {
        self.scope
    }

    /// Sets or clears the password hash for this run. Every token issued before stops verifying.
    pub fn set_hash(&self, hash: Option<String>) {
        *self
            .hash
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = hash;
    }

    /// Whether a password is set.
    #[must_use]
    pub fn is_set(&self) -> bool {
        self.read_hash().is_some()
    }

    /// Whether every request passes: no password is set and the gate is [`WhenUnset::Open`].
    #[must_use]
    pub fn is_open(&self) -> bool {
        self.when_unset == WhenUnset::Open && !self.is_set()
    }

    /// The current epoch.
    #[must_use]
    pub fn epoch(&self) -> u64 {
        *self
            .epoch
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Replaces the epoch, ending every outstanding token without changing the password.
    pub fn set_epoch(&self, epoch: u64) {
        *self
            .epoch
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = epoch;
    }

    /// Exchanges the password for a token.
    ///
    /// # Errors
    ///
    /// [`LoginError::NotConfigured`] with no password set, [`LoginError::RateLimited`] once either
    /// failure budget is spent, [`LoginError::Rejected`] for a wrong password, and
    /// [`LoginError::BadStoredHash`] for an unreadable stored hash.
    pub fn login(&self, from: IpAddr, password: &str) -> Result<Grant, LoginError> {
        let Some(stored) = self.read_hash() else {
            return Err(LoginError::NotConfigured);
        };
        if let Some(retry_after_secs) = self.throttled_for(from) {
            return Err(LoginError::RateLimited { retry_after_secs });
        }
        let parsed = PasswordHash::new(&stored).map_err(|_| LoginError::BadStoredHash)?;
        if Argon2::default()
            .verify_password(password.as_bytes(), &parsed)
            .is_err()
        {
            self.record_failure(from);
            return Err(LoginError::Rejected);
        }
        self.lock_attempts().remove(&from);
        self.issue().ok_or(LoginError::NotConfigured)
    }

    /// Mints a token without checking a password, for the server's own trusted surfaces and tests.
    /// `None` with no password set.
    #[must_use]
    pub fn issue(&self) -> Option<Grant> {
        let stored = self.read_hash()?;
        let expires_at = self
            .ttl
            .map_or(0, |ttl| now_secs().saturating_add(ttl.as_secs()).max(1));
        let nonce = random_hex(NONCE_BYTES);
        let mac = sign(&stored, self.scope, self.epoch(), expires_at, &nonce);
        Some(Grant {
            token: format!("{TOKEN_VERSION}.{}.{expires_at}.{nonce}.{mac}", self.scope),
            expires_in_secs: self.ttl.map(|ttl| ttl.as_secs()),
        })
    }

    /// Whether a token is currently valid for this gate. With no password set, no token is.
    #[must_use]
    pub fn verify(&self, token: &str) -> bool {
        let Some(stored) = self.read_hash() else {
            return false;
        };
        let Some((scope, expires_at, nonce, presented)) = split_token(token) else {
            return false;
        };
        if scope != self.scope || (expires_at != 0 && expires_at <= now_secs()) {
            return false;
        }
        let expected = sign(&stored, self.scope, self.epoch(), expires_at, nonce);
        expected.as_bytes().ct_eq(presented.as_bytes()).into()
    }

    /// Whether a request carrying this token (or none) passes: the gate is open, or the token
    /// verifies.
    #[must_use]
    pub fn allows(&self, token: Option<&str>) -> bool {
        self.is_open() || token.is_some_and(|token| self.verify(token))
    }

    /// [`Self::allows`], reading the token from an `Authorization: Bearer` header.
    #[must_use]
    pub fn allows_headers(&self, headers: &HeaderMap) -> bool {
        let token = headers
            .get(header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(bearer_token);
        self.allows(token)
    }

    fn read_hash(&self) -> Option<String> {
        self.hash
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// Seconds the caller must wait, if either budget is spent; the longer of the two.
    fn throttled_for(&self, from: IpAddr) -> Option<u64> {
        let mine = self
            .lock_attempts()
            .get(&from)
            .and_then(|a| a.locked_for(MAX_FAILED_LOGINS));
        let global = self
            .everywhere
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .locked_for(MAX_FAILED_LOGINS_GLOBAL);
        match (mine, global) {
            (Some(mine), Some(global)) => Some(mine.max(global)),
            (some, None) | (None, some) => some,
        }
    }

    /// Counts a failure against the address and the gate, dropping addresses whose window has
    /// closed so the map stays bounded.
    fn record_failure(&self, from: IpAddr) {
        {
            let mut attempts = self.lock_attempts();
            attempts.entry(from).or_insert_with(Attempts::new).record();
            attempts.retain(|_, a| !a.window_closed());
        }
        self.everywhere
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .record();
    }

    fn lock_attempts(&self) -> std::sync::MutexGuard<'_, HashMap<IpAddr, Attempts>> {
        self.attempts
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// Axum middleware that refuses a request the gate does not allow, with `401` and
/// `WWW-Authenticate: Bearer`.
///
/// ```
/// use std::sync::Arc;
///
/// use axum::Router;
/// use axum::routing::get;
/// use sm_web_guard::{PasswordGate, require_token};
///
/// let read = Arc::new(PasswordGate::read());
/// let app: Router = Router::new()
///     .route("/songs", get(|| async { "ok" }))
///     .layer(axum::middleware::from_fn_with_state(read, require_token));
/// ```
pub async fn require_token(
    State(gate): State<Arc<PasswordGate>>,
    request: Request,
    next: Next,
) -> Response {
    if gate.allows_headers(request.headers()) {
        return next.run(request).await;
    }
    tracing::debug!(
        scope = gate.scope(),
        path = %request.uri().path(),
        "refused a request without a valid token"
    );
    (
        StatusCode::UNAUTHORIZED,
        [
            (header::WWW_AUTHENTICATE, "Bearer"),
            (header::CONTENT_TYPE, "text/plain; charset=utf-8"),
        ],
        "this needs a password",
    )
        .into_response()
}

/// Failure bookkeeping for one address, or for the gate as a whole.
#[derive(Debug, Clone, Copy)]
struct Attempts {
    count: u32,
    window_started: Instant,
}

impl Attempts {
    fn new() -> Self {
        Self {
            count: 0,
            window_started: Instant::now(),
        }
    }

    /// Seconds left of a lockout, if `budget` is spent and the window is still open. Rounded up, so
    /// "try again in 0s" is never reported while still locked out.
    fn locked_for(&self, budget: u32) -> Option<u64> {
        let elapsed = self.window_started.elapsed();
        (self.count >= budget && elapsed < RATE_WINDOW)
            .then(|| (RATE_WINDOW - elapsed).as_secs() + 1)
    }

    fn record(&mut self) {
        if self.window_closed() {
            self.count = 0;
            self.window_started = Instant::now();
        }
        self.count += 1;
    }

    fn window_closed(&self) -> bool {
        self.window_started.elapsed() >= RATE_WINDOW
    }
}

/// Seconds since the Unix epoch, saturating at 0 before it.
fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// The hex MAC over one token's parameters.
fn sign(key: &str, scope: &str, epoch: u64, expires_at: u64, nonce: &str) -> String {
    let mut mac =
        Hmac::<Sha256>::new_from_slice(key.as_bytes()).expect("HMAC accepts a key of any length");
    mac.update(
        format!("sm-web-guard-{TOKEN_VERSION}|{scope}|{epoch}|{expires_at}|{nonce}").as_bytes(),
    );
    hex(&mac.finalize().into_bytes()[..MAC_BYTES])
}

/// Splits `sm1.<scope>.<expiry>.<nonce>.<mac>` into its parts.
fn split_token(token: &str) -> Option<(&str, u64, &str, &str)> {
    let mut parts = token.split('.');
    let version = parts.next()?;
    let scope = parts.next()?;
    let expires_at = parts.next()?.parse::<u64>().ok()?;
    let nonce = parts.next()?;
    let mac = parts.next()?;
    if version != TOKEN_VERSION || parts.next().is_some() || nonce.is_empty() || mac.is_empty() {
        return None;
    }
    Some((scope, expires_at, nonce, mac))
}

/// Random bytes, hex-encoded.
///
/// # Panics
///
/// If the OS will not produce entropy: a guessable token is worse than a refused login.
fn random_hex(bytes: usize) -> String {
    let mut buffer = vec![0_u8; bytes];
    getrandom::fill(&mut buffer).expect("the OS must be able to produce entropy for a token");
    hex(&buffer)
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        // Writing to a String cannot fail.
        let _ = write!(out, "{byte:02x}");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::net::Ipv4Addr;

    use axum::Router;
    use axum::body::Body;
    use axum::http::Request as HttpRequest;
    use axum::routing::get;
    use tower::ServiceExt;

    const LOCALHOST: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);

    fn read_gate(password: &str) -> PasswordGate {
        PasswordGate::read().with_hash(Some(hash_password(password).expect("hashing works")))
    }

    fn app(gate: Arc<PasswordGate>) -> Router {
        Router::new()
            .route("/songs", get(|| async { "ok" }))
            .layer(axum::middleware::from_fn_with_state(gate, require_token))
    }

    async fn status(app: Router, token: Option<&str>) -> StatusCode {
        let mut request = HttpRequest::builder()
            .uri("/songs")
            .header(header::HOST, "127.0.0.1:8177");
        if let Some(token) = token {
            request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
        }
        app.oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap()
            .status()
    }

    #[tokio::test]
    async fn read_is_open_while_no_password_is_set() {
        let gate = Arc::new(PasswordGate::read());
        assert!(gate.is_open());
        assert_eq!(status(app(gate.clone()), None).await, StatusCode::OK);
        assert_eq!(
            gate.login(LOCALHOST, "anything"),
            Err(LoginError::NotConfigured)
        );
    }

    #[test]
    fn admin_is_closed_while_no_password_is_set() {
        let gate = PasswordGate::admin();
        assert!(!gate.is_open());
        assert!(!gate.allows(None));
        assert!(gate.issue().is_none());
    }

    #[tokio::test]
    async fn read_password_refuses_without_a_token_and_accepts_with_one() {
        let gate = Arc::new(read_gate("open sesame"));
        assert!(!gate.is_open());
        assert_eq!(
            status(app(gate.clone()), None).await,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            status(app(gate.clone()), Some("sm1.read.0.00.00")).await,
            StatusCode::UNAUTHORIZED
        );

        let grant = gate
            .login(LOCALHOST, "open sesame")
            .expect("right password");
        assert_eq!(grant.expires_in_secs, None, "a read token is kept");
        assert!(grant.token.starts_with("sm1.read.0."));
        assert_eq!(
            status(app(gate.clone()), Some(&grant.token)).await,
            StatusCode::OK
        );
    }

    #[test]
    fn wrong_password_is_rejected_and_a_token_from_another_password_refused() {
        let gate = read_gate("open sesame");
        assert_eq!(
            gate.login(LOCALHOST, "close sesame"),
            Err(LoginError::Rejected)
        );

        let other = read_gate("another password");
        let foreign = other.issue().expect("a password is set");
        assert!(!gate.verify(&foreign.token));

        // Changing the password ends the tokens issued against the old one.
        let mine = gate.issue().expect("a password is set");
        assert!(gate.verify(&mine.token));
        gate.set_hash(Some(hash_password("a new one").expect("hashing works")));
        assert!(!gate.verify(&mine.token));
    }

    #[test]
    fn read_token_is_not_an_admin_token_even_under_one_password() {
        let hash = hash_password("shared").expect("hashing works");
        let read = PasswordGate::read().with_hash(Some(hash.clone()));
        let admin = PasswordGate::admin().with_hash(Some(hash));

        let read_token = read.issue().expect("set").token;
        assert!(read.verify(&read_token));
        assert!(!admin.verify(&read_token));
        assert!(!admin.allows(Some(&read_token)));

        // Relabelling the scope breaks the MAC.
        let relabelled = read_token.replacen(".read.", ".admin.", 1);
        assert!(!admin.verify(&relabelled));

        // And the other way: an admin token opens no read gate.
        let admin_token = admin.issue().expect("set").token;
        assert!(admin.verify(&admin_token));
        assert!(!read.verify(&admin_token));
    }

    #[test]
    fn epoch_ends_every_token_and_expiry_is_honoured() {
        let gate = read_gate("pw");
        let grant = gate.issue().expect("set");
        gate.set_epoch(1);
        assert!(!gate.verify(&grant.token));

        let expiring = read_gate("pw").with_ttl(Some(Duration::from_secs(60)));
        let grant = expiring.issue().expect("set");
        assert_eq!(grant.expires_in_secs, Some(60));
        assert!(expiring.verify(&grant.token));
        let (_, expires_at, nonce, _) = split_token(&grant.token).unwrap();
        let stale_at = now_secs() - 1;
        let stale_mac = sign(
            expiring.read_hash().as_deref().unwrap(),
            READ_SCOPE,
            0,
            stale_at,
            nonce,
        );
        assert!(expires_at > stale_at);
        assert!(!expiring.verify(&format!("sm1.read.{stale_at}.{nonce}.{stale_mac}")));
    }

    #[test]
    fn tokens_are_unique() {
        let gate = read_gate("pw");
        let first = gate.issue().unwrap().token;
        let second = gate.issue().unwrap().token;
        assert_ne!(first, second);
    }

    #[test]
    fn logins_are_rate_limited_per_address() {
        let gate = read_gate("pw");
        // Recorded directly: five wrong argon2 verifies would only slow the test.
        for _ in 0..MAX_FAILED_LOGINS {
            gate.record_failure(LOCALHOST);
        }
        assert!(matches!(
            gate.login(LOCALHOST, "pw"),
            Err(LoginError::RateLimited { .. })
        ));
        let elsewhere = IpAddr::V4(Ipv4Addr::new(127, 0, 0, 2));
        assert!(gate.login(elsewhere, "pw").is_ok());
    }

    #[test]
    fn bearer_scheme_is_case_insensitive() {
        assert_eq!(bearer_token("Bearer abc"), Some("abc"));
        assert_eq!(bearer_token("bearer  abc "), Some("abc"));
        assert_eq!(bearer_token("Basic abc"), None);
        assert_eq!(bearer_token("Bearer "), None);
    }

    #[test]
    fn unreadable_stored_hash_is_reported() {
        let gate = PasswordGate::read().with_hash(Some("not a hash".to_owned()));
        assert_eq!(gate.login(LOCALHOST, "pw"), Err(LoginError::BadStoredHash));
    }
}

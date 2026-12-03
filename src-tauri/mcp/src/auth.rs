//! Single-user OAuth rules for the remote MCP endpoint (pure: no HTTP here).
//!
//! One owner, one passphrase. Claude registers itself as a public client, the owner approves
//! with the passphrase, and Claude gets a short-lived access token plus a rotating refresh
//! token. Only SHA-256 digests of tokens are stored.

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use argon2::Argon2;
use argon2::password_hash::phc::PasswordHash;
use argon2::password_hash::{PasswordHasher, PasswordVerifier};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

pub const CLAUDE_CALLBACK: &str = "https://claude.ai/api/mcp/auth_callback";
pub const CODE_TTL_SECS: i64 = 300;
pub const ACCESS_TTL_SECS: i64 = 3600;
pub const REFRESH_TTL_SECS: i64 = 30 * 24 * 3600;
/// Wrong passphrases in a row before the authorize page locks.
pub const MAX_FAILURES: u32 = 5;
pub const LOCKOUT_SECS: i64 = 15 * 60;
/// Registered clients kept; the oldest is dropped beyond this.
pub const MAX_CLIENTS: usize = 50;
pub const MIN_PASSPHRASE_CHARS: usize = 12;

const STATE_FILE: &str = "oauth.json";

/// Argon2id PHC string with a random salt.
pub fn hash_passphrase(passphrase: &str) -> Result<String, String> {
    Argon2::default()
        .hash_password(passphrase.as_bytes())
        .map(|h| h.to_string())
        .map_err(|e| format!("could not hash the passphrase: {e}"))
}

/// Verifies against a PHC string (the comparison is constant-time inside argon2).
pub fn verify_passphrase(phc: &str, passphrase: &str) -> bool {
    match PasswordHash::new(phc) {
        Ok(parsed) => Argon2::default()
            .verify_password(passphrase.as_bytes(), &parsed)
            .is_ok(),
        Err(_) => false,
    }
}

/// The `hash-passphrase` subcommand refuses anything shorter than 12 characters.
pub fn check_new_passphrase(passphrase: &str) -> Result<(), String> {
    if passphrase.chars().count() < MIN_PASSPHRASE_CHARS {
        return Err(format!(
            "the passphrase must be at least {MIN_PASSPHRASE_CHARS} characters long"
        ));
    }
    Ok(())
}

/// base64url(sha256(verifier)) without padding (RFC 7636, S256).
pub fn pkce_s256(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

fn sha256_hex(s: &str) -> String {
    hex_of(&Sha256::digest(s.as_bytes()))
}

fn hex_of(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn random_token() -> String {
    let mut buf = [0u8; 32];
    rand::rng().fill_bytes(&mut buf);
    URL_SAFE_NO_PAD.encode(buf)
}

fn ct_eq(a: &str, b: &str) -> bool {
    a.as_bytes().ct_eq(b.as_bytes()).into()
}

#[derive(Debug, Clone)]
pub struct AuthConfig {
    pub resource: String,
    pub issuer: String,
    pub passphrase_hash: String,
    pub redirect_uris: Vec<String>,
}

impl AuthConfig {
    /// `redirect_uris` defaults to Claude's callback.
    pub fn new(resource: String, issuer: String, passphrase_hash: String) -> AuthConfig {
        AuthConfig {
            resource,
            issuer,
            passphrase_hash,
            redirect_uris: vec![CLAUDE_CALLBACK.to_string()],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Client {
    pub client_id: String,
    pub redirect_uris: Vec<String>,
    pub client_name: Option<String>,
    pub created: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issued {
    pub access_token: String,
    pub refresh_token: String,
    pub expires_in: i64,
}

#[derive(Debug, PartialEq)]
pub enum AuthError {
    InvalidRequest(String),
    /// A redirect URI that is not on the allowed list (registration).
    InvalidRedirectUri,
    InvalidClient,
    InvalidGrant,
    UnsupportedGrantType,
    AccessDenied,
    LockedOut {
        retry_after: i64,
    },
    Io(String),
}

#[derive(Debug, Clone)]
pub struct AuthorizeRequest {
    pub client_id: String,
    pub redirect_uri: String,
    pub response_type: String,
    pub code_challenge: String,
    pub code_challenge_method: String,
    pub state: Option<String>,
    pub resource: Option<String>,
    pub scope: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Access,
    Refresh,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct TokenRecord {
    /// sha256 of the token, hex.
    hash: String,
    client_id: String,
    kind: Kind,
    expires: i64,
    pair: String,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
struct Stored {
    /// sha256 of the configured passphrase hash; a change revokes everything.
    passphrase_fp: String,
    clients: Vec<Client>,
    tokens: Vec<TokenRecord>,
}

struct PendingCode {
    client_id: String,
    redirect_uri: String,
    challenge: String,
    resource: String,
    expires: i64,
}

pub struct AuthState {
    config: AuthConfig,
    path: PathBuf,
    stored: Stored,
    codes: HashMap<String, PendingCode>,
    failures: u32,
    last_failure: i64,
    now: Box<dyn Fn() -> i64 + Send + Sync>,
}

impl AuthState {
    /// Loads `<state_dir>/oauth.json`. If the stored passphrase-hash fingerprint differs from
    /// the configured one, every token and client is dropped.
    pub fn open(
        state_dir: &Path,
        config: AuthConfig,
        now: impl Fn() -> i64 + Send + Sync + 'static,
    ) -> Result<AuthState, AuthError> {
        std::fs::create_dir_all(state_dir).map_err(io_err)?;
        let path = state_dir.join(STATE_FILE);
        let fp = sha256_hex(&config.passphrase_hash);
        let mut stored = match std::fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str::<Stored>(&text)
                .map_err(|e| AuthError::Io(format!("oauth.json is unreadable: {e}")))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Stored::default(),
            Err(e) => return Err(io_err(e)),
        };
        if stored.passphrase_fp != fp {
            stored = Stored {
                passphrase_fp: fp,
                ..Stored::default()
            };
        }
        let mut state = AuthState {
            config,
            path,
            stored,
            codes: HashMap::new(),
            failures: 0,
            last_failure: 0,
            now: Box::new(now),
        };
        state.save()?;
        Ok(state)
    }

    pub fn config(&self) -> &AuthConfig {
        &self.config
    }

    /// RFC 7591 dynamic registration of a public client.
    pub fn register(
        &mut self,
        redirect_uris: Vec<String>,
        client_name: Option<String>,
    ) -> Result<Client, AuthError> {
        if redirect_uris.is_empty() {
            return Err(AuthError::InvalidRequest("redirect_uris is empty".into()));
        }
        if redirect_uris
            .iter()
            .any(|u| !self.config.redirect_uris.contains(u))
        {
            return Err(AuthError::InvalidRedirectUri);
        }
        let client = Client {
            client_id: random_token(),
            redirect_uris,
            client_name,
            created: (self.now)(),
        };
        let backup = self.stored.clone();
        if self.stored.clients.len() >= MAX_CLIENTS {
            // Evict the oldest client that holds no live token; never touch tokens.
            let now = (self.now)();
            let victim = self.stored.clients.iter().position(|c| {
                !self
                    .stored
                    .tokens
                    .iter()
                    .any(|t| t.client_id == c.client_id && t.expires > now)
            });
            match victim {
                Some(i) => {
                    self.stored.clients.remove(i);
                }
                None => {
                    return Err(AuthError::InvalidRequest(
                        "too many registered clients".into(),
                    ));
                }
            }
        }
        self.stored.clients.push(client.clone());
        if let Err(e) = self.save() {
            self.stored = backup;
            return Err(e);
        }
        Ok(client)
    }

    /// Checks the request before the form is shown.
    pub fn check_authorize(&self, q: &AuthorizeRequest) -> Result<(), AuthError> {
        let client = self
            .stored
            .clients
            .iter()
            .find(|c| c.client_id == q.client_id)
            .ok_or(AuthError::InvalidClient)?;
        if !client.redirect_uris.contains(&q.redirect_uri) {
            return Err(AuthError::InvalidRequest(
                "redirect_uri is not registered".into(),
            ));
        }
        if q.response_type != "code" {
            return Err(AuthError::InvalidRequest(
                "response_type must be code".into(),
            ));
        }
        if q.code_challenge_method != "S256" {
            return Err(AuthError::InvalidRequest(
                "code_challenge_method must be S256".into(),
            ));
        }
        if q.code_challenge.is_empty() {
            return Err(AuthError::InvalidRequest(
                "code_challenge is missing".into(),
            ));
        }
        if let Some(r) = &q.resource
            && r != &self.config.resource
        {
            return Err(AuthError::InvalidRequest("resource does not match".into()));
        }
        Ok(())
    }

    /// The form was posted. Returns a single-use authorization code.
    pub fn approve(&mut self, q: &AuthorizeRequest, passphrase: &str) -> Result<String, AuthError> {
        self.check_authorize(q)?;
        let now = (self.now)();
        if self.failures >= MAX_FAILURES {
            let until = self.last_failure + LOCKOUT_SECS;
            if now < until {
                // A request during the lockout does not extend it.
                return Err(AuthError::LockedOut {
                    retry_after: until - now,
                });
            }
            self.failures = 0;
        }
        if !verify_passphrase(&self.config.passphrase_hash, passphrase) {
            self.failures += 1;
            self.last_failure = now;
            if self.failures >= MAX_FAILURES {
                return Err(AuthError::LockedOut {
                    retry_after: LOCKOUT_SECS,
                });
            }
            return Err(AuthError::AccessDenied);
        }
        self.failures = 0;
        self.codes.retain(|_, c| c.expires > now);
        let code = random_token();
        self.codes.insert(
            sha256_hex(&code),
            PendingCode {
                client_id: q.client_id.clone(),
                redirect_uri: q.redirect_uri.clone(),
                challenge: q.code_challenge.clone(),
                resource: self.config.resource.clone(),
                expires: now + CODE_TTL_SECS,
            },
        );
        Ok(code)
    }

    /// grant_type=authorization_code. The code is removed in every case.
    pub fn exchange_code(
        &mut self,
        client_id: &str,
        code: &str,
        redirect_uri: &str,
        code_verifier: &str,
        resource: Option<&str>,
    ) -> Result<Issued, AuthError> {
        let now = (self.now)();
        let pending = self.codes.remove(&sha256_hex(code));
        if !self.stored.clients.iter().any(|c| c.client_id == client_id) {
            return Err(AuthError::InvalidClient);
        }
        let pending = pending.ok_or(AuthError::InvalidGrant)?;
        if pending.expires <= now
            || pending.client_id != client_id
            || pending.redirect_uri != redirect_uri
            || !ct_eq(&pkce_s256(code_verifier), &pending.challenge)
            || pending.resource != self.config.resource
        {
            return Err(AuthError::InvalidGrant);
        }
        self.check_token_resource(resource)?;
        self.issue(client_id)
    }

    /// grant_type=refresh_token. Rotates: the old pair stops working.
    pub fn refresh(
        &mut self,
        client_id: &str,
        refresh_token: &str,
        resource: Option<&str>,
    ) -> Result<Issued, AuthError> {
        let now = (self.now)();
        if !self.stored.clients.iter().any(|c| c.client_id == client_id) {
            return Err(AuthError::InvalidClient);
        }
        self.check_token_resource(resource)?;
        let hash = sha256_hex(refresh_token);
        let rec = self
            .stored
            .tokens
            .iter()
            .find(|t| t.kind == Kind::Refresh && ct_eq(&t.hash, &hash))
            .cloned()
            .ok_or(AuthError::InvalidGrant)?;
        if rec.expires <= now || rec.client_id != client_id {
            return Err(AuthError::InvalidGrant);
        }
        let backup = self.stored.clone();
        self.stored.tokens.retain(|t| t.pair != rec.pair);
        match self.issue(client_id) {
            Ok(issued) => Ok(issued),
            Err(e) => {
                self.stored = backup;
                Err(e)
            }
        }
    }

    /// The bearer check for `/mcp`.
    pub fn check_access(&self, token: &str) -> bool {
        let now = (self.now)();
        let hash = sha256_hex(token);
        let mut ok = false;
        for t in &self.stored.tokens {
            let same = ct_eq(&t.hash, &hash);
            ok |= same && t.kind == Kind::Access && t.expires > now;
        }
        ok
    }

    fn check_token_resource(&self, resource: Option<&str>) -> Result<(), AuthError> {
        match resource {
            Some(r) if r != self.config.resource => {
                Err(AuthError::InvalidRequest("resource does not match".into()))
            }
            _ => Ok(()),
        }
    }

    fn issue(&mut self, client_id: &str) -> Result<Issued, AuthError> {
        let now = (self.now)();
        let access = random_token();
        let refresh = random_token();
        let pair = random_token();
        let backup = self.stored.clone();
        self.stored.tokens.push(TokenRecord {
            hash: sha256_hex(&access),
            client_id: client_id.to_string(),
            kind: Kind::Access,
            expires: now + ACCESS_TTL_SECS,
            pair: pair.clone(),
        });
        self.stored.tokens.push(TokenRecord {
            hash: sha256_hex(&refresh),
            client_id: client_id.to_string(),
            kind: Kind::Refresh,
            expires: now + REFRESH_TTL_SECS,
            pair,
        });
        if let Err(e) = self.save() {
            self.stored = backup;
            return Err(e);
        }
        Ok(Issued {
            access_token: access,
            refresh_token: refresh,
            expires_in: ACCESS_TTL_SECS,
        })
    }

    /// Prunes expired entries, then writes a temp file (0600) and renames it into place.
    fn save(&mut self) -> Result<(), AuthError> {
        let now = (self.now)();
        self.stored.tokens.retain(|t| t.expires > now);
        self.codes.retain(|_, c| c.expires > now);
        let json =
            serde_json::to_vec_pretty(&self.stored).map_err(|e| AuthError::Io(e.to_string()))?;
        let tmp = self.path.with_extension("json.tmp");
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = opts.open(&tmp).map_err(io_err)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(std::fs::Permissions::from_mode(0o600))
                .map_err(io_err)?;
        }
        file.write_all(&json).map_err(io_err)?;
        file.sync_all().map_err(io_err)?;
        std::fs::rename(&tmp, &self.path).map_err(io_err)
    }
}

fn io_err(e: std::io::Error) -> AuthError {
    AuthError::Io(e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicI64, Ordering};

    const PASS: &str = "correct horse battery";
    const RESOURCE: &str = "https://raspi.example/mcp";

    fn phc() -> &'static str {
        static H: OnceLock<String> = OnceLock::new();
        H.get_or_init(|| hash_passphrase(PASS).unwrap())
    }

    fn config() -> AuthConfig {
        AuthConfig::new(
            RESOURCE.into(),
            "https://raspi.example".into(),
            phc().into(),
        )
    }

    struct Fixture {
        dir: tempfile::TempDir,
        clock: Arc<AtomicI64>,
        auth: AuthState,
    }

    impl Fixture {
        fn new() -> Fixture {
            let dir = tempfile::tempdir().unwrap();
            let clock = Arc::new(AtomicI64::new(1_000_000));
            let auth = open(dir.path(), config(), &clock);
            Fixture { dir, clock, auth }
        }
        fn advance(&self, secs: i64) {
            self.clock.fetch_add(secs, Ordering::SeqCst);
        }
        fn client(&mut self) -> Client {
            self.auth
                .register(vec![CLAUDE_CALLBACK.into()], None)
                .unwrap()
        }
        fn code(&mut self, c: &Client) -> String {
            self.auth.approve(&request(c), PASS).unwrap()
        }
        fn tokens(&mut self) -> (Client, Issued) {
            let c = self.client();
            let code = self.code(&c);
            let t = self
                .auth
                .exchange_code(
                    &c.client_id,
                    &code,
                    CLAUDE_CALLBACK,
                    VERIFIER,
                    Some(RESOURCE),
                )
                .unwrap();
            (c, t)
        }
    }

    fn open(dir: &Path, config: AuthConfig, clock: &Arc<AtomicI64>) -> AuthState {
        let clock = clock.clone();
        AuthState::open(dir, config, move || clock.load(Ordering::SeqCst)).unwrap()
    }

    const VERIFIER: &str = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
    const CHALLENGE: &str = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";

    fn request(c: &Client) -> AuthorizeRequest {
        AuthorizeRequest {
            client_id: c.client_id.clone(),
            redirect_uri: CLAUDE_CALLBACK.into(),
            response_type: "code".into(),
            code_challenge: CHALLENGE.into(),
            code_challenge_method: "S256".into(),
            state: Some("st".into()),
            resource: Some(RESOURCE.into()),
            scope: None,
        }
    }

    #[test]
    fn passphrase_round_trip() {
        assert!(phc().starts_with("$argon2id$"));
        assert!(verify_passphrase(phc(), PASS));
        assert!(!verify_passphrase(phc(), "wrong passphrase!"));
        assert!(!verify_passphrase("not a phc string", PASS));
    }

    #[test]
    fn pkce_rfc7636_appendix_b_vector() {
        assert_eq!(pkce_s256(VERIFIER), CHALLENGE);
    }

    #[test]
    fn short_passphrase_is_refused() {
        assert!(check_new_passphrase("eleven char").is_err());
        assert!(check_new_passphrase("twelve chars").is_ok());
        assert!(check_new_passphrase("").is_err());
    }

    #[test]
    fn register_refuses_foreign_redirect() {
        let mut f = Fixture::new();
        let e = f
            .auth
            .register(vec!["https://evil.example/cb".into()], None);
        assert_eq!(e.unwrap_err(), AuthError::InvalidRedirectUri);
        let e = f.auth.register(vec![], None);
        assert!(matches!(e, Err(AuthError::InvalidRequest(_))));
    }

    #[test]
    fn register_accepts_claude_callback() {
        let mut f = Fixture::new();
        let c = f
            .auth
            .register(vec![CLAUDE_CALLBACK.into()], Some("Claude".into()))
            .unwrap();
        assert_eq!(c.redirect_uris, vec![CLAUDE_CALLBACK.to_string()]);
        assert!(!c.client_id.is_empty());
    }

    #[test]
    fn authorize_check_refusals() {
        let mut f = Fixture::new();
        let c = f.client();
        assert_eq!(f.auth.check_authorize(&request(&c)), Ok(()));

        let mut q = request(&c);
        q.client_id = "unknown".into();
        assert_eq!(f.auth.check_authorize(&q), Err(AuthError::InvalidClient));

        let mut q = request(&c);
        q.redirect_uri = "https://evil.example/cb".into();
        assert!(matches!(
            f.auth.check_authorize(&q),
            Err(AuthError::InvalidRequest(_))
        ));

        let mut q = request(&c);
        q.code_challenge_method = "plain".into();
        assert!(matches!(
            f.auth.check_authorize(&q),
            Err(AuthError::InvalidRequest(_))
        ));

        let mut q = request(&c);
        q.code_challenge = String::new();
        assert!(matches!(
            f.auth.check_authorize(&q),
            Err(AuthError::InvalidRequest(_))
        ));

        let mut q = request(&c);
        q.resource = Some("https://other.example/mcp".into());
        assert!(matches!(
            f.auth.check_authorize(&q),
            Err(AuthError::InvalidRequest(_))
        ));

        let mut q = request(&c);
        q.response_type = "token".into();
        assert!(matches!(
            f.auth.check_authorize(&q),
            Err(AuthError::InvalidRequest(_))
        ));

        let mut q = request(&c);
        q.resource = None;
        assert_eq!(f.auth.check_authorize(&q), Ok(()));
    }

    #[test]
    fn code_works_once() {
        let mut f = Fixture::new();
        let c = f.client();
        let code = f.code(&c);
        let first = f.auth.exchange_code(
            &c.client_id,
            &code,
            CLAUDE_CALLBACK,
            VERIFIER,
            Some(RESOURCE),
        );
        assert!(first.is_ok());
        let second = f.auth.exchange_code(
            &c.client_id,
            &code,
            CLAUDE_CALLBACK,
            VERIFIER,
            Some(RESOURCE),
        );
        assert_eq!(second, Err(AuthError::InvalidGrant));
    }

    #[test]
    fn code_expires_after_five_minutes() {
        let mut f = Fixture::new();
        let c = f.client();
        let code = f.code(&c);
        f.advance(CODE_TTL_SECS + 1);
        let r = f
            .auth
            .exchange_code(&c.client_id, &code, CLAUDE_CALLBACK, VERIFIER, None);
        assert_eq!(r, Err(AuthError::InvalidGrant));
    }

    #[test]
    fn code_still_valid_just_inside_ttl() {
        let mut f = Fixture::new();
        let c = f.client();
        let code = f.code(&c);
        f.advance(CODE_TTL_SECS - 1);
        assert!(
            f.auth
                .exchange_code(&c.client_id, &code, CLAUDE_CALLBACK, VERIFIER, None)
                .is_ok()
        );
    }

    #[test]
    fn code_with_wrong_verifier_fails_and_is_gone() {
        let mut f = Fixture::new();
        let c = f.client();
        let code = f.code(&c);
        let bad =
            f.auth
                .exchange_code(&c.client_id, &code, CLAUDE_CALLBACK, "wrong-verifier", None);
        assert_eq!(bad, Err(AuthError::InvalidGrant));
        let again = f
            .auth
            .exchange_code(&c.client_id, &code, CLAUDE_CALLBACK, VERIFIER, None);
        assert_eq!(again, Err(AuthError::InvalidGrant));
    }

    #[test]
    fn code_for_a_different_client_fails_and_is_gone() {
        let mut f = Fixture::new();
        let c = f.client();
        let other = f.client();
        let code = f.code(&c);
        let bad = f
            .auth
            .exchange_code(&other.client_id, &code, CLAUDE_CALLBACK, VERIFIER, None);
        assert_eq!(bad, Err(AuthError::InvalidGrant));
        let again = f
            .auth
            .exchange_code(&c.client_id, &code, CLAUDE_CALLBACK, VERIFIER, None);
        assert_eq!(again, Err(AuthError::InvalidGrant));
    }

    #[test]
    fn code_with_a_different_redirect_uri_fails_and_is_gone() {
        let mut f = Fixture::new();
        let c = f.client();
        let code = f.code(&c);
        let bad = f.auth.exchange_code(
            &c.client_id,
            &code,
            "https://evil.example/cb",
            VERIFIER,
            None,
        );
        assert_eq!(bad, Err(AuthError::InvalidGrant));
        let again = f
            .auth
            .exchange_code(&c.client_id, &code, CLAUDE_CALLBACK, VERIFIER, None);
        assert_eq!(again, Err(AuthError::InvalidGrant));
    }

    #[test]
    fn exchange_with_wrong_resource_is_refused() {
        let mut f = Fixture::new();
        let c = f.client();
        let code = f.code(&c);
        let r = f.auth.exchange_code(
            &c.client_id,
            &code,
            CLAUDE_CALLBACK,
            VERIFIER,
            Some("https://other.example/mcp"),
        );
        assert!(matches!(r, Err(AuthError::InvalidRequest(_))));
    }

    #[test]
    fn access_token_checks() {
        let mut f = Fixture::new();
        let (_, t) = f.tokens();
        assert_eq!(t.expires_in, ACCESS_TTL_SECS);
        assert!(f.auth.check_access(&t.access_token));
        assert!(!f.auth.check_access("random text"));
        assert!(
            !f.auth.check_access(&t.refresh_token),
            "a refresh token is not a bearer"
        );
        f.advance(ACCESS_TTL_SECS + 1);
        assert!(!f.auth.check_access(&t.access_token));
    }

    #[test]
    fn refresh_rotates_and_revokes_old_pair() {
        let mut f = Fixture::new();
        let (c, old) = f.tokens();
        let new = f
            .auth
            .refresh(&c.client_id, &old.refresh_token, Some(RESOURCE))
            .unwrap();
        assert_eq!(
            f.auth.refresh(&c.client_id, &old.refresh_token, None),
            Err(AuthError::InvalidGrant)
        );
        assert!(!f.auth.check_access(&old.access_token));
        assert!(f.auth.check_access(&new.access_token));
        assert!(
            f.auth
                .refresh(&c.client_id, &new.refresh_token, None)
                .is_ok()
        );
    }

    #[test]
    fn refresh_by_another_client_or_expired_fails() {
        let mut f = Fixture::new();
        let (c, t) = f.tokens();
        let other = f.client();
        assert_eq!(
            f.auth.refresh(&other.client_id, &t.refresh_token, None),
            Err(AuthError::InvalidGrant)
        );
        f.advance(REFRESH_TTL_SECS + 1);
        assert_eq!(
            f.auth.refresh(&c.client_id, &t.refresh_token, None),
            Err(AuthError::InvalidGrant)
        );
    }

    #[test]
    fn changing_the_passphrase_hash_revokes_everything() {
        let mut f = Fixture::new();
        let (c, t) = f.tokens();
        assert!(f.auth.check_access(&t.access_token));
        drop(f.auth);

        // Same hash: state survives a reopen.
        let same = open(f.dir.path(), config(), &f.clock);
        assert!(same.check_access(&t.access_token));
        drop(same);

        let mut cfg = config();
        cfg.passphrase_hash = hash_passphrase("another passphrase").unwrap();
        let mut changed = open(f.dir.path(), cfg, &f.clock);
        assert!(!changed.check_access(&t.access_token));
        assert_eq!(
            changed.refresh(&c.client_id, &t.refresh_token, None),
            Err(AuthError::InvalidClient)
        );
        let q = request(&c);
        assert_eq!(changed.check_authorize(&q), Err(AuthError::InvalidClient));
    }

    #[test]
    fn lockout_after_five_wrong_passphrases() {
        let mut f = Fixture::new();
        let c = f.client();
        let q = request(&c);
        for _ in 0..MAX_FAILURES - 1 {
            assert_eq!(
                f.auth.approve(&q, "wrong passphrase"),
                Err(AuthError::AccessDenied)
            );
        }
        assert!(matches!(
            f.auth.approve(&q, "wrong passphrase"),
            Err(AuthError::LockedOut { .. })
        ));
        // The right one is refused during the lock.
        assert!(matches!(
            f.auth.approve(&q, PASS),
            Err(AuthError::LockedOut { .. })
        ));
    }

    #[test]
    fn lockout_ends_after_fifteen_minutes_and_is_not_extended() {
        let mut f = Fixture::new();
        let c = f.client();
        let q = request(&c);
        for _ in 0..MAX_FAILURES {
            let _ = f.auth.approve(&q, "wrong passphrase");
        }
        f.advance(LOCKOUT_SECS - 10);
        // A request during the lock must not push the end out.
        match f.auth.approve(&q, "wrong passphrase") {
            Err(AuthError::LockedOut { retry_after }) => assert_eq!(retry_after, 10),
            other => panic!("expected lockout, got {other:?}"),
        }
        f.advance(10);
        assert!(f.auth.approve(&q, PASS).is_ok());
    }

    #[test]
    fn correct_passphrase_resets_the_count() {
        let mut f = Fixture::new();
        let c = f.client();
        let q = request(&c);
        for _ in 0..MAX_FAILURES - 1 {
            let _ = f.auth.approve(&q, "wrong passphrase");
        }
        assert!(f.auth.approve(&q, PASS).is_ok());
        for _ in 0..MAX_FAILURES - 1 {
            assert_eq!(
                f.auth.approve(&q, "wrong passphrase"),
                Err(AuthError::AccessDenied)
            );
        }
        assert!(f.auth.approve(&q, PASS).is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn oauth_json_is_0600_and_holds_no_raw_token() {
        use std::os::unix::fs::PermissionsExt;
        let mut f = Fixture::new();
        let (_, t) = f.tokens();
        let path = f.dir.path().join("oauth.json");
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains(&t.access_token));
        assert!(!text.contains(&t.refresh_token));
        assert!(text.contains(&sha256_hex(&t.access_token)));
        assert!(!f.dir.path().join("oauth.json.tmp").exists());
    }

    #[test]
    fn clients_are_capped_at_fifty() {
        let mut f = Fixture::new();
        for _ in 0..60 {
            f.client();
        }
        assert_eq!(f.auth.stored.clients.len(), MAX_CLIENTS);
    }

    #[test]
    fn client_with_live_tokens_survives_a_registration_flood() {
        let mut f = Fixture::new();
        let (c, t) = f.tokens();
        for _ in 0..60 {
            f.client();
        }
        assert_eq!(f.auth.stored.clients.len(), MAX_CLIENTS);
        assert!(f.auth.check_access(&t.access_token));
        assert!(f.auth.refresh(&c.client_id, &t.refresh_token, None).is_ok());
    }

    #[test]
    fn registration_is_refused_when_every_client_holds_live_tokens() {
        let mut f = Fixture::new();
        for _ in 0..MAX_CLIENTS {
            f.tokens();
        }
        assert_eq!(f.auth.stored.clients.len(), MAX_CLIENTS);
        let r = f.auth.register(vec![CLAUDE_CALLBACK.into()], None);
        assert!(matches!(r, Err(AuthError::InvalidRequest(_))));
        assert_eq!(f.auth.stored.clients.len(), MAX_CLIENTS);
    }

    #[cfg(unix)]
    #[test]
    fn failed_save_during_refresh_keeps_the_old_pair() {
        use std::os::unix::fs::PermissionsExt;
        let mut f = Fixture::new();
        let (c, old) = f.tokens();
        let dir = f.dir.path().to_path_buf();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o500)).unwrap();
        let r = f.auth.refresh(&c.client_id, &old.refresh_token, None);
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        if r.is_ok() {
            // Running as a user that ignores directory modes (root): cannot force a failure.
            return;
        }
        assert!(matches!(r, Err(AuthError::Io(_))), "got {r:?}");
        // Memory still matches disk: the old pair works, and survives a reopen.
        assert!(f.auth.check_access(&old.access_token));
        let reopened = open(&dir, config(), &f.clock);
        assert!(reopened.check_access(&old.access_token));
        assert!(
            f.auth
                .refresh(&c.client_id, &old.refresh_token, None)
                .is_ok()
        );
    }

    #[test]
    fn expired_tokens_are_pruned_on_write() {
        let mut f = Fixture::new();
        let (_, _t) = f.tokens();
        assert_eq!(f.auth.stored.tokens.len(), 2);
        f.advance(REFRESH_TTL_SECS + 1);
        f.client();
        assert!(f.auth.stored.tokens.is_empty());
    }
}

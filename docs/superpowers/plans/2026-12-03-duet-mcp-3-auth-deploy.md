# Duet MCP 3: OAuth, release build and Ansible deployment Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Make `powertodo-mcp` safe to reach from the internet and deploy it on the owner's Raspberry Pi. The server gets a single-user OAuth 2.1 authorization server, as Claude's custom connectors require. A GitHub Actions workflow builds a Linux arm64 binary that runs on Debian 12. An Ansible playbook installs Tailscale and Funnel and runs the server as a systemd service. Plan 2's carry-overs are fixed first.

**Architecture:**
- The server stays on `127.0.0.1:8787`. Tailscale Funnel on the raspi forwards public `https://<node>.<tailnet>.ts.net` (port 443) to it, so "loopback" no longer means "trusted".
- **When `POWERTODO_MCP_PUBLIC_URL` is set, auth is required for `/mcp`.** The server then serves the OAuth endpoints itself: protected-resource and authorization-server metadata, dynamic client registration, a Japanese passphrase page, and a token endpoint with rotating refresh tokens. The passphrase is kept only as an argon2 hash. Tokens are kept only as SHA-256 hashes in the state folder.
- **Every request must carry an allowed `Host`:** loopback names, plus the public host when set.
- The OAuth rules (PKCE, codes, token lifetimes, lockout) are a pure module tested without HTTP. A second task wires them into axum and tests the whole flow over HTTP.
- The release build runs on GitHub's arm64 runner inside a `debian:bookworm` container, because the raspi has glibc 2.36. It attaches a `.tar.gz` and its SHA-256 to a GitHub release `mcp-vX.Y.Z`. That release is never marked "latest", because the app's updater reads `releases/latest/download/latest.json`. The app's installer workflow skips `mcp-v*` tags.
- `deploy/ansible/` (Japanese README) holds roles `tailscale` and `powertodo_mcp`, a `site.yml` and an example inventory. The real inventory and the vault stay on the owner's machine and are git-ignored, because the repository is public.

**Tech Stack:**
- Rust: axum 0.8.9 and rmcp 3.11.0 (already in), `argon2` 0.6.0 (MIT OR Apache-2.0, published 2026-08-27).
- GitHub Actions on `ubuntu-24.04-arm` with a `debian:bookworm` container.
- Ansible (ansible-core) with the `ansible.builtin` and `ansible.posix` collections.
- Tailscale (apt repository for Debian bookworm).
- systemd.

**Spec:** `docs/superpowers/specs/2026-12-03-duet-mcp-design.md`: sections 3 (OAuth), 4 (public exposure), 6 (safety) and 「分け方」 row 3. The 2026-12-03 addendum applies: Ansible and systemd on the raspi, binary from GitHub Actions; this replaces the original k3s plan of sections 4 and 5. Plan 2's carry-overs are in `.superpowers/carry/duet-mcp-2-ledger.md`, a git-ignored copy that the controller holds.

## Facts about the target (read-only check on 2026-12-03)

- Host `takeuchi-home`, `kousuke@192.168.0.158`. Raspberry Pi 5 Model B, 8 GB.
- Debian GNU/Linux 12 (bookworm), aarch64, glibc 2.36. 44 GB free on `/`.
- `sudo` needs no password for `kousuke`.
- Tailscale is not installed (no `tailscaled`).
- Already running, and must not be disturbed:
  - nginx on port 80
  - Vaultwarden (`/opt/vaultwarden`, port 8222)
  - MariaDB on 3306 and PostgreSQL on localhost 5432
  - Docker, supervisor, and something on port 8000
- Port 8787 is free.
- The NAS (Synology) is `192.168.0.151` on the LAN. The app reaches it through Tailscale; on the raspi, the WebDAV URL in the vault decides how it is reached.

## Global Constraints

- **Dependencies.** Only crate versions published on or before 2026-11-19, pinned with `=`; the new one is `argon2 = "=0.6.0"`. GitHub Actions: use only `actions/checkout@v4` (already used), `dtolnay/rust-toolchain@stable` (check the ref the existing workflows use and match it), and `actions/upload-artifact@v4` / `actions/download-artifact@v4` (GitHub's own). No other third-party actions.
- **No Tauri in the server.** `powertodo-mcp` must not depend on `tauri*`, `keyring*`, `apple-native-keyring-store` or `objc2*` (`scripts/check-core-deps.sh`).
- **The updater must keep working.** A `mcp-v*` release must never become the repository's "latest" release, and must never trigger the app's installer workflow (`release.yml`). Otherwise the app's updater would read the wrong `latest.json`.
- **The repository is public.** No host names other than the example values, no tailnet names, no IPs of the owner's network, and no secrets (passphrase, its hash, the NAS password, the Tailscale auth key) in any committed file. The real inventory and vault are git-ignored. The example inventory uses `raspi.example` and `example-tailnet.ts.net`.
- **Secrets on the server** go only through a root-owned `0600` environment file loaded by systemd (`EnvironmentFile=`). Ansible tasks must not pass secrets as command-line arguments or `environment:` values (they show in the journal and in `ps`); use `no_log: true` on every task that touches a secret.
- **The playbook must not disturb other services on the raspi.**
  - It touches nothing but its own user, folders, unit and environment file, Tailscale, and Funnel's one mapping.
  - It never changes nginx, firewall rules, other units, or global packages beyond `tailscale` and its apt source.
  - A second run reports `changed=0`.
- **Unchanged from plan 2:**
  - Error messages to the client are Japanese.
  - Logs are English and carry no task-list content, tokens, the passphrase or the NAS password.
  - No AI trailers in commits (English Conventional Commits).
- **Do not run the playbook against the real raspi in any task.** The owner runs it, or the controller does with the owner's go-ahead, after the PR is reviewed. Tasks may run `--syntax-check`, `ansible-lint` and `--check` against nothing.

## Review Focus

1. A `mcp-v*` release marked "latest", or the app's installer workflow running for it, would break updates for every installed PowerToDo. Tested in Task 4: the workflow passes `--latest=false` and `release.yml` skips non-`v` tags; also checked by reading.
2. With `POWERTODO_MCP_PUBLIC_URL` set, every route except the metadata, registration, authorize and token endpoints must require a valid bearer token. A request through Funnel without one must get `401` with `WWW-Authenticate: Bearer resource_metadata="…"`, never tool data. Tested in Task 3.
3. An authorization code must be single-use, expire in 5 minutes, and be bound to its client, redirect URI, PKCE challenge and resource. A refresh token must rotate on use, and the old one must stop working. Changing the passphrase hash must revoke everything. Tested in Task 2.
4. Repeated wrong passphrases must lock the authorize page for a while, and the lock must not be global for longer than that. Tested in Task 2.
5. The release binary must run on Debian 12 (glibc 2.36). The workflow checks the highest `GLIBC_` symbol version the binary needs, in Task 4.

---

## File Structure

| File | Responsibility |
|---|---|
| `src-tauri/core/src/store/quick_add.rs` | `QuickAddPlace.note` (carry-over: the note in the same mutation) |
| `src-tauri/mcp/src/server.rs` | marker tied to the data folder; bounded wait for the sync loop on shutdown; host check; OAuth routes; bearer middleware |
| `src-tauri/mcp/src/config.rs` | `public_url`, `passphrase_hash` |
| `src-tauri/mcp/src/auth.rs` (new) | pure OAuth rules: clients, codes, tokens, PKCE, lockout, persistence |
| `src-tauri/mcp/src/oauth_http.rs` (new) | axum handlers: metadata, `/register`, `/authorize` (GET form, POST), `/token`, bearer layer |
| `src-tauri/mcp/src/main.rs` | `hash-passphrase` subcommand |
| `src-tauri/mcp/tests/oauth.rs` (new) | the whole OAuth flow over HTTP |
| `.github/workflows/mcp-release.yml` (new) | arm64 bookworm build, glibc check, release `mcp-vX.Y.Z` with `--latest=false` |
| `.github/workflows/release.yml` | skip tags that are not `v<digits>…` |
| `deploy/ansible/` (new) | `ansible.cfg`, `requirements.yml`, `site.yml`, `roles/tailscale`, `roles/powertodo_mcp`, `inventories/example/`, `scripts/verify.sh`, `README.md` (Japanese), `.gitignore` |
| `docs/internal/duet-mcp.md`, `docs/internal/release.md`, `docs/internal/README.md`, `CLAUDE.md` | auth, deployment, Claude connector setup, recovery |

---

### Task 1: Plan 2 carry-overs

**Files:**
- Modify: `src-tauri/core/src/store/quick_add.rs`, `src-tauri/mcp/src/service.rs`, `src-tauri/mcp/src/server.rs`, `docs/internal/duet-mcp.md`

**Interfaces:**
- Produces: `QuickAddPlace { section: Option<String>, parent_no: Option<u32>, note: Option<String> }`; the field is `#[serde(default)]`, so the app's JSON is unchanged.

- [ ] **Step 1: Note in the same mutation.**
  - Add `pub note: Option<String>` (doc comment: 「The task's note (description), set in the same change.」) to `QuickAddPlace`.
  - In `quick_add_into`, put a non-empty trimmed `note` into the `TaskInput` it builds. A `#project` in the text still drops `section` and `parent_no` as before, but keeps `note`.
  - In `powertodo-mcp`'s `add_task`, pass `note` through `QuickAddPlace` and remove the second `update_task` call and its comment.
  - Tests:
    - core: quick add with a note stores it in one call, and a `#project` text keeps the note;
    - mcp: `add_task` with a note gives exactly one `after_save`, and the note is present after re-opening.
  - Check that the app compiles: its callers build `QuickAddPlace` with struct literals and need `note: None` or `..Default::default()`. Fix each, without changing behaviour.
- [ ] **Step 2: Tie the first-copy marker to the data folder.**
  - The marker file `initial-mirror` gets two lines: the state (`pending` or `done`), then the canonical absolute data-folder path.
  - On start, a marker whose path differs from the current `POWERTODO_MCP_DATA_DIR` (after canonicalizing) counts as absent.
  - An old one-line marker counts as being for the current folder, so it stays compatible.
  - Tests:
    - `pending` for another folder plus a current folder with data gives no copy and records `done` for the current folder;
    - `done` for another folder plus an empty current folder gives a copy;
    - an old one-line `done` gives no copy.
- [ ] **Step 3: Bounded wait on shutdown.** Before aborting the sync loop:
  - call `engine.pause_for_update()`;
  - then `engine.wait_idle(Duration::from_secs(20)).await`, which returns whether it went idle;
  - then abort;
  - log `shutdown: sync idle=<bool>`.

  Read `pause_for_update` and `wait_idle` in `core/src/sync/engine.rs` first, and use them as documented. Test with a host whose engine has no target: the call must return at once with `idle=true`.
- [ ] **Step 4: Doc.** In `docs/internal/duet-mcp.md`, add a short 「同期が止まったとき」 section. When the log shows the sync stopped as `suspect` (the local folder looks wiped), the server never fixes it on its own. To start again from the NAS content:
  1. stop the service;
  2. move the data folder aside;
  3. delete `<state>/initial-mirror`;
  4. start the service.

  Name the paths the Ansible role uses (`/var/lib/powertodo-mcp/data`, `/var/lib/powertodo-mcp/state`).
- [ ] **Step 5:** `cargo test --workspace` (the known flaky `store::watcher::tests::batches_are_delivered_after_quiet_period` may fail; rerun it alone), `cargo clippy -p powertodo-mcp --all-targets -- -D warnings` (the 3 pre-existing core lints may remain), `scripts/check-core-deps.sh`. Commit per step: `fix(core): quick add takes the note in the same change`, `fix(mcp): tie the first-copy marker to the data folder`, `fix(mcp): wait for the sync loop before shutting down`, `docs(mcp): restart from the NAS after a stopped sync`.

---

### Task 2: OAuth rules (`auth.rs`, pure)

**Files:**
- Create: `src-tauri/mcp/src/auth.rs`
- Modify: `src-tauri/mcp/src/lib.rs`, `src-tauri/mcp/Cargo.toml` (`argon2 = "=0.6.0"`; check that its own dependencies resolve to versions published on or before 2026-11-19, and pin with `cargo update -p <name> --precise` where they do not), `src-tauri/mcp/src/main.rs` (`hash-passphrase`)

**Interfaces:**
- Produces:

```rust
pub const CLAUDE_CALLBACK: &str = "https://claude.ai/api/mcp/auth_callback";
pub const CODE_TTL_SECS: i64 = 300;
pub const ACCESS_TTL_SECS: i64 = 3600;
pub const REFRESH_TTL_SECS: i64 = 30 * 24 * 3600;
pub const MAX_FAILURES: u32 = 5;            // wrong passphrases in a row
pub const LOCKOUT_SECS: i64 = 15 * 60;

pub fn hash_passphrase(passphrase: &str) -> Result<String, String>;           // argon2id PHC string
pub fn verify_passphrase(phc: &str, passphrase: &str) -> bool;                 // constant-time via argon2
pub fn pkce_s256(verifier: &str) -> String;                                    // base64url(sha256(verifier)), no padding

pub struct AuthConfig { pub resource: String, pub issuer: String, pub passphrase_hash: String, pub redirect_uris: Vec<String> } // redirect_uris default [CLAUDE_CALLBACK]
pub struct Client { pub client_id: String, pub redirect_uris: Vec<String>, pub client_name: Option<String>, pub created: i64 }
pub struct Issued { pub access_token: String, pub refresh_token: String, pub expires_in: i64 }
#[derive(Debug, PartialEq)]
pub enum AuthError { InvalidRequest(String), InvalidClient, InvalidGrant, UnsupportedGrantType, AccessDenied, LockedOut { retry_after: i64 }, Io(String) }

pub struct AuthState { /* config, clients, pending codes (memory), tokens (hashed, persisted), failure counter, now: fn */ }
impl AuthState {
    /// Loads `<state_dir>/oauth.json` (0600). If the stored passphrase-hash fingerprint differs from `config.passphrase_hash`, every token and client is dropped (the owner changed the passphrase).
    pub fn open(state_dir: &Path, config: AuthConfig, now: impl Fn() -> i64 + Send + Sync + 'static) -> Result<AuthState, AuthError>;
    /// RFC 7591: only redirect URIs in `config.redirect_uris`, `token_endpoint_auth_method` "none" (public client), grant types authorization_code + refresh_token.
    pub fn register(&mut self, redirect_uris: Vec<String>, client_name: Option<String>) -> Result<Client, AuthError>;
    /// Checks the request before showing the form: known client, redirect URI registered, response_type "code", code_challenge_method "S256", code_challenge present, resource == config.resource.
    pub fn check_authorize(&self, q: &AuthorizeRequest) -> Result<(), AuthError>;
    /// The form was posted: lockout check, passphrase check (failure counts), then a single-use code bound to client, redirect URI, challenge, resource; returns the code.
    pub fn approve(&mut self, q: &AuthorizeRequest, passphrase: &str) -> Result<String, AuthError>;
    /// grant_type=authorization_code: code exists, not expired, same client and redirect URI, pkce_s256(verifier) == challenge, resource matches; the code is removed in every case.
    pub fn exchange_code(&mut self, client_id: &str, code: &str, redirect_uri: &str, code_verifier: &str, resource: Option<&str>) -> Result<Issued, AuthError>;
    /// grant_type=refresh_token: valid, not expired, same client; issues a new pair and revokes the old refresh token and its access token.
    pub fn refresh(&mut self, client_id: &str, refresh_token: &str, resource: Option<&str>) -> Result<Issued, AuthError>;
    /// The bearer check for /mcp.
    pub fn check_access(&self, token: &str) -> bool;
}
pub struct AuthorizeRequest { pub client_id: String, pub redirect_uri: String, pub response_type: String, pub code_challenge: String, pub code_challenge_method: String, pub state: Option<String>, pub resource: Option<String>, pub scope: Option<String> }
```

Rules:
- **Token values** are 32 random bytes, base64url-encoded. Only `sha256(token)` (hex) is stored, with the client id, the kind (access or refresh), the expiry, and the pair id.
- **Writes to `oauth.json`** go to a temp file and are renamed into place, with mode 0600, after every change.
- **Codes** live in memory only. A restart drops them, which is fine: Claude simply retries.
- **`resource`.**
  - Authorize: if it is present, it must equal `config.resource`. If it is absent, the config resource is assumed.
  - Token: if it is present, it must equal `config.resource`.
- **Failures.**
  - After `MAX_FAILURES` wrong passphrases in a row, `approve` returns `LockedOut` until `LOCKOUT_SECS` have passed since the last failure.
  - A correct passphrase resets the counter.
  - A request during a lockout does not extend it.
- **Expired entries** are pruned on every write.
- **Clients** are capped at 50, dropping the oldest. This guards against a flood of registrations through the public URL.

- [ ] **Step 1: Failing tests** in `auth.rs` (fixed clock, temp state folder). Each needs its own named test:
  - **Passphrase and PKCE:**
    - hash and verify round-trip; a wrong passphrase fails;
    - the RFC 7636 appendix B PKCE vector: verifier `dBjftJeZ4CVP-mJ92K9oCAxWTJjmyH8hZlqXgdzw1HUiE-cM2dWpkmKOTF2Y2AGQ` gives challenge `E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM`.
  - **Registration:** a foreign redirect URI is refused (`InvalidRequest`); Claude's callback is accepted.
  - **Authorize check:** refused for an unknown client, a wrong redirect URI, `plain` as the method, a missing challenge, or a wrong `resource`.
  - **Codes** (Review Focus 3):
    - code → token works once; the second exchange fails with `InvalidGrant`;
    - a code after 301 s fails;
    - a code with a wrong verifier, a different client or a different redirect URI fails, and the code is gone afterwards.
  - **Access and refresh:**
    - `check_access` is true for the issued access token, false after 3601 s, and false for random text;
    - after a refresh, the old refresh token fails, the old access token fails, and the new ones work;
    - after reopening with a different passphrase hash, every token and client is gone.
  - **Lockout** (Review Focus 4):
    - 5 wrong passphrases give `LockedOut`, and the right one during the lock is refused;
    - after 15 min it works again;
    - a correct one resets the count.
  - **Storage:**
    - `oauth.json` has mode 0600 and contains no raw token (search the file for the token string);
    - 60 registrations leave 50 clients.
- [ ] **Step 2:** See them fail.
- [ ] **Step 3:** Implement.
- [ ] **Step 4: `hash-passphrase` subcommand.**
  - `powertodo-mcp hash-passphrase` reads one line from stdin, with no prompt echo; use plain stdin so it can be piped.
  - It prints the PHC string.
  - It refuses passphrases shorter than 12 characters with an English error on stderr and exit 2.
  - Test the length check as a function.
- [ ] **Step 5:** `cargo test -p powertodo-mcp`, clippy for the crate, `scripts/check-core-deps.sh`. Commit `feat(mcp): single-user OAuth rules with PKCE, rotating tokens and lockout`.

---

### Task 3: OAuth over HTTP and the host check

**Files:**
- Create: `src-tauri/mcp/src/oauth_http.rs`, `src-tauri/mcp/tests/oauth.rs`
- Modify: `src-tauri/mcp/src/config.rs`, `src-tauri/mcp/src/server.rs`, `src-tauri/mcp/src/lib.rs`, `src-tauri/mcp/tests/http.rs` (still passes without a public URL)

**Interfaces:**
- Consumes: `auth::*` (Task 2).
- Produces:
  - Config: `public_url: Option<Url>` from `POWERTODO_MCP_PUBLIC_URL` (https only, no path except `/`) and `passphrase_hash: Option<String>` from `POWERTODO_MCP_PASSPHRASE_HASH`. A public URL without a hash is a config error.
  - `server::router(service, auth: Option<Arc<Mutex<AuthState>>>, allowed_hosts: Vec<String>) -> axum::Router`.

Routes when a public URL is set, with `base` = the public URL without a trailing slash:

| Route | Response |
|---|---|
| `GET /.well-known/oauth-protected-resource` and `GET /.well-known/oauth-protected-resource/mcp` | `{"resource": "<base>/mcp", "authorization_servers": ["<base>"], "bearer_methods_supported": ["header"]}` |
| `GET /.well-known/oauth-authorization-server` | `{"issuer": "<base>", "authorization_endpoint": "<base>/authorize", "token_endpoint": "<base>/token", "registration_endpoint": "<base>/register", "response_types_supported": ["code"], "grant_types_supported": ["authorization_code", "refresh_token"], "code_challenge_methods_supported": ["S256"], "token_endpoint_auth_methods_supported": ["none"]}` |
| `POST /register` (JSON) | 201 with `client_id`, `redirect_uris`, `token_endpoint_auth_method: "none"`, `grant_types`, `response_types`. On error, 400 `{"error": "invalid_redirect_uri" \| "invalid_client_metadata", "error_description": …}` |
| `GET /authorize` | `check_authorize`. If OK, a small Japanese HTML page: a password field 「合言葉」 and a button 「許可する」, posting to `/authorize` with the query values as hidden fields. Errors before the redirect URI is known are shown as Japanese text with 400. |
| `POST /authorize` (form) | `approve`. On success, 302 to `redirect_uri?code=…&state=…`. A wrong passphrase re-renders the page with 「合言葉が違います」 (401). A lockout gives 429 with 「しばらく待ってからもう一度試してください」. |
| `POST /token` (`application/x-www-form-urlencoded`) | `exchange_code` / `refresh`. 200 `{"access_token", "token_type": "Bearer", "expires_in", "refresh_token"}` with `Cache-Control: no-store`. Errors are 400 `{"error": "invalid_grant" \| "invalid_request" \| "unsupported_grant_type" \| "invalid_client"}`. |
| `/mcp` | A layer checks `Authorization: Bearer <token>` with `check_access`. A missing or invalid token gives 401 with `WWW-Authenticate: Bearer resource_metadata="<base>/.well-known/oauth-protected-resource"` and an empty JSON body. |

Without a public URL, there are no OAuth routes and no bearer check (local development, as in plan 2).

- **Host check (all routes, both modes):**
  - A request whose `Host` (without port) is not `localhost`, `127.0.0.1`, `::1`, or the public URL's host gets 421 with 「このホスト名では受け付けません」. This is what stops a Funnel request when no public URL is configured.
  - Also pass the same list to rmcp with `StreamableHttpServerConfig::with_allowed_hosts` (check the exact 3.11.0 name in `rmcp-3.11.0/src/transport/streamable_http_server/tower.rs`). Its default (loopback only) would otherwise refuse the public host.
- **The authorize page:**
  - Plain HTML with a `<meta name="viewport">` and inline CSS, and no external assets.
  - The response headers are `Content-Security-Policy: default-src 'none'; style-src 'unsafe-inline'; form-action 'self'`, `X-Frame-Options: DENY` and `Referrer-Policy: no-referrer`.
  - All query values are HTML-escaped. Use a tiny escape function and test it with `"<>&'`.
- **Logs:** `oauth register ok|err`, `oauth authorize ok|denied|locked`, `oauth token ok|err=<code>`, `mcp 401`. No tokens, codes, passphrases or client names.

- [ ] **Step 1: Failing tests** `tests/oauth.rs`: start the router on `127.0.0.1:0` with public URL `https://mcp.example.test`, a temp state folder, and a passphrase hash made in the test. Send `Host: mcp.example.test` on every request. Check:
  1. the metadata documents (exact fields above);
  2. `POST /mcp` without a token gives 401 with the exact `WWW-Authenticate` value (Review Focus 2);
  3. register with Claude's callback gives a `client_id`; register with `https://evil.example/cb` gives 400;
  4. `GET /authorize` with a valid query gives 200 HTML containing 「合言葉」;
  5. `POST /authorize` with a wrong passphrase gives 401 and the 「合言葉が違います」 page; with the right one, a 302 to Claude's callback with `code` and the same `state`;
  6. `POST /token` with the code and verifier gives tokens; the same code again gives `invalid_grant`;
  7. `POST /mcp` `tools/list` with the bearer token gives the 12 tools;
  8. refresh gives a new pair, and the old access token now gets 401;
  9. `Host: evil.example` on `/mcp` gives 421;
  10. the router without a public URL and `Host: mcp.example.test` gives 421, while `Host: 127.0.0.1` reaches `/mcp` without a token.
- [ ] **Step 2:** See them fail.
- [ ] **Step 3:** Implement `oauth_http.rs` and the wiring in `server.rs` and `config.rs`. `AuthState` sits behind a std `Mutex`; handlers lock it briefly and never across an await. The authorize POST runs the argon2 verify inside `spawn_blocking`, because it is slow on purpose.
- [ ] **Step 4:** `cargo test -p powertodo-mcp` (both the old `http.rs` and the new `oauth.rs`), `cargo test --workspace`, clippy for the crate.
- [ ] **Step 5: Docs.** In `docs/internal/duet-mcp.md`:
  - replace 「ループバックだけ (計画 3 まで)」 with 「認証と公開」: the two new variables, how to make the hash (`printf '%s\n' "$PASS" | powertodo-mcp hash-passphrase`, typed in a shell without history), the rule that a public URL means OAuth is required, and the host check;
  - add the endpoints table;
  - add 「Claude にコネクタを足す」: Settings, Connectors, 「カスタムコネクタを追加」, URL `https://<node>.<tailnet>.ts.net/mcp`, the passphrase page, then 「Duet で確かめる」 (ask Duet 「今日のタスクは?」 and 「明日 歯医者 を足して」);
  - add revoking access: change the passphrase hash and restart, which drops every token.
- [ ] **Step 6: Commit** `feat(mcp): OAuth endpoints, bearer check and host check for public access`.

---

### Task 4: Release build for the raspi

**Files:**
- Create: `.github/workflows/mcp-release.yml`
- Modify: `.github/workflows/release.yml`, `docs/internal/release.md`

- [ ] **Step 1: Guard the app's release workflow** (Review Focus 1). In `release.yml`, add `if: startsWith(github.event.release.tag_name || inputs.tag, 'v')` to the first job (`prepare`), so every later job (which `needs` it) is skipped for `mcp-v*` tags. Check that every job depends on `prepare` directly or indirectly. If any job does not, add the same `if:` to it. Write in the report which jobs exist and how each is now skipped.
- [ ] **Step 2: `mcp-release.yml`:**

```yaml
name: MCP server release

# Builds powertodo-mcp for the owner's Raspberry Pi (Debian 12 bookworm, arm64, glibc 2.36)
# and attaches it to a release `mcp-v<version>`. Never marked latest: the app's updater
# reads releases/latest/download/latest.json, which must stay the app's.

on:
  push:
    tags: ["mcp-v*"]
  workflow_dispatch:
    inputs:
      tag:
        description: "Existing tag to (re)build, e.g. mcp-v0.1.0"
        required: true

permissions:
  contents: write

jobs:
  build:
    runs-on: ubuntu-24.04-arm
    container: debian:bookworm
    outputs:
      tag: ${{ steps.meta.outputs.tag }}
    steps:
      - run: apt-get update && apt-get install -y --no-install-recommends ca-certificates curl git build-essential pkg-config binutils
      - uses: actions/checkout@v4
        with:
          ref: ${{ inputs.tag || github.ref }}
      - uses: dtolnay/rust-toolchain@stable
      - id: meta
        shell: bash
        run: |
          TAG="${{ inputs.tag || github.ref_name }}"
          VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' src-tauri/mcp/Cargo.toml | head -1)"
          [ "$TAG" = "mcp-v$VERSION" ] || { echo "tag $TAG does not match powertodo-mcp $VERSION" >&2; exit 1; }
          echo "tag=$TAG" >> "$GITHUB_OUTPUT"
          echo "version=$VERSION" >> "$GITHUB_OUTPUT"
      - run: cargo build --release --locked --manifest-path src-tauri/Cargo.toml -p powertodo-mcp
      - name: glibc check (Debian 12 has 2.36)
        shell: bash
        run: |
          MAX="$(objdump -T src-tauri/target/release/powertodo-mcp | grep -o 'GLIBC_[0-9.]*' | sort -V | tail -1)"
          echo "highest: $MAX"
          [ "$(printf '%s\n' "$MAX" GLIBC_2.36 | sort -V | tail -1)" = "GLIBC_2.36" ] || { echo "needs $MAX > 2.36" >&2; exit 1; }
      - name: package
        shell: bash
        run: |
          NAME="powertodo-mcp-${{ steps.meta.outputs.version }}-aarch64-linux-gnu"
          mkdir -p "dist/$NAME" && cp src-tauri/target/release/powertodo-mcp "dist/$NAME/"
          tar -C dist -czf "dist/$NAME.tar.gz" "$NAME"
          (cd dist && sha256sum "$NAME.tar.gz" > "$NAME.tar.gz.sha256")
      - uses: actions/upload-artifact@v4
        with:
          name: mcp
          path: dist/*.tar.gz*
  publish:
    needs: build
    runs-on: ubuntu-latest
    steps:
      - uses: actions/download-artifact@v4
        with:
          name: mcp
          path: dist
      - env:
          GH_TOKEN: ${{ github.token }}
          TAG: ${{ needs.build.outputs.tag }}
        run: |
          gh release view "$TAG" -R "$GITHUB_REPOSITORY" >/dev/null 2>&1 \
            || gh release create "$TAG" -R "$GITHUB_REPOSITORY" --title "$TAG" --notes "powertodo-mcp for Raspberry Pi (Debian 12, arm64)." --latest=false
          gh release upload "$TAG" dist/* -R "$GITHUB_REPOSITORY" --clobber
```

  Notes for this step:
  - `actions/checkout` inside a `debian:bookworm` container needs `git`, which is why `git` is installed first.
  - Check that `gh release create --latest=false` exists in the `gh` on `ubuntu-latest` (`gh release create --help`).
  - A release created by a workflow using `GITHUB_TOKEN` does not trigger other workflows, so `release.yml` will not run for it anyway. The Step 1 guard covers releases that a person publishes by hand.
- [ ] **Step 3: Check without publishing.** Run `actionlint` if available (`go run github.com/rhysd/actionlint/cmd/actionlint@<a version published on or before 2026-11-19>` or a brew bottle). Otherwise parse both YAML files (`ruby -ryaml -e 'YAML.load_file(ARGV[0])'`) and read them carefully. Do not push a tag. Do not run the workflow.
- [ ] **Step 4: Docs.** In `docs/internal/release.md`, add a short section 「MCP サーバー (raspi 用)」:
  - bump `src-tauri/mcp/Cargo.toml` `version`, commit, then tag and push `mcp-vX.Y.Z`;
  - the workflow attaches `powertodo-mcp-X.Y.Z-aarch64-linux-gnu.tar.gz` and its `.sha256`;
  - never mark this release as latest; the app's updater depends on it;
  - a hand-published `mcp-v*` release does not build installers.
- [ ] **Step 5: Commit** `ci(mcp): arm64 bookworm release build for the raspi; app release skips mcp tags`.

---

### Task 5: Ansible deployment

**Files:**
- Create under `deploy/ansible/`:
  - `README.md` (Japanese), `ansible.cfg`, `requirements.yml`, `site.yml`, `.gitignore`
  - `inventories/example/hosts.yml`, `inventories/example/group_vars/all/main.yml`, `inventories/example/group_vars/all/vault.example.yml`
  - `roles/tailscale/{defaults,tasks,handlers}/main.yml`
  - `roles/powertodo_mcp/{defaults,tasks,handlers}/main.yml`, `roles/powertodo_mcp/templates/{powertodo-mcp.env.j2,powertodo-mcp.service.j2}`
  - `scripts/verify.sh`
- Modify: root `.gitignore` if needed, `docs/internal/duet-mcp.md`, `docs/internal/README.md`, `CLAUDE.md` (構成: `deploy/ansible/  MCP サーバーを raspi に置く Ansible (inventory と vault は手元だけ)`)

Layout follows `~/Documents/tcvision/deploy/ansible` (read its `README.md`, `ansible.cfg`, `site.yml`, `roles/app/tasks/main.yml` for style), with these differences: one host group `powertodo_mcp`, no git checkout on the server (it installs a release asset), and the real inventory and vault are git-ignored.

**`.gitignore`** (in `deploy/ansible/`):

```
inventories/*
!inventories/example/
.vault_pass
*.retry
```

**Example inventory:**
- `hosts.yml`: group `powertodo_mcp`, host `raspi`, `ansible_host: raspi.example`, `ansible_user: pi`.
- `main.yml`:
  - `mcp_version: "0.1.0"`
  - `mcp_listen: "127.0.0.1:8787"`
  - `mcp_author: "Claude"`
  - `mcp_timezone: "Asia/Tokyo"`
  - `tailscale_hostname: ""` (empty keeps the node's current name)
  - `mcp_public_host: "raspi.example-tailnet.ts.net"`
  - `funnel_port: 443`
- `vault.example.yml` (plain text, values marked as examples):
  - `vault_tailscale_authkey: "tskey-auth-EXAMPLE"`
  - `vault_nas_url: "http://nas.example-tailnet.ts.net:5005/PowerToDo"`
  - `vault_nas_user: "powertodo"`
  - `vault_nas_password: "example"`
  - `vault_mcp_passphrase_hash: "$argon2id$v=19$m=…EXAMPLE"`

**`roles/tailscale`:**
1. Add the Tailscale apt key and source for Debian bookworm, `deb [signed-by=/usr/share/keyrings/tailscale-archive-keyring.gpg] https://pkgs.tailscale.com/stable/debian bookworm main`. Use `ansible.builtin.get_url` for `https://pkgs.tailscale.com/stable/debian/bookworm.noarmor.gpg` into `/usr/share/keyrings/tailscale-archive-keyring.gpg`, then `ansible.builtin.apt_repository` with `filename: tailscale`.
2. `apt` install `tailscale`; enable and start `tailscaled`.
3. Join the tailnet only if not logged in. Check `tailscale status --json` (`BackendState != "Running"`). Pass the auth key through a 0600 temp file read by `tailscale up --auth-key=file:<path>` (check that `tailscale up --help` on the installed version supports `file:`; if it does not, report it rather than passing the key on the command line), add `--hostname` only when `tailscale_hostname` is set, delete the temp file at once, and mark the task `no_log: true`.
4. Funnel: `tailscale funnel --bg --https={{ funnel_port }} {{ mcp_listen_port }}`, idempotent. Compare `tailscale funnel status --json` first and only change it when the mapping differs. Before writing this task, check the exact CLI syntax of the installed version (`tailscale funnel --help`).
5. Do not touch the node's other `serve` or `funnel` mappings. If the funnel port is already used by a different mapping, fail with a clear message.

**`roles/powertodo_mcp`:**
1. A system user `powertodo-mcp` (no login shell, home `/var/lib/powertodo-mcp`).
2. Folders `/var/lib/powertodo-mcp/{data,state}` (0700, owned by that user) and `/etc/powertodo-mcp` (0750, root:powertodo-mcp).
3. Download `https://github.com/kousuke-takeuchi/PowerToDo/releases/download/mcp-v{{ mcp_version }}/powertodo-mcp-{{ mcp_version }}-aarch64-linux-gnu.tar.gz` with `get_url` and `checksum: sha256:<from the .sha256 asset>` (fetch the `.sha256` with `ansible.builtin.uri`, `return_content: true`, and take the first field). Unpack to `/opt/powertodo-mcp/{{ mcp_version }}/`, then symlink `/opt/powertodo-mcp/current` to it. Keep the 3 newest versions.
4. Template `/etc/powertodo-mcp/env` (0600, root:root; systemd reads it as root before dropping to the user) from `powertodo-mcp.env.j2`, with `no_log: true`:
   - `POWERTODO_MCP_DATA_DIR`, `POWERTODO_MCP_STATE_DIR`, `POWERTODO_MCP_LISTEN`, `POWERTODO_MCP_AUTHOR`
   - `POWERTODO_MCP_PUBLIC_URL=https://{{ mcp_public_host }}`
   - `POWERTODO_MCP_PASSPHRASE_HASH`, `POWERTODO_NAS_URL`, `POWERTODO_NAS_USER`, `POWERTODO_NAS_PASSWORD`
   - `TZ`

   Quote values for systemd's `EnvironmentFile` rules: an argon2 hash contains `$`, which systemd does not expand in `EnvironmentFile`, but check the escaping rules in `systemd.exec(5)` for `"` and `\`.
5. Template `/etc/systemd/system/powertodo-mcp.service`:

```ini
[Unit]
Description=PowerToDo MCP server for Claude Duet
After=network-online.target tailscaled.service
Wants=network-online.target

[Service]
Type=simple
User=powertodo-mcp
Group=powertodo-mcp
EnvironmentFile=/etc/powertodo-mcp/env
ExecStart=/opt/powertodo-mcp/current/powertodo-mcp
Restart=on-failure
RestartSec=10
TimeoutStopSec=40
NoNewPrivileges=yes
ProtectSystem=strict
ProtectHome=yes
PrivateTmp=yes
ReadWritePaths=/var/lib/powertodo-mcp
ProtectKernelTunables=yes
ProtectKernelModules=yes
ProtectControlGroups=yes
RestrictSUIDSGID=yes
LockPersonality=yes

[Install]
WantedBy=multi-user.target
```

   `TimeoutStopSec` must stay above the server's 20 s wait for the sync loop.
6. Handlers: `daemon-reload`, then `restart powertodo-mcp`, triggered by the binary, env or unit changing. Enable and start the service.

**`site.yml`:** one play for `powertodo_mcp` with `become: true`, running the roles `tailscale` then `powertodo_mcp`, and tags `setup`, `tailscale`, `deploy`. `deploy` only updates the binary and restarts.

**`scripts/verify.sh <inventory>`** (read-only), run over `ansible -m command`:
- `systemctl is-active powertodo-mcp`;
- `curl -s -o /dev/null -w '%{http_code}' -H 'Host: 127.0.0.1' http://127.0.0.1:8787/mcp -X POST` gives `401` when the public URL is set;
- `curl -s http://127.0.0.1:8787/.well-known/oauth-protected-resource -H 'Host: <public host>'` contains the resource;
- `tailscale funnel status` shows the mapping;
- `journalctl -u powertodo-mcp -n 20 --no-pager` is shown.

**`README.md`** (Japanese, short, like tcvision's):
- what it installs;
- 準備 (on the owner's Mac):
  1. `brew install ansible`;
  2. `ansible-galaxy collection install -r requirements.yml`;
  3. `cp -r inventories/example inventories/production`, edit `hosts.yml` and `main.yml`;
  4. create `inventories/production/group_vars/all/vault.yml` from the example and encrypt it with `ansible-vault encrypt --vault-password-file .vault_pass`.
- the vault keys table and how to make the hash: build or download the binary on the Mac, or on the raspi after the first deploy run `sudo -u powertodo-mcp /opt/powertodo-mcp/current/powertodo-mcp hash-passphrase`;
- Tailscale-side steps the playbook cannot do:
  - create an auth key (one-off, tagged if the owner uses tags);
  - in the tailnet policy file, allow Funnel for this node (the `funnel` node attribute);
  - check that the NAS is reachable from the raspi's tailnet name.
- 初めての構築: `ansible-playbook -i inventories/production site.yml --tags setup --vault-password-file .vault_pass`, then `scripts/verify.sh inventories/production`.
- 更新: release a new `mcp-vX.Y.Z` (see `docs/internal/release.md`), set `mcp_version`, run with `--tags deploy`.
- a second run must report `changed=0`.
- 戻す: set `mcp_version` back and run with `--tags deploy`.
- what it never touches: nginx, Vaultwarden, the databases, Docker, and other units.

- [ ] **Step 1:** Write the files.
- [ ] **Step 2: Check without a host.**
  - `ansible-playbook -i inventories/example site.yml --syntax-check`;
  - `ansible-lint` if installed (record the version, fix its findings, or explain each skip);
  - `ansible-playbook -i inventories/example site.yml --list-tasks`;
  - render both templates with example values through `ansible -i inventories/example localhost -m template …` into a temp folder, and check the env file has no unescaped characters for systemd.

  Do NOT run against the real raspi.
- [ ] **Step 3: Repository hygiene.**
  - `git status` must show no `inventories/production`, `.vault_pass` or `vault.yml`.
  - `grep -rn "192.168\|takeuchi\|kousuke\|tskey-auth-[A-Za-z0-9]\{10,\}" deploy/` finds nothing except the example placeholders.
- [ ] **Step 4: Docs.**
  - `docs/internal/duet-mcp.md`: a 「raspi に置く」 section linking `deploy/ansible/README.md`, with the paths, the service name and `journalctl -u powertodo-mcp`.
  - `docs/internal/README.md`: a link.
  - `CLAUDE.md`: the 構成 line.
  - Run `node --test scripts/check-docs.test.mjs`.
- [ ] **Step 5: Commit** `feat(deploy): Ansible roles for Tailscale Funnel and the MCP server on the raspi`.

---

### Task 6: Whole-branch checks and the owner's first deployment

- [ ] **Step 1:** `cargo test --workspace`, `cargo clippy -p powertodo-mcp --all-targets -- -D warnings`, `scripts/check-core-deps.sh`, `npm run test:docs`, Ansible `--syntax-check`.
- [ ] **Step 2: After merge, with the owner's go-ahead.**
  1. Tag `mcp-v0.1.0`; the workflow builds and attaches the binary, and the release is not latest.
  2. The owner creates the Tailscale auth key and the Funnel policy, and fills the production inventory and vault.
  3. Run the playbook with `--tags setup`, then `scripts/verify.sh`.
  4. Run it a second time and expect `changed=0`.
  5. Add the custom connector in Claude.
  6. In Duet: 「今日のタスクは?」, 「明日 歯医者 を足して」. The task must appear on the Mac and iPhone after their sync.
  7. Record the results in the PR.

//! The OAuth endpoints over HTTP and the bearer check for `/mcp`. The rules live in `auth.rs`;
//! this file only maps requests and responses. Nothing the rules say in English reaches the
//! client: JSON endpoints send OAuth error codes, the authorize page shows Japanese text.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use axum::Router;
use axum::extract::rejection::{FormRejection, JsonRejection};
use axum::extract::{DefaultBodyLimit, Form, Json, Query, Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use serde_json::{Value, json};
use url::Url;

use crate::auth::{AuthError, AuthState, AuthorizeRequest, CLAUDE_CALLBACK};

/// The most a registration, authorize or token request may carry.
const BODY_LIMIT: usize = 16 * 1024;
const CLIENT_NAME_MAX_CHARS: usize = 100;

const TEXT_REJECTED: &str = "この要求は受け付けられません";
const TEXT_WRONG_PASSPHRASE: &str = "合言葉が違います";
const TEXT_LOCKED: &str = "しばらく待ってからもう一度試してください";
const TEXT_SERVER_ERROR: &str = "サーバーの内部エラーです";

#[derive(Clone)]
pub struct OAuthCtx {
    auth: Arc<Mutex<AuthState>>,
    /// The public URL without a trailing slash.
    base: String,
}

impl OAuthCtx {
    pub fn new(auth: Arc<Mutex<AuthState>>) -> OAuthCtx {
        let base = lock(&auth)
            .config()
            .issuer
            .trim_end_matches('/')
            .to_string();
        OAuthCtx { auth, base }
    }
}

/// Handlers never hold the lock across an await, so a poisoned lock only means an earlier
/// panic; the state itself is kept consistent by `auth.rs`.
fn lock(auth: &Mutex<AuthState>) -> MutexGuard<'_, AuthState> {
    auth.lock().unwrap_or_else(|e| e.into_inner())
}

/// Registration, authorize, token and the two metadata documents.
pub fn routes(ctx: OAuthCtx) -> Router {
    Router::new()
        .route(
            "/.well-known/oauth-protected-resource",
            get(resource_metadata),
        )
        .route(
            "/.well-known/oauth-protected-resource/mcp",
            get(resource_metadata),
        )
        .route(
            "/.well-known/oauth-authorization-server",
            get(server_metadata),
        )
        .route("/register", post(register))
        .route("/authorize", get(authorize_page).post(authorize_submit))
        .route("/token", post(token))
        .layer(DefaultBodyLimit::max(BODY_LIMIT))
        .with_state(ctx)
}

/// `/mcp` needs `Authorization: Bearer <token>`; without a valid one the answer is 401 with a
/// pointer to the resource metadata.
pub async fn require_bearer(State(ctx): State<OAuthCtx>, req: Request, next: Next) -> Response {
    let token = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split_once(' '))
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"))
        .map(|(_, t)| t.trim());
    let ok = token.is_some_and(|t| lock(&ctx.auth).check_access(t));
    if ok {
        return next.run(req).await;
    }
    eprintln!("mcp 401");
    let challenge = format!(
        "Bearer resource_metadata=\"{}/.well-known/oauth-protected-resource\"",
        ctx.base
    );
    let mut res = (StatusCode::UNAUTHORIZED, Json(json!({}))).into_response();
    if let Ok(v) = HeaderValue::from_str(&challenge) {
        res.headers_mut().insert(header::WWW_AUTHENTICATE, v);
    }
    res
}

async fn resource_metadata(State(ctx): State<OAuthCtx>) -> Json<Value> {
    Json(json!({
        "resource": format!("{}/mcp", ctx.base),
        "authorization_servers": [ctx.base],
        "bearer_methods_supported": ["header"],
    }))
}

async fn server_metadata(State(ctx): State<OAuthCtx>) -> Json<Value> {
    let b = &ctx.base;
    Json(json!({
        "issuer": b,
        "authorization_endpoint": format!("{b}/authorize"),
        "token_endpoint": format!("{b}/token"),
        "registration_endpoint": format!("{b}/register"),
        "response_types_supported": ["code"],
        "grant_types_supported": ["authorization_code", "refresh_token"],
        "code_challenge_methods_supported": ["S256"],
        "token_endpoint_auth_methods_supported": ["none"],
    }))
}

fn no_store(mut res: Response) -> Response {
    res.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    res
}

/// `{"error": code}` only: no description, so nothing from `auth.rs` is shown.
fn json_error(status: StatusCode, code: &str) -> Response {
    no_store((status, Json(json!({ "error": code }))).into_response())
}

// ---------------------------------------------------------------- /register

async fn register(
    State(ctx): State<OAuthCtx>,
    body: Result<Json<Value>, JsonRejection>,
) -> Response {
    let fail = |status, code: &str| {
        eprintln!("oauth register err");
        json_error(status, code)
    };
    let v = match body {
        Ok(Json(v)) => v,
        Err(e) if e.status() == StatusCode::PAYLOAD_TOO_LARGE => {
            return fail(StatusCode::PAYLOAD_TOO_LARGE, "invalid_client_metadata");
        }
        Err(_) => return fail(StatusCode::BAD_REQUEST, "invalid_client_metadata"),
    };
    let uris: Option<Vec<String>> = v
        .get("redirect_uris")
        .and_then(Value::as_array)
        .and_then(|a| a.iter().map(|u| u.as_str().map(str::to_string)).collect());
    let Some(uris) = uris else {
        return fail(StatusCode::BAD_REQUEST, "invalid_client_metadata");
    };
    let name = v
        .get("client_name")
        .and_then(Value::as_str)
        .map(|n| n.chars().take(CLIENT_NAME_MAX_CHARS).collect::<String>());
    let result = lock(&ctx.auth).register(uris, name);
    match result {
        Ok(client) => {
            eprintln!("oauth register ok");
            no_store(
                (
                    StatusCode::CREATED,
                    Json(json!({
                        "client_id": client.client_id,
                        "redirect_uris": client.redirect_uris,
                        "token_endpoint_auth_method": "none",
                        "grant_types": ["authorization_code", "refresh_token"],
                        "response_types": ["code"],
                    })),
                )
                    .into_response(),
            )
        }
        Err(AuthError::InvalidRedirectUri) => fail(StatusCode::BAD_REQUEST, "invalid_redirect_uri"),
        Err(AuthError::Io(_)) => fail(StatusCode::INTERNAL_SERVER_ERROR, "server_error"),
        Err(_) => fail(StatusCode::BAD_REQUEST, "invalid_client_metadata"),
    }
}

// -------------------------------------------------------------- /authorize

fn authorize_request(m: &HashMap<String, String>) -> AuthorizeRequest {
    let text = |k: &str| m.get(k).cloned().unwrap_or_default();
    let opt = |k: &str| m.get(k).filter(|v| !v.is_empty()).cloned();
    AuthorizeRequest {
        client_id: text("client_id"),
        redirect_uri: text("redirect_uri"),
        response_type: text("response_type"),
        code_challenge: text("code_challenge"),
        code_challenge_method: text("code_challenge_method"),
        state: opt("state"),
        resource: opt("resource"),
        scope: opt("scope"),
    }
}

pub fn escape_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

const PAGE_CSS: &str = "body{font-family:system-ui,sans-serif;max-width:24rem;margin:3rem auto;padding:0 1rem;color:#222}\
h1{font-size:1.2rem}input[type=password]{width:100%;box-sizing:border-box;padding:.6rem;font-size:1rem;margin:.5rem 0}\
button{padding:.6rem 1.2rem;font-size:1rem}.msg{color:#b00020}";

/// `form-action` must also allow Claude's origin: Chromium applies it to the redirect that
/// follows the form post.
pub fn csp() -> String {
    let claude = Url::parse(CLAUDE_CALLBACK)
        .map(|u| u.origin().ascii_serialization())
        .unwrap_or_default();
    format!("default-src 'none'; style-src 'unsafe-inline'; form-action 'self' {claude}")
}

fn html_response(status: StatusCode, body: String) -> Response {
    let html = format!(
        "<!doctype html><html lang=\"ja\"><head><meta charset=\"utf-8\">\
<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
<title>PowerToDo</title><style>{PAGE_CSS}</style></head><body>{body}</body></html>"
    );
    let mut res = (status, html).into_response();
    let h = res.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    if let Ok(v) = HeaderValue::from_str(&csp()) {
        h.insert(header::CONTENT_SECURITY_POLICY, v);
    }
    h.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    h.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    no_store(res)
}

fn message_page(status: StatusCode, text: &str) -> Response {
    html_response(status, format!("<p>{}</p>", escape_html(text)))
}

fn form_page(status: StatusCode, q: &AuthorizeRequest, message: Option<&str>) -> Response {
    let mut hidden = String::new();
    let mut field = |name: &str, value: &str| {
        hidden.push_str(&format!(
            "<input type=\"hidden\" name=\"{name}\" value=\"{}\">",
            escape_html(value)
        ));
    };
    field("client_id", &q.client_id);
    field("redirect_uri", &q.redirect_uri);
    field("response_type", &q.response_type);
    field("code_challenge", &q.code_challenge);
    field("code_challenge_method", &q.code_challenge_method);
    for (name, value) in [
        ("state", &q.state),
        ("resource", &q.resource),
        ("scope", &q.scope),
    ] {
        if let Some(v) = value {
            field(name, v);
        }
    }
    let msg = message
        .map(|m| format!("<p class=\"msg\">{}</p>", escape_html(m)))
        .unwrap_or_default();
    let back = Url::parse(&q.redirect_uri)
        .ok()
        .and_then(|u| u.host_str().map(str::to_string))
        .map(|h| format!("<p>許可すると {} に戻ります</p>", escape_html(&h)))
        .unwrap_or_default();
    html_response(
        status,
        format!(
            "<h1>PowerToDo へのアクセスを許可しますか</h1>{back}{msg}\
<form method=\"post\" action=\"/authorize\">{hidden}\
<label for=\"passphrase\">合言葉</label>\
<input id=\"passphrase\" type=\"password\" name=\"passphrase\" autocomplete=\"current-password\" required autofocus>\
<button type=\"submit\">許可する</button></form>"
        ),
    )
}

async fn authorize_page(
    State(ctx): State<OAuthCtx>,
    Query(m): Query<HashMap<String, String>>,
) -> Response {
    let q = authorize_request(&m);
    let checked = lock(&ctx.auth).check_authorize(&q);
    match checked {
        Ok(()) => form_page(StatusCode::OK, &q, None),
        Err(AuthError::Io(_)) => message_page(StatusCode::INTERNAL_SERVER_ERROR, TEXT_SERVER_ERROR),
        Err(_) => message_page(StatusCode::BAD_REQUEST, TEXT_REJECTED),
    }
}

async fn authorize_submit(
    State(ctx): State<OAuthCtx>,
    body: Result<Form<HashMap<String, String>>, FormRejection>,
) -> Response {
    let Ok(Form(m)) = body else {
        return message_page(StatusCode::BAD_REQUEST, TEXT_REJECTED);
    };
    let q = authorize_request(&m);
    let passphrase = m.get("passphrase").cloned().unwrap_or_default();
    // Argon2 is slow on purpose: keep it off the async workers.
    let auth = ctx.auth.clone();
    let q2 = q.clone();
    let result = tokio::task::spawn_blocking(move || lock(&auth).approve(&q2, &passphrase)).await;
    let result = match result {
        Ok(r) => r,
        Err(_) => {
            eprintln!("oauth authorize err");
            return message_page(StatusCode::INTERNAL_SERVER_ERROR, TEXT_SERVER_ERROR);
        }
    };
    match result {
        Ok(code) => match redirect_with_code(&q, &code) {
            Some(res) => {
                eprintln!("oauth authorize ok");
                res
            }
            None => {
                eprintln!("oauth authorize err");
                message_page(StatusCode::BAD_REQUEST, TEXT_REJECTED)
            }
        },
        Err(AuthError::AccessDenied) => {
            eprintln!("oauth authorize denied");
            form_page(StatusCode::UNAUTHORIZED, &q, Some(TEXT_WRONG_PASSPHRASE))
        }
        Err(AuthError::LockedOut { retry_after }) => {
            eprintln!("oauth authorize locked");
            let mut res = message_page(StatusCode::TOO_MANY_REQUESTS, TEXT_LOCKED);
            if let Ok(v) = HeaderValue::from_str(&retry_after.max(1).to_string()) {
                res.headers_mut().insert(header::RETRY_AFTER, v);
            }
            res
        }
        Err(AuthError::Io(_)) => {
            eprintln!("oauth authorize err");
            message_page(StatusCode::INTERNAL_SERVER_ERROR, TEXT_SERVER_ERROR)
        }
        Err(_) => {
            eprintln!("oauth authorize err");
            message_page(StatusCode::BAD_REQUEST, TEXT_REJECTED)
        }
    }
}

fn redirect_with_code(q: &AuthorizeRequest, code: &str) -> Option<Response> {
    let mut url = Url::parse(&q.redirect_uri).ok()?;
    {
        let mut pairs = url.query_pairs_mut();
        pairs.append_pair("code", code);
        if let Some(state) = &q.state {
            pairs.append_pair("state", state);
        }
    }
    let location = HeaderValue::from_str(url.as_str()).ok()?;
    let mut res = StatusCode::FOUND.into_response();
    let h = res.headers_mut();
    h.insert(header::LOCATION, location);
    h.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    Some(no_store(res))
}

// ------------------------------------------------------------------ /token

async fn token(
    State(ctx): State<OAuthCtx>,
    body: Result<Form<HashMap<String, String>>, FormRejection>,
) -> Response {
    let fail = |status, code: &str| {
        eprintln!("oauth token err={code}");
        json_error(status, code)
    };
    let Ok(Form(m)) = body else {
        return fail(StatusCode::BAD_REQUEST, "invalid_request");
    };
    let get = |k: &str| m.get(k).map(String::as_str).filter(|v| !v.is_empty());
    let resource = get("resource");
    let is_refresh = get("grant_type") == Some("refresh_token");
    let result = match get("grant_type") {
        Some("authorization_code") => {
            let (Some(client_id), Some(code), Some(redirect_uri), Some(verifier)) = (
                get("client_id"),
                get("code"),
                get("redirect_uri"),
                get("code_verifier"),
            ) else {
                return fail(StatusCode::BAD_REQUEST, "invalid_request");
            };
            lock(&ctx.auth).exchange_code(client_id, code, redirect_uri, verifier, resource)
        }
        Some("refresh_token") => {
            let (Some(client_id), Some(refresh)) = (get("client_id"), get("refresh_token")) else {
                return fail(StatusCode::BAD_REQUEST, "invalid_request");
            };
            lock(&ctx.auth).refresh(client_id, refresh, resource)
        }
        Some(_) => return fail(StatusCode::BAD_REQUEST, "unsupported_grant_type"),
        None => return fail(StatusCode::BAD_REQUEST, "invalid_request"),
    };
    match result {
        Ok(issued) => {
            eprintln!("oauth token ok");
            no_store(
                Json(json!({
                    "access_token": issued.access_token,
                    "token_type": "Bearer",
                    "expires_in": issued.expires_in,
                    "refresh_token": issued.refresh_token,
                }))
                .into_response(),
            )
        }
        Err(AuthError::InvalidGrant) => fail(StatusCode::BAD_REQUEST, "invalid_grant"),
        Err(AuthError::UnsupportedGrantType) => {
            fail(StatusCode::BAD_REQUEST, "unsupported_grant_type")
        }
        // A refresh token that no longer works (client gone, passphrase changed, wrong
        // resource) must read as invalid_grant so that the client signs in again.
        Err(AuthError::InvalidClient | AuthError::InvalidRequest(_)) if is_refresh => {
            fail(StatusCode::BAD_REQUEST, "invalid_grant")
        }
        Err(AuthError::InvalidClient) => fail(StatusCode::UNAUTHORIZED, "invalid_client"),
        Err(AuthError::Io(_)) => fail(StatusCode::INTERNAL_SERVER_ERROR, "server_error"),
        Err(_) => fail(StatusCode::BAD_REQUEST, "invalid_request"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_escape_covers_the_five_characters() {
        assert_eq!(escape_html("\"<>&'"), "&quot;&lt;&gt;&amp;&#39;");
        assert_eq!(escape_html("合言葉"), "合言葉");
    }
}

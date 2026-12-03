//! OAuth over real HTTP: metadata, registration, authorize, token, the bearer check and the
//! host check, against a temp state folder.

use std::sync::{Arc, Mutex};

use chrono::{FixedOffset, NaiveDate, TimeZone};
use powertodo_core::store::paths::Paths;
use powertodo_core::store::project_store::ProjectStore;
use powertodo_mcp::auth::{AuthConfig, AuthState, CLAUDE_CALLBACK, hash_passphrase, pkce_s256};
use powertodo_mcp::server::{loopback_hosts, router};
use powertodo_mcp::service::{Service, Store, SyncRequester};
use reqwest::Method;
use serde_json::{Value, json};
use url::Url;

const PUBLIC: &str = "https://mcp.example.test";
const HOST: &str = "mcp.example.test";
const PASSPHRASE: &str = "a long enough passphrase";
const VERIFIER: &str = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";

struct NoSync;
impl SyncRequester for NoSync {
    fn after_save(&self) {}
}

struct Server {
    _tmp: Option<tempfile::TempDir>,
    base: String,
    http: reqwest::Client,
    host: &'static str,
}

async fn start(public: bool) -> Server {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().to_path_buf();
    start_in(Some(tmp), root, "data", PASSPHRASE, public).await
}

/// `root` holds the data and state folders; `hash_of` is the passphrase the stored hash is for.
async fn start_in(
    tmp: Option<tempfile::TempDir>,
    root: std::path::PathBuf,
    data: &str,
    hash_of: &str,
    public: bool,
) -> Server {
    powertodo_core::sync::tls::install_crypto_provider();
    let today = || NaiveDate::from_ymd_opt(2026, 12, 10).unwrap();
    let now = || {
        FixedOffset::east_opt(9 * 3600)
            .unwrap()
            .with_ymd_and_hms(2026, 12, 10, 9, 0, 0)
            .unwrap()
    };
    let clock = move || now().naive_local();
    let mut s = ProjectStore::open(Paths::new(root.join(data)), clock, true).unwrap();
    s.create_project("仕事", "#3b82f6").unwrap();
    let store: Store = Arc::new(Mutex::new(Some(s)));
    let svc =
        Arc::new(Service::new(store, Arc::new(NoSync), "Claude".into()).with_clock(today, now));
    let mut hosts = loopback_hosts();
    let auth = if public {
        hosts.push(HOST.into());
        let cfg = AuthConfig::new(
            format!("{PUBLIC}/mcp"),
            PUBLIC.into(),
            hash_passphrase(hash_of).unwrap(),
        );
        let state = AuthState::open(&root.join("state"), cfg, || {
            chrono::Utc::now().timestamp()
        })
        .unwrap();
        Some(Arc::new(Mutex::new(state)))
    } else {
        None
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = router(svc, auth, hosts);
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    Server {
        _tmp: tmp,
        base: format!("http://{addr}"),
        http: reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap(),
        host: HOST,
    }
}

fn form(pairs: &[(&str, &str)]) -> String {
    let mut u = Url::parse("http://x/").unwrap();
    u.query_pairs_mut().extend_pairs(pairs);
    u.query().unwrap().to_string()
}

impl Server {
    fn req(&self, method: Method, path: &str) -> reqwest::RequestBuilder {
        self.http
            .request(method, format!("{}{path}", self.base))
            .header("Host", self.host)
    }

    async fn register(&self, redirect: &str) -> reqwest::Response {
        self.req(Method::POST, "/register")
            .json(&json!({"redirect_uris": [redirect], "client_name": "Claude"}))
            .send()
            .await
            .unwrap()
    }

    async fn client_id(&self) -> String {
        let v: Value = self.register(CLAUDE_CALLBACK).await.json().await.unwrap();
        v["client_id"].as_str().unwrap().to_string()
    }

    fn authorize_pairs<'a>(client_id: &'a str, challenge: &'a str) -> Vec<(&'a str, &'a str)> {
        vec![
            ("client_id", client_id),
            ("redirect_uri", CLAUDE_CALLBACK),
            ("response_type", "code"),
            ("code_challenge", challenge),
            ("code_challenge_method", "S256"),
            ("state", "st<1>"),
            ("resource", "https://mcp.example.test/mcp"),
        ]
    }

    async fn post_authorize(
        &self,
        client_id: &str,
        challenge: &str,
        pass: &str,
    ) -> reqwest::Response {
        let mut pairs = Self::authorize_pairs(client_id, challenge);
        pairs.push(("passphrase", pass));
        self.req(Method::POST, "/authorize")
            .header("Content-Type", "application/x-www-form-urlencoded")
            .body(form(&pairs))
            .send()
            .await
            .unwrap()
    }

    async fn token(&self, pairs: &[(&str, &str)]) -> reqwest::Response {
        self.req(Method::POST, "/token")
            .header("Content-Type", "application/x-www-form-urlencoded")
            .body(form(pairs))
            .send()
            .await
            .unwrap()
    }

    /// Registers, authorizes and exchanges: returns (client_id, token response JSON).
    async fn sign_in(&self) -> (String, Value) {
        let cid = self.client_id().await;
        let challenge = pkce_s256(VERIFIER);
        let res = self.post_authorize(&cid, &challenge, PASSPHRASE).await;
        assert_eq!(res.status(), 302);
        let loc = Url::parse(res.headers()["location"].to_str().unwrap()).unwrap();
        let code = loc
            .query_pairs()
            .find(|(k, _)| k == "code")
            .unwrap()
            .1
            .to_string();
        let res = self
            .token(&[
                ("grant_type", "authorization_code"),
                ("client_id", &cid),
                ("code", &code),
                ("redirect_uri", CLAUDE_CALLBACK),
                ("code_verifier", VERIFIER),
            ])
            .await;
        assert_eq!(res.status(), 200);
        (cid, res.json().await.unwrap())
    }

    async fn mcp(&self, bearer: Option<&str>, method: &str) -> reqwest::Response {
        let mut r = self
            .req(Method::POST, "/mcp")
            .header("Accept", "application/json, text/event-stream")
            .json(&json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": {}}));
        if let Some(t) = bearer {
            r = r.header("Authorization", format!("Bearer {t}"));
        }
        r.send().await.unwrap()
    }
}

#[tokio::test]
async fn metadata_documents() {
    let s = start(true).await;
    let expected = json!({
        "resource": "https://mcp.example.test/mcp",
        "authorization_servers": ["https://mcp.example.test"],
        "bearer_methods_supported": ["header"],
    });
    for path in [
        "/.well-known/oauth-protected-resource",
        "/.well-known/oauth-protected-resource/mcp",
    ] {
        let v: Value = s
            .req(Method::GET, path)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(v, expected, "{path}");
    }
    let v: Value = s
        .req(Method::GET, "/.well-known/oauth-authorization-server")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        v,
        json!({
            "issuer": "https://mcp.example.test",
            "authorization_endpoint": "https://mcp.example.test/authorize",
            "token_endpoint": "https://mcp.example.test/token",
            "registration_endpoint": "https://mcp.example.test/register",
            "response_types_supported": ["code"],
            "grant_types_supported": ["authorization_code", "refresh_token"],
            "code_challenge_methods_supported": ["S256"],
            "token_endpoint_auth_methods_supported": ["none"],
        })
    );
}

#[tokio::test]
async fn mcp_without_a_token_is_401_with_the_challenge() {
    let s = start(true).await;
    for bearer in [None, Some("nope")] {
        let res = s.mcp(bearer, "tools/list").await;
        assert_eq!(res.status(), 401);
        assert_eq!(
            res.headers()["www-authenticate"],
            "Bearer resource_metadata=\"https://mcp.example.test/.well-known/oauth-protected-resource\""
        );
        let v: Value = res.json().await.unwrap();
        assert_eq!(v, json!({}));
    }
    // Other paths never reach tool data either.
    let res = s.req(Method::GET, "/mcp/anything").send().await.unwrap();
    assert_eq!(res.status(), 401);
}

#[tokio::test]
async fn registration_accepts_claude_and_refuses_other_callbacks() {
    let s = start(true).await;
    let res = s.register(CLAUDE_CALLBACK).await;
    assert_eq!(res.status(), 201);
    assert_eq!(res.headers()["cache-control"], "no-store");
    let v: Value = res.json().await.unwrap();
    assert!(!v["client_id"].as_str().unwrap().is_empty());
    assert_eq!(v["redirect_uris"], json!([CLAUDE_CALLBACK]));
    assert_eq!(v["token_endpoint_auth_method"], "none");
    assert_eq!(
        v["grant_types"],
        json!(["authorization_code", "refresh_token"])
    );
    assert_eq!(v["response_types"], json!(["code"]));

    let res = s.register("https://evil.example/cb").await;
    assert_eq!(res.status(), 400);
    let v: Value = res.json().await.unwrap();
    assert_eq!(v, json!({"error": "invalid_redirect_uri"}));

    let res = s
        .req(Method::POST, "/register")
        .json(&json!({"redirect_uris": "x"}))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 400);
    assert_eq!(
        res.json::<Value>().await.unwrap(),
        json!({"error": "invalid_client_metadata"})
    );

    // A long client name is accepted (truncated); an oversized body is refused.
    let res = s
        .req(Method::POST, "/register")
        .json(&json!({"redirect_uris": [CLAUDE_CALLBACK], "client_name": "x".repeat(5000)}))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 201);
    let res = s
        .req(Method::POST, "/register")
        .json(&json!({"redirect_uris": [CLAUDE_CALLBACK], "client_name": "x".repeat(40_000)}))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 413);
}

#[tokio::test]
async fn authorize_page_and_passphrase() {
    let s = start(true).await;
    let cid = s.client_id().await;
    let challenge = pkce_s256(VERIFIER);

    let query = form(&Server::authorize_pairs(&cid, &challenge));
    let res = s
        .req(Method::GET, &format!("/authorize?{query}"))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200);
    let h = res.headers().clone();
    assert_eq!(
        h["content-security-policy"],
        "default-src 'none'; style-src 'unsafe-inline'; form-action 'self' https://claude.ai"
    );
    assert_eq!(h["x-frame-options"], "DENY");
    assert_eq!(h["referrer-policy"], "no-referrer");
    let html = res.text().await.unwrap();
    assert!(
        html.contains("合言葉") && html.contains("許可する"),
        "{html}"
    );
    assert!(html.contains("viewport"));
    assert!(html.contains("許可すると claude.ai に戻ります"), "{html}");
    // Values are escaped: state `st<1>` must not appear raw.
    assert!(
        html.contains("st&lt;1&gt;") && !html.contains("st<1>"),
        "{html}"
    );

    // An unknown client or callback gets a generic Japanese 400, never the rules' English.
    let bad = form(&Server::authorize_pairs("nobody", &challenge));
    let res = s
        .req(Method::GET, &format!("/authorize?{bad}"))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 400);
    let text = res.text().await.unwrap();
    assert!(text.contains("この要求は受け付けられません"), "{text}");
    assert!(
        !text.contains("redirect") && !text.contains("not"),
        "{text}"
    );

    let res = s
        .post_authorize(&cid, &challenge, "wrong wrong wrong")
        .await;
    assert_eq!(res.status(), 401);
    assert!(res.text().await.unwrap().contains("合言葉が違います"));

    let res = s.post_authorize(&cid, &challenge, PASSPHRASE).await;
    assert_eq!(res.status(), 302);
    let loc = Url::parse(res.headers()["location"].to_str().unwrap()).unwrap();
    assert_eq!(loc.as_str().split('?').next().unwrap(), CLAUDE_CALLBACK);
    let q: std::collections::HashMap<_, _> = loc.query_pairs().into_owned().collect();
    assert!(!q["code"].is_empty());
    assert_eq!(q["state"], "st<1>");
}

#[tokio::test]
async fn five_wrong_passphrases_lock_the_page() {
    let s = start(true).await;
    let cid = s.client_id().await;
    let challenge = pkce_s256(VERIFIER);
    for _ in 0..4 {
        assert_eq!(
            s.post_authorize(&cid, &challenge, "wrong wrong wrong")
                .await
                .status(),
            401
        );
    }
    let res = s
        .post_authorize(&cid, &challenge, "wrong wrong wrong")
        .await;
    assert_eq!(res.status(), 429);
    assert!(res.headers().contains_key("retry-after"));
    assert!(
        res.text()
            .await
            .unwrap()
            .contains("しばらく待ってからもう一度試してください")
    );
    // Even the right passphrase waits.
    assert_eq!(
        s.post_authorize(&cid, &challenge, PASSPHRASE)
            .await
            .status(),
        429
    );
}

#[tokio::test]
async fn token_flow_tools_and_refresh_rotation() {
    let s = start(true).await;
    let (cid, tokens) = s.sign_in().await;
    assert_eq!(tokens["token_type"], "Bearer");
    let access = tokens["access_token"].as_str().unwrap().to_string();
    let refresh = tokens["refresh_token"].as_str().unwrap().to_string();

    // The token response is not cached.
    let res = s
        .token(&[
            ("grant_type", "authorization_code"),
            ("client_id", &cid),
            ("code", "used"),
        ])
        .await;
    assert_eq!(res.status(), 400);
    assert_eq!(res.headers()["cache-control"], "no-store");
    assert_eq!(
        res.json::<Value>().await.unwrap(),
        json!({"error": "invalid_request"})
    );

    // A used code is invalid_grant: redo the exchange with a fresh code and repeat it.
    let challenge = pkce_s256(VERIFIER);
    let res = s.post_authorize(&cid, &challenge, PASSPHRASE).await;
    let loc = Url::parse(res.headers()["location"].to_str().unwrap()).unwrap();
    let code = loc
        .query_pairs()
        .find(|(k, _)| k == "code")
        .unwrap()
        .1
        .to_string();
    let exchange = [
        ("grant_type", "authorization_code"),
        ("client_id", cid.as_str()),
        ("code", code.as_str()),
        ("redirect_uri", CLAUDE_CALLBACK),
        ("code_verifier", VERIFIER),
    ];
    assert_eq!(s.token(&exchange).await.status(), 200);
    let res = s.token(&exchange).await;
    assert_eq!(res.status(), 400);
    assert_eq!(
        res.json::<Value>().await.unwrap(),
        json!({"error": "invalid_grant"})
    );

    // The access token opens /mcp: 12 tools.
    let v: Value = s
        .mcp(Some(&access), "tools/list")
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(v["result"]["tools"].as_array().unwrap().len(), 12);

    // Refresh rotates: the old access token stops working.
    let res = s
        .token(&[
            ("grant_type", "refresh_token"),
            ("client_id", &cid),
            ("refresh_token", &refresh),
        ])
        .await;
    assert_eq!(res.status(), 200);
    let new: Value = res.json().await.unwrap();
    let new_access = new["access_token"].as_str().unwrap();
    assert_ne!(new_access, access);
    assert_eq!(s.mcp(Some(&access), "tools/list").await.status(), 401);
    assert_eq!(s.mcp(Some(new_access), "tools/list").await.status(), 200);
    // The old refresh token is dead too.
    let res = s
        .token(&[
            ("grant_type", "refresh_token"),
            ("client_id", &cid),
            ("refresh_token", &refresh),
        ])
        .await;
    assert_eq!(res.status(), 400);
    assert_eq!(
        res.json::<Value>().await.unwrap(),
        json!({"error": "invalid_grant"})
    );

    let res = s.token(&[("grant_type", "password")]).await;
    assert_eq!(
        res.json::<Value>().await.unwrap(),
        json!({"error": "unsupported_grant_type"})
    );
}

#[tokio::test]
async fn a_refresh_token_that_no_longer_works_is_invalid_grant() {
    let s = start(true).await;
    let (cid, tokens) = s.sign_in().await;
    let refresh = tokens["refresh_token"].as_str().unwrap().to_string();

    // Reopen the same state with another passphrase hash: every client and token is gone.
    let root = s._tmp.as_ref().unwrap().path().to_path_buf();
    let t = start_in(None, root, "data2", "another passphrase", true).await;
    let res = t
        .token(&[
            ("grant_type", "refresh_token"),
            ("client_id", &cid),
            ("refresh_token", &refresh),
        ])
        .await;
    assert_eq!(res.status(), 400);
    assert_eq!(
        res.json::<Value>().await.unwrap(),
        json!({"error": "invalid_grant"})
    );

    // On the code exchange an unknown client is invalid_client with 401.
    let res = t
        .token(&[
            ("grant_type", "authorization_code"),
            ("client_id", &cid),
            ("code", "x"),
            ("redirect_uri", CLAUDE_CALLBACK),
            ("code_verifier", VERIFIER),
        ])
        .await;
    assert_eq!(res.status(), 401);
    assert_eq!(
        res.json::<Value>().await.unwrap(),
        json!({"error": "invalid_client"})
    );
}

#[tokio::test]
async fn other_host_names_get_421() {
    let s = start(true).await;
    let res = s
        .http
        .post(format!("{}/mcp", s.base))
        .header("Host", "evil.example")
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 421);
    assert!(
        res.text()
            .await
            .unwrap()
            .contains("このホスト名では受け付けません")
    );
    // Also on the OAuth routes.
    let res = s
        .http
        .get(format!("{}/.well-known/oauth-authorization-server", s.base))
        .header("Host", "evil.example")
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 421);
}

#[tokio::test]
async fn without_a_public_url_only_loopback_hosts_and_no_oauth() {
    let mut s = start(false).await;
    // A Funnel-style request is refused.
    assert_eq!(s.mcp(None, "tools/list").await.status(), 421);
    // Loopback reaches /mcp without a token, and there are no OAuth routes.
    s.host = "127.0.0.1";
    let res = s.mcp(None, "tools/list").await;
    assert_eq!(res.status(), 200);
    let v: Value = res.json().await.unwrap();
    assert_eq!(v["result"]["tools"].as_array().unwrap().len(), 12);
    let res = s
        .req(Method::GET, "/.well-known/oauth-authorization-server")
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 404);
}

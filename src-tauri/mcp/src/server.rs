//! Startup of the headless server.

use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::{Local, NaiveDateTime};
use powertodo_core::store::paths::Paths;
use powertodo_core::store::project_store::ProjectStore;
use powertodo_core::sync::PlanMode;
use powertodo_core::sync::is_sync_target;
use powertodo_core::sync::resolve::ResolveError;
use powertodo_core::sync::state::BackendKind;
use powertodo_core::sync::tls::install_crypto_provider;
use powertodo_core::sync::webdav::{WebDavBackend, resolve_nas_url};
use powertodo_core::sync::{RunOutcome, SyncEngine, SyncReason};

use crate::auth::{AuthConfig, AuthState};
use crate::config::Config;
use crate::host::{HeadlessHost, save_dirty};
use crate::oauth_http::{self, OAuthCtx};
use crate::service::{Service, Store, SyncRequester};
use crate::tools::PowerToDoTools;
use axum::extract::{Request, State};
use axum::http::{StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};

pub fn is_loopback(addr: &SocketAddr) -> bool {
    addr.ip().is_loopback()
}

/// Where the first NAS import stands, kept in the state folder (never in the data folder).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MirrorMark {
    /// No marker: the NAS has not been looked at on this server yet.
    Absent,
    /// The import was started but did not finish; the folder may hold only part of the NAS.
    Pending,
    /// The import finished, or the folder already had data when the NAS was first set.
    Done,
}

const MIRROR_MARK_FILE: &str = "initial-mirror";

/// The data folder as the marker records it: canonical when it can be, else as given.
fn marker_path(data_dir: &Path) -> String {
    std::fs::canonicalize(data_dir)
        .unwrap_or_else(|_| data_dir.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

impl MirrorMark {
    /// Reads the marker for `data_dir`. The file has two lines: the state (`pending` or
    /// `done`), then the canonical data folder it was written for. A marker for another folder
    /// counts as absent. An old one-line marker counts as being for this folder.
    pub fn read(state_dir: &Path, data_dir: &Path) -> MirrorMark {
        let Ok(text) = std::fs::read_to_string(state_dir.join(MIRROR_MARK_FILE)) else {
            return MirrorMark::Absent;
        };
        let mut lines = text.lines();
        let state = lines.next().unwrap_or("").trim();
        if let Some(path) = lines.next().map(str::trim)
            && !path.is_empty()
            && path != marker_path(data_dir)
        {
            return MirrorMark::Absent;
        }
        if state == "done" {
            MirrorMark::Done
        } else {
            MirrorMark::Pending
        }
    }

    pub fn write(state_dir: &Path, data_dir: &Path, mark: MirrorMark) -> std::io::Result<()> {
        let state = match mark {
            MirrorMark::Done => "done",
            _ => "pending",
        };
        std::fs::write(
            state_dir.join(MIRROR_MARK_FILE),
            format!("{state}\n{}\n", marker_path(data_dir)),
        )
    }
}

/// A fresh data folder with a NAS: take the NAS's files before anything else, so the server
/// starts from the shared data instead of an empty book. A first import that did not finish
/// leaves the marker pending, so the next start is still fresh even when part of the files
/// arrived. A folder that already had workbooks when the NAS was first set is not fresh.
pub fn needs_initial_mirror(
    data_dir_had_xlsx: bool,
    nas_configured: bool,
    mark: MirrorMark,
) -> bool {
    nas_configured
        && match mark {
            MirrorMark::Done => false,
            MirrorMark::Pending => true,
            MirrorMark::Absent => !data_dir_had_xlsx,
        }
}

/// An IP literal as it is, otherwise the first address the system resolver gives.
pub fn resolve_host(host: &str) -> Result<IpAddr, ResolveError> {
    if let Ok(ip) = host.parse::<IpAddr>() {
        return Ok(ip);
    }
    (host, 0)
        .to_socket_addrs()
        .map_err(|e| ResolveError::Failed(e.to_string()))?
        .next()
        .map(|a| a.ip())
        .ok_or_else(|| ResolveError::Failed(format!("{host} のアドレスが見つかりません")))
}

struct EngineRequester(SyncEngine);

impl SyncRequester for EngineRequester {
    fn after_save(&self) {
        self.0.request(SyncReason::AfterSave);
    }
}

/// Used without a NAS: nothing to sync.
struct NoSync;

impl SyncRequester for NoSync {
    fn after_save(&self) {}
}

/// Whether the folder holds a real workbook (the common book or a project's). Excel's lock
/// files (`~$x.xlsx`), conflict copies and the like are not workbooks.
fn has_sync_target(dir: &Path) -> bool {
    std::fs::read_dir(dir).is_ok_and(|entries| {
        entries
            .flatten()
            .any(|e| e.file_name().to_str().is_some_and(is_sync_target))
    })
}

fn now() -> NaiveDateTime {
    Local::now().naive_local()
}

pub async fn run(config: Config) -> Result<(), String> {
    install_crypto_provider();
    if !is_loopback(&config.listen) {
        return Err(format!(
            "ループバックのアドレスでしか待ち受けません (公開は Tailscale Funnel で行います): {}",
            config.listen
        ));
    }
    std::fs::create_dir_all(&config.state_dir).map_err(|e| {
        format!(
            "状態のフォルダを作れません ({}): {e}",
            config.state_dir.display()
        )
    })?;
    let had_xlsx = has_sync_target(&config.data_dir);
    let mut project_store = ProjectStore::open(Paths::new(config.data_dir.clone()), now, true)
        .map_err(|e| format!("データフォルダを開けません: {e}"))?;
    project_store.set_activity_device(Some(crate::service::MCP_DEVICE.into()));
    if let Err(e) = project_store.import_activity_once() {
        eprintln!("activity import failed: {e}");
    }
    if let Err(e) = save_dirty(&mut project_store) {
        eprintln!("startup save failed: {}", crate::tools::kind_of(&e));
    }
    let store: Store = Arc::new(Mutex::new(Some(project_store)));

    let engine = SyncEngine::new(config.state_dir.clone());
    let host = Arc::new(HeadlessHost::new(store.clone()));
    let mut sync_loop: Option<tokio::task::JoinHandle<()>> = None;
    let sync: Arc<dyn SyncRequester> = match &config.nas {
        Some(nas) => {
            let resolved = resolve_nas_url(&nas.url, resolve_host)
                .map_err(|e| format!("NAS の URL を使えません: {e}"))?;
            let backend = WebDavBackend::new(
                resolved,
                nas.user.clone(),
                nas.password.clone(),
                nas.proxy.clone(),
            )
            .map_err(|e| format!("NAS につなげません: {e}"))?;
            // The engine runs nothing without a target, so the target is set first; the run
            // that `set_backend` asks for waits for the loop, which starts after the mirror.
            engine.set_backend(Some(Arc::new(backend)), BackendKind::Nas, &nas.url);
            let mark = MirrorMark::read(&config.state_dir, &config.data_dir);
            if needs_initial_mirror(had_xlsx, true, mark) {
                eprintln!("data folder is fresh: importing the NAS contents");
                MirrorMark::write(&config.state_dir, &config.data_dir, MirrorMark::Pending)
                    .map_err(|e| format!("状態のフォルダに書けません: {e}"))?;
                let report = engine
                    .run_mirror(host.as_ref(), PlanMode::MirrorRemote)
                    .await;
                eprintln!(
                    "import: {:?} (downloaded {}, failed {})",
                    report.outcome,
                    report.downloaded.len(),
                    report.failed.len()
                );
                if report.outcome != RunOutcome::Done || !report.failed.is_empty() {
                    return Err(format!(
                        "NAS の内容を取り込めませんでした: {:?} (失敗 {} 件)",
                        report.outcome,
                        report.failed.len()
                    ));
                }
                MirrorMark::write(&config.state_dir, &config.data_dir, MirrorMark::Done)
                    .map_err(|e| format!("状態のフォルダに書けません: {e}"))?;
            } else if mark == MirrorMark::Absent {
                // The folder already had data when the NAS was first set: never import over it.
                MirrorMark::write(&config.state_dir, &config.data_dir, MirrorMark::Done)
                    .map_err(|e| format!("状態のフォルダに書けません: {e}"))?;
            }
            sync_loop = Some(tokio::spawn(engine.clone().run_loop(host.clone())));
            Arc::new(EngineRequester(engine.clone()))
        }
        None => {
            eprintln!("no NAS configured: sync is off");
            Arc::new(NoSync)
        }
    };
    let service = Arc::new(Service::new(store, sync, config.author.clone()));

    // A corrupt oauth.json stops the start here (the owner moves it aside; clients reconnect).
    let mut allowed_hosts = loopback_hosts();
    let auth = match (&config.public_url, &config.passphrase_hash) {
        (Some(url), Some(hash)) => {
            let base = url.as_str().trim_end_matches('/').to_string();
            if let Some(host) = url.host_str() {
                allowed_hosts.push(host.to_ascii_lowercase());
            }
            let auth_config = AuthConfig::new(format!("{base}/mcp"), base, hash.clone());
            let state = AuthState::open(&config.state_dir, auth_config, || {
                chrono::Utc::now().timestamp()
            })
            .map_err(|e| format!("OAuth の状態を開けません: {e:?}"))?;
            eprintln!("oauth is on: /mcp needs a bearer token");
            Some(Arc::new(Mutex::new(state)))
        }
        (Some(_), None) => {
            return Err("POWERTODO_MCP_PUBLIC_URL needs POWERTODO_MCP_PASSPHRASE_HASH".into());
        }
        _ => None,
    };

    let listener = tokio::net::TcpListener::bind(config.listen)
        .await
        .map_err(|e| format!("{} で待ち受けられません: {e}", config.listen))?;
    eprintln!(
        "listening on {} (/mcp)",
        listener.local_addr().unwrap_or(config.listen)
    );
    let served = axum::serve(listener, router(service, auth, allowed_hosts))
        .with_graceful_shutdown(shutdown_signal())
        .await;
    eprintln!("shutting down");
    if let Some(handle) = sync_loop {
        stop_sync(&engine, handle).await;
    }
    served.map_err(|e| format!("サーバーが止まりました: {e}"))
}

/// How long shutdown waits for a sync run in progress.
const SHUTDOWN_IDLE_WAIT: Duration = Duration::from_secs(20);

/// Stops the sync loop: no new run starts, a run in progress gets up to 20 seconds to finish,
/// then the loop is aborted. Returns whether the engine went idle in time.
async fn stop_sync(engine: &SyncEngine, sync_loop: tokio::task::JoinHandle<()>) -> bool {
    engine.pause_for_update();
    let idle = engine.wait_idle(SHUTDOWN_IDLE_WAIT).await;
    sync_loop.abort();
    eprintln!("shutdown: sync idle={idle}");
    idle
}

/// The host names every mode accepts.
pub fn loopback_hosts() -> Vec<String> {
    ["localhost", "127.0.0.1", "::1"].map(String::from).to_vec()
}

/// The host name of a `Host` header value, lower-cased, without the port.
fn host_name(value: &str) -> String {
    let value = value.trim();
    let name = if let Some(rest) = value.strip_prefix('[') {
        rest.split(']').next().unwrap_or(rest)
    } else {
        match value.rsplit_once(':') {
            Some((h, port)) if !h.contains(':') && port.bytes().all(|b| b.is_ascii_digit()) => h,
            _ => value,
        }
    };
    name.to_ascii_lowercase()
}

/// Every route, both modes: a request for any other host name (such as a Funnel request when no
/// public URL is set) is refused.
async fn host_check(State(allowed): State<Arc<Vec<String>>>, req: Request, next: Next) -> Response {
    let host = req
        .headers()
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .map(host_name)
        .or_else(|| req.uri().host().map(host_name));
    if host.is_some_and(|h| allowed.iter().any(|a| a.eq_ignore_ascii_case(&h))) {
        return next.run(req).await;
    }
    (
        StatusCode::MISDIRECTED_REQUEST,
        [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        "このホスト名では受け付けません",
    )
        .into_response()
}

/// The HTTP surface: the MCP endpoint at `/mcp`. Stateless with plain JSON responses, so a
/// client needs no session header. With `auth`, `/mcp` needs a bearer token and the OAuth
/// endpoints are served; without it there is neither (local use). `allowed_hosts` is checked
/// on every route and handed to rmcp as well.
pub fn router(
    service: Arc<Service>,
    auth: Option<Arc<Mutex<AuthState>>>,
    allowed_hosts: Vec<String>,
) -> axum::Router {
    let mcp = StreamableHttpService::new(
        move || Ok(PowerToDoTools::new(service.clone())),
        LocalSessionManager::default().into(),
        StreamableHttpServerConfig::default()
            .with_legacy_session_mode(false)
            .with_json_response(true)
            .with_allowed_hosts(allowed_hosts.clone()),
    );
    let mut app = axum::Router::new().nest_service("/mcp", mcp);
    if let Some(auth) = auth {
        let ctx = OAuthCtx::new(auth);
        app = app
            .layer(middleware::from_fn_with_state(
                ctx.clone(),
                oauth_http::require_bearer,
            ))
            .merge(oauth_http::routes(ctx));
    }
    app.layer(middleware::from_fn_with_state(
        Arc::new(allowed_hosts),
        host_check,
    ))
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        match signal(SignalKind::terminate()) {
            Ok(mut term) => {
                tokio::select! {
                    _ = ctrl_c => {}
                    _ = term.recv() => {}
                }
            }
            Err(_) => ctrl_c.await,
        }
    }
    #[cfg(not(unix))]
    ctrl_c.await;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn addr(s: &str) -> SocketAddr {
        s.parse().unwrap()
    }

    #[test]
    fn loopback_addresses() {
        assert!(is_loopback(&addr("127.0.0.1:8787")));
        assert!(is_loopback(&addr("127.1.2.3:1")));
        assert!(is_loopback(&addr("[::1]:8787")));
        assert!(!is_loopback(&addr("0.0.0.0:8787")));
        assert!(!is_loopback(&addr("[::]:8787")));
        assert!(!is_loopback(&addr("192.168.1.10:8787")));
    }

    #[test]
    fn host_names_lose_their_port_and_case() {
        assert_eq!(host_name("127.0.0.1:8787"), "127.0.0.1");
        assert_eq!(host_name("Mcp.Example.Test"), "mcp.example.test");
        assert_eq!(host_name("mcp.example.test:443"), "mcp.example.test");
        assert_eq!(host_name("[::1]:8787"), "::1");
        assert_eq!(host_name("[::1]"), "::1");
        assert_eq!(host_name("localhost:1"), "localhost");
    }

    #[test]
    fn initial_mirror_only_for_a_fresh_folder_with_a_nas() {
        use MirrorMark::*;
        assert!(needs_initial_mirror(false, true, Absent));
        assert!(!needs_initial_mirror(true, true, Absent));
        assert!(!needs_initial_mirror(false, false, Absent));
        assert!(!needs_initial_mirror(true, false, Absent));
        // A first import that did not finish stays fresh, even with part of the files in.
        assert!(needs_initial_mirror(true, true, Pending));
        assert!(needs_initial_mirror(false, true, Pending));
        assert!(!needs_initial_mirror(false, true, Done));
        assert!(!needs_initial_mirror(true, true, Done));
    }

    #[test]
    fn the_mirror_marker_lives_in_the_state_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("data");
        std::fs::create_dir_all(&data).unwrap();
        assert_eq!(MirrorMark::read(tmp.path(), &data), MirrorMark::Absent);
        MirrorMark::write(tmp.path(), &data, MirrorMark::Pending).unwrap();
        assert_eq!(MirrorMark::read(tmp.path(), &data), MirrorMark::Pending);
        MirrorMark::write(tmp.path(), &data, MirrorMark::Done).unwrap();
        assert_eq!(MirrorMark::read(tmp.path(), &data), MirrorMark::Done);
        // Two lines: the state, then the canonical data folder.
        let text = std::fs::read_to_string(tmp.path().join("initial-mirror")).unwrap();
        let mut lines = text.lines();
        assert_eq!(lines.next(), Some("done"));
        assert_eq!(
            lines.next().map(Path::new),
            Some(std::fs::canonicalize(&data).unwrap().as_path())
        );
    }

    #[test]
    fn a_marker_for_another_folder_counts_as_absent() {
        let tmp = tempfile::tempdir().unwrap();
        let (old, new) = (tmp.path().join("old"), tmp.path().join("new"));
        std::fs::create_dir_all(&old).unwrap();
        std::fs::create_dir_all(&new).unwrap();
        // Pending for another folder, the current folder has data: no copy, then done.
        MirrorMark::write(tmp.path(), &old, MirrorMark::Pending).unwrap();
        let mark = MirrorMark::read(tmp.path(), &new);
        assert_eq!(mark, MirrorMark::Absent);
        assert!(!needs_initial_mirror(true, true, mark));
        MirrorMark::write(tmp.path(), &new, MirrorMark::Done).unwrap();
        assert_eq!(MirrorMark::read(tmp.path(), &new), MirrorMark::Done);
        // Done for another folder, the current folder is empty: copy.
        MirrorMark::write(tmp.path(), &old, MirrorMark::Done).unwrap();
        let mark = MirrorMark::read(tmp.path(), &new);
        assert_eq!(mark, MirrorMark::Absent);
        assert!(needs_initial_mirror(false, true, mark));
    }

    #[test]
    fn an_old_one_line_marker_is_for_the_current_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("data");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::write(tmp.path().join("initial-mirror"), "done").unwrap();
        let mark = MirrorMark::read(tmp.path(), &data);
        assert_eq!(mark, MirrorMark::Done);
        assert!(!needs_initial_mirror(false, true, mark));
        std::fs::write(tmp.path().join("initial-mirror"), "pending").unwrap();
        assert_eq!(MirrorMark::read(tmp.path(), &data), MirrorMark::Pending);
    }

    #[test]
    fn resolve_host_passes_ip_literals_and_resolves_names() {
        assert_eq!(
            resolve_host("127.0.0.1").unwrap(),
            "127.0.0.1".parse::<IpAddr>().unwrap()
        );
        assert!(resolve_host("localhost").is_ok());
        assert!(resolve_host("no-such-host.invalid").is_err());
    }

    #[test]
    fn lock_files_are_not_workbooks() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(!has_sync_target(tmp.path()));
        std::fs::write(tmp.path().join("~$x.xlsx"), b"lock").unwrap();
        std::fs::write(tmp.path().join("notes.txt"), b"").unwrap();
        assert!(!has_sync_target(tmp.path()));
        std::fs::write(tmp.path().join("仕事.xlsx"), b"").unwrap();
        assert!(has_sync_target(tmp.path()));
    }

    #[tokio::test]
    async fn stopping_an_engine_without_a_target_returns_at_once() {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("data");
        let store: Store = Arc::new(Mutex::new(Some(
            ProjectStore::open(Paths::new(data), now, true).unwrap(),
        )));
        let engine = SyncEngine::new(tmp.path().join("state"));
        let host = Arc::new(HeadlessHost::new(store));
        let handle = tokio::spawn(engine.clone().run_loop(host));
        let idle = tokio::time::timeout(Duration::from_secs(5), stop_sync(&engine, handle))
            .await
            .expect("must not wait for the full idle timeout");
        assert!(idle);
        assert!(engine.status().paused);
    }

    #[tokio::test]
    async fn a_non_loopback_listen_address_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let config = Config {
            data_dir: tmp.path().join("data"),
            state_dir: tmp.path().join("state"),
            listen: addr("0.0.0.0:0"),
            author: "Claude".into(),
            nas: None,
            public_url: None,
            passphrase_hash: None,
        };
        let e = run(config).await.unwrap_err();
        assert_eq!(
            e,
            "ループバックのアドレスでしか待ち受けません (公開は Tailscale Funnel で行います): 0.0.0.0:0"
        );
        // Nothing was created before the refusal.
        assert!(!tmp.path().join("state").exists());
    }
}

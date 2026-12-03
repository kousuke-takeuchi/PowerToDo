//! Startup of the headless server.

use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::path::Path;
use std::sync::{Arc, Mutex};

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

use crate::config::Config;
use crate::host::{HeadlessHost, save_dirty};
use crate::service::{Service, Store, SyncRequester};
use crate::tools::PowerToDoTools;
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

impl MirrorMark {
    pub fn read(state_dir: &Path) -> MirrorMark {
        match std::fs::read_to_string(state_dir.join(MIRROR_MARK_FILE)) {
            Ok(t) if t.trim() == "done" => MirrorMark::Done,
            Ok(_) => MirrorMark::Pending,
            Err(_) => MirrorMark::Absent,
        }
    }

    pub fn write(state_dir: &Path, mark: MirrorMark) -> std::io::Result<()> {
        let text = match mark {
            MirrorMark::Done => "done",
            _ => "pending",
        };
        std::fs::write(state_dir.join(MIRROR_MARK_FILE), text)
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
            "認証がまだ無いので、ループバックのアドレスでしか待ち受けません: {}",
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
            let mark = MirrorMark::read(&config.state_dir);
            if needs_initial_mirror(had_xlsx, true, mark) {
                eprintln!("data folder is fresh: importing the NAS contents");
                MirrorMark::write(&config.state_dir, MirrorMark::Pending)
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
                MirrorMark::write(&config.state_dir, MirrorMark::Done)
                    .map_err(|e| format!("状態のフォルダに書けません: {e}"))?;
            } else if mark == MirrorMark::Absent {
                // The folder already had data when the NAS was first set: never import over it.
                MirrorMark::write(&config.state_dir, MirrorMark::Done)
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

    let listener = tokio::net::TcpListener::bind(config.listen)
        .await
        .map_err(|e| format!("{} で待ち受けられません: {e}", config.listen))?;
    eprintln!(
        "listening on {} (/mcp)",
        listener.local_addr().unwrap_or(config.listen)
    );
    let served = axum::serve(listener, router(service))
        .with_graceful_shutdown(shutdown_signal())
        .await;
    eprintln!("shutting down");
    // Stop the sync loop explicitly rather than relying on the runtime being dropped.
    if let Some(handle) = sync_loop {
        handle.abort();
    }
    served.map_err(|e| format!("サーバーが止まりました: {e}"))
}

/// The HTTP surface: the MCP endpoint at `/mcp`. Stateless with plain JSON responses, so a
/// client needs no session header.
pub fn router(service: Arc<Service>) -> axum::Router {
    let mcp = StreamableHttpService::new(
        move || Ok(PowerToDoTools::new(service.clone())),
        LocalSessionManager::default().into(),
        StreamableHttpServerConfig::default()
            .with_legacy_session_mode(false)
            .with_json_response(true),
    );
    axum::Router::new().nest_service("/mcp", mcp)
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
        assert_eq!(MirrorMark::read(tmp.path()), MirrorMark::Absent);
        MirrorMark::write(tmp.path(), MirrorMark::Pending).unwrap();
        assert_eq!(MirrorMark::read(tmp.path()), MirrorMark::Pending);
        MirrorMark::write(tmp.path(), MirrorMark::Done).unwrap();
        assert_eq!(MirrorMark::read(tmp.path()), MirrorMark::Done);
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
    async fn a_non_loopback_listen_address_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let config = Config {
            data_dir: tmp.path().join("data"),
            state_dir: tmp.path().join("state"),
            listen: addr("0.0.0.0:0"),
            author: "Claude".into(),
            nas: None,
        };
        let e = run(config).await.unwrap_err();
        assert_eq!(
            e,
            "認証がまだ無いので、ループバックのアドレスでしか待ち受けません: 0.0.0.0:0"
        );
        // Nothing was created before the refusal.
        assert!(!tmp.path().join("state").exists());
    }
}

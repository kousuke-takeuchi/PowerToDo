//! Running a sync (spec sections 3.3 to 3.5). Each run lists both sides, asks
//! [`plan`] what to do and does it; everything that touches the data folder goes through the
//! store, so the app's own view and its external-change detection stay right.
//! [`SyncEngine::run_loop`] decides when: at start, every 5 minutes, 5 seconds after a save and
//! whenever [`SyncEngine::request`] is called.
//!
//! Locks (see the lock order in `commands`): the store lock is taken briefly to collect the files
//! to leave alone, and around each local write with the reload that follows. It is never held
//! across network I/O. The engine's own lock (`Inner`, the `sync_state` of the lock order) is a
//! leaf: nothing else is taken while it is held. `sync.json` is written under it, so a target
//! switch (`set_backend`, `reset_records`) cannot interleave with a run's save.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use chrono::{DateTime, Local, NaiveDateTime};
use serde::Serialize;
use tokio::sync::Notify;
use tokio::time::Instant;

use super::backend::{BackendError, RemoteFile, StorageBackend};
use super::base::BaseStore;
use super::merge::{Merged, merge_files};
use super::state::{BackendKind, FileRecord, SyncState};
use super::{
    ACTIVITY_KEY_PREFIX, ATTACHMENT_KEY_PREFIX, Action, COMMENT_KEY_PREFIX, DOC_KEY_PREFIX,
    LocalFile, LogFolder, PlanMode, Side, conflict_name, decide, fold, is_activity_leaf,
    is_attachment_key, is_comment_key, is_doc_key, is_log_key, is_sync_target, plan, sha256_hex,
};
use crate::error::AppError;
use crate::store::common_book::COMMON_FILE;
use crate::store::project_store::{ProjectStore, StagedDownload, file_key, stage_download};

/// Key of the common workbook in the store and the saver.
const COMMON_KEY: &str = "_common";

/// How often the engine syncs without being asked.
pub const INTERVAL: Duration = Duration::from_secs(5 * 60);
/// How long after a save its sync runs. More saves in that time join the same run.
pub const AFTER_SAVE_DELAY: Duration = Duration::from_secs(5);

/// Spec 3.3: within this time after a network change or a resume, an offline run is retried.
pub const NETWORK_WINDOW: Duration = Duration::from_secs(30);
pub const NETWORK_RETRY_DELAYS: [Duration; 2] = [Duration::from_secs(5), Duration::from_secs(15)];

/// The delay of the next retry, or `None` when the window is over or both retries were used.
pub fn network_retry_delay(
    since: Option<Instant>,
    now: Instant,
    attempts: u32,
) -> Option<Duration> {
    let since = since?;
    if now.saturating_duration_since(since) > NETWORK_WINDOW {
        return None;
    }
    NETWORK_RETRY_DELAYS.get(attempts as usize).copied()
}

/// Resident sync spec 4.1: how often the target's listing is compared with the last one.
pub const REMOTE_CHECK_INTERVAL: Duration = Duration::from_secs(30);

/// Name to version of the sync targets in `files`.
fn versions(files: &[RemoteFile]) -> BTreeMap<String, String> {
    files
        .iter()
        .filter(|f| {
            is_sync_target(&f.name)
                || is_comment_key(&f.name)
                || is_log_key(&f.name)
                || is_doc_key(&f.name)
                || is_attachment_key(&f.name)
        })
        .map(|f| (f.name.clone(), f.version.clone()))
        .collect()
}

/// `files` (the root's listing) plus the comment files, named `_comments/<leaf>` as their records are.
fn with_comments(mut files: Vec<RemoteFile>, comments: &[RemoteFile]) -> Vec<RemoteFile> {
    files.extend(comments.iter().map(|f| RemoteFile {
        name: format!("{COMMENT_KEY_PREFIX}{}", f.name),
        ..f.clone()
    }));
    files
}

/// `files` plus the files of a log folder, named `<folder>/<leaf>` as their records are.
fn with_log(folder: LogFolder, mut files: Vec<RemoteFile>, log: &[RemoteFile]) -> Vec<RemoteFile> {
    files.extend(log.iter().map(|f| RemoteFile {
        name: format!("{}{}", folder.key_prefix(), f.name),
        ..f.clone()
    }));
    files
}

/// `files` plus the document files, named `_docs/<leaf>` as their records are.
fn with_docs(mut files: Vec<RemoteFile>, docs: &[RemoteFile]) -> Vec<RemoteFile> {
    files.extend(docs.iter().map(|f| RemoteFile {
        name: format!("{DOC_KEY_PREFIX}{}", f.name),
        ..f.clone()
    }));
    files
}

/// `files` plus the attachment blobs, named `_attachments/<leaf>` like the keys the check lists.
fn with_attachments(mut files: Vec<RemoteFile>, blobs: &[RemoteFile]) -> Vec<RemoteFile> {
    files.extend(blobs.iter().map(|f| RemoteFile {
        name: format!("{ATTACHMENT_KEY_PREFIX}{}", f.name),
        ..f.clone()
    }));
    files
}

/// The target's state as far as the sync cares: the sync targets' names and versions, in name
/// order, hashed. Files that are not sync targets (conflict copies, temporaries) are left out,
/// and so are the ids and times (a version changes whenever the content does).
pub fn remote_fingerprint(files: &[RemoteFile]) -> String {
    let mut pairs: Vec<(&str, &str)> = files
        .iter()
        .filter(|f| {
            is_sync_target(&f.name)
                || is_comment_key(&f.name)
                || is_log_key(&f.name)
                || is_doc_key(&f.name)
                || is_attachment_key(&f.name)
        })
        .map(|f| (f.name.as_str(), f.version.as_str()))
        .collect();
    pairs.sort_unstable();
    let mut text = String::new();
    for (name, version) in pairs {
        text.push_str(name);
        text.push('\u{1f}');
        text.push_str(version);
        text.push('\u{1e}');
    }
    sha256_hex(text.as_bytes())
}

/// What one look at the target ([`SyncEngine::check_remote`]) found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckOutcome {
    /// Not looked: no target, refused credentials, paused, a run going or wanted, or the target
    /// changed while the listing was in flight.
    Skipped,
    Unchanged,
    /// Different from the last listing: a run was asked for.
    Changed,
    /// The listing failed.
    Failed,
}

/// Why a sync is asked for (spec section 3.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncReason {
    Startup,
    Interval,
    /// A workbook was written; the sync runs [`AFTER_SAVE_DELAY`] later.
    AfterSave,
    /// 「今すぐ同期」.
    SyncNow,
    /// The sync target or the data folder changed (also when the NAS backend is built again
    /// after Tailscale reached running).
    Settings,
    /// An upload met a concurrent change on the remote; plan again at once.
    Retry,
    /// The network changed or the app came to the front (and its offline retries).
    Network,
    /// The target's listing differs from the last one (resident sync spec 4.1).
    RemoteChanged,
}

impl SyncReason {
    fn delay(self) -> Duration {
        match self {
            SyncReason::AfterSave => AFTER_SAVE_DELAY,
            _ => Duration::ZERO,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SyncPhase {
    Off,
    Syncing,
    Synced,
    Offline,
    Error,
}

/// The `sync-status` event and `sync_status` (spec section 3.5).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncStatusView {
    pub state: SyncPhase,
    /// End of the last complete run, local time `YYYY-MM-DDTHH:MM:SS`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_synced: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// Files the last run left for the next one: unsaved, held, being saved, unreadable, changed
    /// during the run, failed, or caught in a name clash.
    pub pending: u32,
    /// The side whose listing looked wiped. The sync stays stopped until the user picks
    /// [`SyncEngine::run_mirror`] with `MirrorRemote` (local wiped) or `MirrorLocal`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suspect: Option<Side>,
    /// The target refused the credentials (`BackendError::Auth`): no run happens until the
    /// settings change (a new login, 「確かめる」). Only this kind of error is fixed by logging
    /// in again, so the UI offers that only while it is set.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub auth_rejected: bool,
    /// An update is being prepared: syncs wait until it ends or fails.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub paused: bool,
}

impl SyncStatusView {
    fn off() -> Self {
        SyncStatusView {
            state: SyncPhase::Off,
            last_synced: None,
            message: None,
            pending: 0,
            suspect: None,
            auth_rejected: false,
            paused: false,
        }
    }
}

/// What the engine needs from the app. `commands` implements it on the `AppHandle`; tests use a
/// plain struct.
pub trait SyncHost: Send + Sync {
    fn lock_store(&self) -> MutexGuard<'_, Option<ProjectStore>>;
    /// Keys (project name or `"_common"`) whose write is in flight. Called with the store lock
    /// held (the `saving` lock is a leaf).
    fn saving_keys(&self) -> BTreeSet<String>;
    /// `sync-status`.
    fn status_changed(&self, status: &SyncStatusView);
    /// `sync-conflict { file, conflictFile }`.
    fn conflict(&self, file: &str, conflict_file: &str);
    /// Projects re-read from a downloaded file: `project-changed { reason: "sync" }`, and saves
    /// for whatever the reload left dirty.
    fn projects_reloaded(&self, names: &[String]);
    /// The project list or the common workbook changed: `projects-changed`, and saves for what
    /// became dirty.
    fn project_list_changed(&self, common_reloaded: bool);
    /// The sync moved `project`'s file to `archive/` (deleted on the other side): forget its
    /// reminders, as `delete_project` does. Called without the store lock.
    fn project_archived(&self, project: &str);

    /// A sync merge gave local tasks of `project` new Nos, `(old, new)`: what this machine keeps
    /// per task No. (fired reminders) follows them.
    fn tasks_renumbered(&self, _project: &str, _moves: &[(u32, u32)]) {}

    /// Comment files (leaf names) a run wrote here: the screens showing them read them again.
    fn comments_changed(&self, _files: &[String]) {}
    /// Log files (leaf names) a run wrote here: the numbers computed from them are read again.
    fn activity_changed(&self, _files: &[String]) {}
    /// Summary files (`health.<device>.jsonl`, leaf names) a run wrote here: the analysis reads again.
    fn metrics_changed(&self, _files: &[String]) {}
    /// Journal files (leaf names) a run wrote here: the daily report reads again.
    fn journal_changed(&self, _files: &[String]) {}
    /// Document files (leaf names) a run wrote here: the screens showing them read them again.
    fn docs_changed(&self, _files: &[String]) {}
    /// Blobs (leaf names) a run wrote here: a record that waited for its file can show it now.
    fn attachments_changed(&self, _files: &[String]) {}
    /// Right before a normal run: bring the app up to date with the disk and the network (iOS:
    /// external edits, the proxy). `false` skips the run; the request that made it due is spent
    /// (whatever changed asks again). Blocking; the loop calls it off the async threads.
    fn before_run(&self) -> bool {
        true
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RunOutcome {
    /// Nothing ran: no sync target, no data folder, or the target rejected the credentials
    /// earlier (`auth_rejected`).
    #[default]
    NotRun,
    /// Both sides were listed and the plan was carried out. Single files may have failed or
    /// waited (see the report).
    Done,
    /// A side looked wiped; nothing was done.
    Suspect(Side),
    /// The target could not be reached. Nothing more was done; the next run catches up.
    Offline,
    /// The target refused (credentials, space, permission, other) or the data folder could not
    /// be listed.
    Failed,
    /// The sync target or the data folder changed during the run; the rest is left for the next.
    Interrupted,
}

/// What one run did, by file name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SyncReport {
    pub outcome: RunOutcome,
    pub uploaded: Vec<String>,
    pub downloaded: Vec<String>,
    /// Same content on both sides: only the record was written.
    pub recorded: Vec<String>,
    pub archived_local: Vec<String>,
    pub archived_remote: Vec<String>,
    /// `(file, conflict copy)`.
    pub conflicts: Vec<(String, String)>,
    /// Both sides changed and were merged task by task (no conflict copy).
    pub merged: Vec<String>,
    /// Comment files (leaf names) this run uploaded, downloaded, merged or archived (spec ① §3.4).
    pub comments: Vec<String>,
    /// Completion log files (leaf names) this run uploaded, downloaded or merged.
    pub activity: Vec<String>,
    /// Summary files (`_metrics/`, leaf names) this run uploaded, downloaded or merged.
    pub metrics: Vec<String>,
    /// Daily report files (`_journal/`, leaf names) this run uploaded, downloaded or merged.
    pub journal: Vec<String>,
    /// Document files (leaf names) this run uploaded, downloaded, kept both versions of or archived.
    pub docs: Vec<String>,
    /// Attachment blobs (leaf names) this run copied to the target or from it (spec attachments §7).
    pub attachments: Vec<String>,
    /// Left alone from the start: unsaved, held, being saved or unreadable.
    pub skipped: Vec<String>,
    /// Changed (or got unsaved edits) while the run was going; tried again next time.
    pub deferred: Vec<String>,
    /// `(file, message for the user)`.
    pub failed: Vec<(String, String)>,
    /// `(file, app)`: deferred (also in `deferred`) because the app has the file open.
    pub open: Vec<(String, &'static str)>,
    /// Names that differ only in letter case or Unicode normalization.
    pub clashes: Vec<Vec<String>>,
    /// An upload met a concurrent change (`Precondition`): another run was requested.
    pub rerun: bool,
}

impl SyncReport {
    fn pending(&self) -> u32 {
        let n = self.skipped.len()
            + self.deferred.len()
            + self.failed.len()
            + self.clashes.iter().map(Vec::len).sum::<usize>();
        u32::try_from(n).unwrap_or(u32::MAX)
    }

    /// The text of an `error` status for per-file problems, `None` when there were none.
    fn problems(&self) -> Option<String> {
        let mut parts = Vec::new();
        if !self.clashes.is_empty() {
            let names: Vec<String> = self.clashes.iter().map(|c| c.join(" と ")).collect();
            parts.push(format!(
                "名前が大文字・小文字か見えない文字 (文字の符号化) の違いだけで重なっているため同期していません: {}。どちらかの名前を変えてください",
                names.join("、")
            ));
        }
        if let Some((_, message)) = self.failed.first() {
            let more = match self.failed.len() {
                1 => String::new(),
                n => format!(" (ほか {} 件)", n - 1),
            };
            parts.push(format!("{message}{more}"));
        }
        (!parts.is_empty()).then(|| parts.join(" / "))
    }

    /// What the status says, besides any problem, about files that wait for the user: open in
    /// an office app. Not an error.
    fn notice(&self) -> Option<String> {
        let (name, app) = self.open.first()?;
        let more = match self.open.len() {
            1 => String::new(),
            n => format!(" (ほか {} 件)", n - 1),
        };
        Some(format!(
            "「{name}」が {app} で開かれているため、閉じてから同期します{more}。閉じても続くときは、データフォルダにある「~$」か「.~lock.」で始まるファイルを消してください"
        ))
    }

    /// Every name this run left for the next one.
    fn left_over(&self) -> impl Iterator<Item = &String> {
        self.skipped
            .iter()
            .chain(&self.deferred)
            .chain(self.failed.iter().map(|(n, _)| n))
            .chain(self.clashes.iter().flatten())
    }
}

fn suspect_message(side: Side) -> String {
    match side {
        Side::Local => "この PC のデータフォルダが空に見えるため同期を止めました",
        Side::Remote => "同期先が空に見えるため同期を止めました",
    }
    .to_string()
}

/// What the status says once the target refused our credentials. The NAS has 「確かめる」; Google
/// Drive needs a new login (its refresh token is dead).
fn auth_failed_message(kind: BackendKind) -> &'static str {
    match kind {
        BackendKind::Nas => "同期先の認証に失敗しました。設定で接続を確かめるまで同期しません",
        BackendKind::Gdrive => "Google のログインが切れました。もう一度ログインしてください",
    }
}

fn stamp(t: NaiveDateTime) -> String {
    t.format("%Y-%m-%dT%H:%M:%S").to_string()
}

type Clock = Box<dyn Fn() -> NaiveDateTime + Send + Sync>;

#[derive(Clone)]
struct Target {
    backend: Arc<dyn StorageBackend>,
    kind: BackendKind,
    remote_root: String,
}

struct Inner {
    target: Option<Target>,
    /// Bumped by every target change and records reset. A run that started under another value
    /// saves nothing more and no longer changes the status.
    generation: u64,
    /// The target rejected the credentials: no run until a new target (`set_backend`).
    auth_rejected: bool,
    /// When the next run is wanted (`request`).
    due: Option<Instant>,
    /// The wanted run was asked for by [`SyncReason::Retry`] alone (no other reason joined it).
    due_retry: bool,
    /// When the network last changed (or the app resumed): opens the offline retry window.
    network_since: Option<Instant>,
    /// Offline retries used in the current window.
    network_attempts: u32,
    /// The target's fingerprint at the last look or run ([`remote_fingerprint`]). `None` until
    /// the first listing of this target.
    remote_seen: Option<String>,
    status: SyncStatusView,
    /// Set while an app update is being prepared: no new run starts (requests are kept).
    paused: bool,
    /// Where status changes made outside a run go (set by `run_loop`).
    host: Option<Arc<dyn SyncHost>>,
}

struct Shared {
    app_data_dir: PathBuf,
    /// [`REMOTE_CHECK_INTERVAL`] in milliseconds; tests that count listings turn the looks off.
    remote_check_ms: std::sync::atomic::AtomicU64,
    clock: Clock,
    inner: Mutex<Inner>,
    /// Held for a whole run: one run at a time.
    running: tokio::sync::Mutex<()>,
    wake: Notify,
}

/// The sync engine. Cheap to clone (all clones are the same engine).
#[derive(Clone)]
pub struct SyncEngine {
    shared: Arc<Shared>,
}

/// Why a run stops before the end.
enum Stop {
    /// Offline or rejected credentials: the other files would fail the same way.
    Backend(BackendError),
    /// The target or the data folder changed under the run.
    Changed,
}

/// Why one file was not synced.
enum FileError {
    Backend(BackendError),
    /// The whole message for the user (names the file).
    Local(String),
    /// Busy or changed since the plan: the next run looks again.
    Deferred,
    /// Open in an office app (its lock file is there): replacing the file would be undone by
    /// the app's next save. The next run looks again.
    Open(&'static str),
    Changed,
}

impl From<BackendError> for FileError {
    fn from(e: BackendError) -> Self {
        FileError::Backend(e)
    }
}

/// 「「name」を同期できませんでした: …」.
fn failure_text(name: &str, e: impl std::fmt::Display) -> String {
    format!("「{name}」を同期できませんでした: {e}")
}

fn failure(name: &str, e: impl std::fmt::Display) -> FileError {
    FileError::Local(failure_text(name, e))
}

fn missing_remote(name: &str) -> FileError {
    FileError::Local(format!("同期先の「{name}」が見つかりません"))
}

/// Checks a download before it may replace anything (see [`stage_download`]).
fn stage(data_dir: &Path, name: &str, bytes: &[u8]) -> Result<StagedDownload, FileError> {
    stage_download(data_dir, name, bytes).map_err(|e| match e {
        AppError::Corrupt { .. } => {
            FileError::Local(format!("「{name}」を同期先から読み込めません"))
        }
        other => failure(name, other),
    })
}

impl SyncEngine {
    /// `sync.json` lives in `app_data_dir`. No target yet: the status is `off`.
    pub fn new(app_data_dir: PathBuf) -> Self {
        Self::with_clock(app_data_dir, || Local::now().naive_local())
    }

    /// The merge bases kept next to `sync.json` (task-level merge spec section 2).
    pub fn base(&self) -> BaseStore {
        BaseStore::new(&self.shared.app_data_dir)
    }

    pub fn with_clock(
        app_data_dir: PathBuf,
        clock: impl Fn() -> NaiveDateTime + Send + Sync + 'static,
    ) -> Self {
        SyncEngine {
            shared: Arc::new(Shared {
                app_data_dir,
                remote_check_ms: std::sync::atomic::AtomicU64::new(
                    REMOTE_CHECK_INTERVAL.as_millis() as u64,
                ),
                clock: Box::new(clock),
                inner: Mutex::new(Inner {
                    target: None,
                    generation: 0,
                    auth_rejected: false,
                    due: None,
                    due_retry: false,
                    network_since: None,
                    network_attempts: 0,
                    remote_seen: None,
                    status: SyncStatusView::off(),
                    paused: false,
                    host: None,
                }),
                running: tokio::sync::Mutex::new(()),
                wake: Notify::new(),
            }),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.shared.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn remote_check(&self) -> Duration {
        Duration::from_millis(
            self.shared
                .remote_check_ms
                .load(std::sync::atomic::Ordering::Relaxed),
        )
    }

    /// Tests that count the target's listings: no looks between runs.
    #[cfg(test)]
    fn without_remote_checks(&self) {
        self.shared.remote_check_ms.store(
            365 * 24 * 60 * 60 * 1000,
            std::sync::atomic::Ordering::Relaxed,
        );
    }

    fn now(&self) -> NaiveDateTime {
        (self.shared.clock)()
    }

    /// Sets (or with `None` removes) the sync target. Clears `auth_rejected` (the settings
    /// changed) and asks for a run. `kind` and `remote_root` tie `sync.json` to the target: a
    /// different one starts from fresh records (`SyncState::load`). The status shows the last
    /// sync time saved for this target.
    pub fn set_backend(
        &self,
        backend: Option<Arc<dyn StorageBackend>>,
        kind: BackendKind,
        remote_root: &str,
    ) {
        let on = backend.is_some();
        let last = on
            .then(|| SyncState::peek_last_sync(&self.shared.app_data_dir, kind, remote_root))
            .flatten();
        {
            let mut inner = self.lock();
            inner.target = backend.map(|backend| Target {
                backend,
                kind,
                remote_root: remote_root.to_string(),
            });
            inner.generation += 1;
            inner.auth_rejected = false;
            inner.due = None;
            inner.due_retry = false;
            inner.remote_seen = None;
        }
        self.publish(None, None, |s| {
            *s = SyncStatusView {
                state: if on {
                    SyncPhase::Syncing
                } else {
                    SyncPhase::Off
                },
                last_synced: last.map(stamp),
                paused: s.paused,
                ..SyncStatusView::off()
            };
        });
        if on {
            self.request(SyncReason::Settings);
        }
    }

    /// Forgets every record (`sync.json` is removed) and asks for a run, which treats both
    /// sides as new. For an explicit switch of the sync target. A run in progress saves nothing
    /// more.
    pub fn reset_records(&self) {
        let on = {
            let mut inner = self.lock();
            inner.generation += 1;
            inner.remote_seen = None;
            let path = self.shared.app_data_dir.join(SyncState::FILE);
            match std::fs::remove_file(&path) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => eprintln!("could not remove {}: {e}", path.display()),
            }
            self.base().clear();
            inner.target.is_some()
        };
        if on {
            self.publish(None, None, |s| {
                *s = SyncStatusView {
                    state: SyncPhase::Syncing,
                    paused: s.paused,
                    ..SyncStatusView::off()
                };
            });
            self.request(SyncReason::Settings);
        }
    }

    /// Lets runs happen again after the target rejected the credentials. The app attaches a new
    /// backend instead (`set_backend` clears it); tests use this.
    #[cfg(test)]
    pub fn clear_auth_rejected(&self) {
        self.lock().auth_rejected = false;
    }

    pub fn auth_rejected(&self) -> bool {
        self.lock().auth_rejected
    }

    /// Stops new runs from starting while an app update is prepared; requests made meanwhile are
    /// kept for [`SyncEngine::resume`]. A run in progress is not stopped: wait for it with
    /// [`SyncEngine::wait_idle`]. The status shows `paused`.
    pub fn pause_for_update(&self) {
        self.lock().paused = true;
        self.publish(None, None, |s| s.paused = true);
    }

    /// Whether a run is over: `true` once no run is in progress (the next one to start sees the
    /// pause and does nothing), `false` when one is still going after `timeout`.
    pub async fn wait_idle(&self, timeout: Duration) -> bool {
        tokio::time::timeout(timeout, self.shared.running.lock())
            .await
            .is_ok()
    }

    /// Ends the pause (the update failed or was left) and wakes the loop for the requests that
    /// came meanwhile.
    pub fn resume(&self) {
        self.lock().paused = false;
        self.publish(None, None, |s| s.paused = false);
        self.shared.wake.notify_one();
    }

    pub fn status(&self) -> SyncStatusView {
        self.lock().status.clone()
    }

    /// Whether a sync target is set (also while it rejects the credentials).
    pub fn has_target(&self) -> bool {
        self.lock().target.is_some()
    }

    /// Shows `offline` with `message` while the target cannot be built, e.g. the NAS is chosen
    /// but the tailnet connection it needs is down. Keeps the last sync time and asks for no
    /// run: with a target the runs themselves report `offline`, without one there is nothing
    /// to run against. Does nothing when a target is set by now (decided under the engine's
    /// lock): a backend attached meanwhile owns the status.
    pub fn set_offline(&self, message: &str) {
        self.show_without_target(|s| {
            s.state = SyncPhase::Offline;
            s.message = Some(message.to_string());
        });
    }

    /// Shows that the target refuses the credentials while no backend is attached: the app
    /// does not build one for credentials it knows are refused (a NAS may lock the account
    /// after repeated failures). Like [`SyncEngine::set_offline`], nothing happens when a
    /// target is set by now.
    pub fn show_rejected(&self, kind: BackendKind) {
        self.show_without_target(|s| {
            s.state = SyncPhase::Error;
            s.message = Some(auth_failed_message(kind).to_string());
            s.auth_rejected = true;
        });
    }

    fn show_without_target(&self, f: impl FnOnce(&mut SyncStatusView)) {
        let (view, host) = {
            let mut inner = self.lock();
            if inner.target.is_some() {
                return;
            }
            inner.status.pending = 0;
            inner.status.suspect = None;
            inner.status.auth_rejected = false;
            f(&mut inner.status);
            (inner.status.clone(), inner.host.clone())
        };
        if let Some(h) = host {
            h.status_changed(&view);
        }
    }

    /// Asks for a run: now, or [`AFTER_SAVE_DELAY`] later after a save. Requests made before the
    /// run starts (also those made while another run is going) join into one run. Ignored
    /// (`false`) without a target or while the target rejects the credentials: retrying would
    /// only fail again, and a NAS may lock the account after repeated failures.
    pub fn request(&self, reason: SyncReason) -> bool {
        self.request_after(reason, reason.delay())
    }

    /// The network changed or the app came to the front: opens the retry window and asks for a
    /// run.
    pub fn network_changed(&self) {
        {
            let mut inner = self.lock();
            inner.network_since = Some(Instant::now());
            inner.network_attempts = 0;
        }
        self.request(SyncReason::Network);
    }

    /// [`SyncEngine::request`] with the delay chosen by the caller.
    fn request_after(&self, reason: SyncReason, delay: Duration) -> bool {
        {
            let mut inner = self.lock();
            if inner.target.is_none() || inner.auth_rejected {
                return false;
            }
            let at = Instant::now() + delay;
            inner.due_retry =
                reason == SyncReason::Retry && (inner.due.is_none() || inner.due_retry);
            inner.due = Some(inner.due.map_or(at, |d| d.min(at)));
        }
        self.shared.wake.notify_one();
        true
    }

    /// `Some` (and the request is used up) when a requested run is due at `now`; the value is
    /// `true` when that run is a retry after a precondition failure and nothing else.
    fn take_due_run(&self, now: Instant) -> Option<bool> {
        let mut inner = self.lock();
        match inner.due {
            Some(d) if d <= now => {
                inner.due = None;
                Some(std::mem::take(&mut inner.due_retry))
            }
            _ => None,
        }
    }

    #[cfg(test)]
    fn take_due(&self, now: Instant) -> bool {
        self.take_due_run(now).is_some()
    }

    fn next_due(&self) -> Option<Instant> {
        self.lock().due
    }

    /// The engine task: a run at start, then whenever one is due ([`SyncEngine::request`]) or
    /// every [`INTERVAL`]. Never returns; spawn it once on the async runtime (the app uses `tauri::async_runtime`).
    pub async fn run_loop(self, host: Arc<dyn SyncHost>) {
        self.lock().host = Some(Arc::clone(&host));
        self.request(SyncReason::Startup);
        let mut next_interval = Instant::now() + INTERVAL;
        let mut next_check = Instant::now() + self.remote_check();
        loop {
            let now = Instant::now();
            if now >= next_interval {
                self.request(SyncReason::Interval);
                next_interval = now + INTERVAL;
            }
            if now >= next_check {
                next_check = now + self.remote_check();
                self.check_remote().await;
                continue;
            }
            // While paused the requests stay (`resume` wakes the loop for them).
            let paused = self.lock().paused;
            if !paused && let Some(is_retry) = self.take_due_run(now) {
                let checked = Arc::clone(&host);
                // A failed join (the hook panicked) lets the run go ahead.
                let go = tokio::task::spawn_blocking(move || checked.before_run())
                    .await
                    .unwrap_or(true);
                if go {
                    self.run(host.as_ref(), PlanMode::Normal, is_retry, None)
                        .await;
                }
                continue;
            }
            let until = if paused {
                next_interval
            } else {
                self.next_due()
                    .map_or(next_interval, |d| d.min(next_interval))
                    .min(next_check)
            };
            let _ = tokio::time::timeout_at(until, self.shared.wake.notified()).await;
        }
    }

    /// One normal sync (spec section 3.4), now. Waits for a run in progress to end first. The
    /// app runs syncs through [`SyncEngine::run_loop`]; tests call this.
    #[cfg(any(test, feature = "test-support"))]
    pub async fn run_once(&self, host: &dyn SyncHost) -> SyncReport {
        self.run(host, PlanMode::Normal, false, None).await
    }

    /// The one-shot recovery after a [`Side`] looked wiped (the UI asks the user first):
    /// `MirrorRemote` makes this folder equal to the target, `MirrorLocal` the other way. A
    /// file whose content would be replaced is kept first (the local one in `archive/` as
    /// `<name> (同期前 …).xlsx`, the remote one in the target's `archive/`). The records are
    /// rebuilt from what the mirror copied (names it skipped or failed keep theirs), so the
    /// next normal run starts clean.
    pub async fn run_mirror(&self, host: &dyn SyncHost, mode: PlanMode) -> SyncReport {
        self.run(host, mode, false, None).await
    }

    /// Whether a target is set, the status and the target's generation, read together. The
    /// generation changes with every target change and records reset.
    pub fn snapshot(&self) -> (bool, SyncStatusView, u64) {
        let inner = self.lock();
        (
            inner.target.is_some(),
            inner.status.clone(),
            inner.generation,
        )
    }

    /// [`SyncEngine::run_mirror`] for a user who confirmed it on the screen of `snapshot`
    /// (`generation`): when the target or the records changed since, or the sync is no longer
    /// stopped on a wiped side, nothing runs (`NotRun`, no status change). Decided under the
    /// run lock, right before the run starts.
    pub async fn run_mirror_confirmed(
        &self,
        host: &dyn SyncHost,
        mode: PlanMode,
        generation: u64,
    ) -> SyncReport {
        self.run(host, mode, false, Some(generation)).await
    }

    /// Updates the status and sends it to `host`, or to the loop's host when there is none.
    /// With `generation`, only while the target is still that one (a run of an old target must
    /// not overwrite the new target's status).
    fn publish(
        &self,
        host: Option<&dyn SyncHost>,
        generation: Option<u64>,
        f: impl FnOnce(&mut SyncStatusView),
    ) {
        let (view, stored) = {
            let mut inner = self.lock();
            if generation.is_some_and(|g| g != inner.generation) {
                return;
            }
            f(&mut inner.status);
            (inner.status.clone(), inner.host.clone())
        };
        match (host, stored) {
            (Some(h), _) => h.status_changed(&view),
            (None, Some(h)) => h.status_changed(&view),
            (None, None) => {}
        }
    }

    /// Writes `sync.json` unless the target changed since the run started (`false` then).
    fn save_state(&self, generation: u64, state: &SyncState) -> bool {
        let inner = self.lock();
        if inner.generation != generation {
            return false;
        }
        if let Err(e) = state.save(&self.shared.app_data_dir) {
            // The records stay in memory for this run; the next one may redo some work.
            eprintln!("could not write {}: {e}", SyncState::FILE);
        }
        true
    }

    /// Reports a failure of the target that ends the run.
    fn backend_failed(
        &self,
        host: &dyn SyncHost,
        generation: u64,
        kind: BackendKind,
        e: &BackendError,
    ) -> RunOutcome {
        let g = Some(generation);
        match e {
            BackendError::Offline(_) => {
                self.publish(Some(host), g, |s| {
                    s.state = SyncPhase::Offline;
                    s.message = Some(e.to_string());
                });
                RunOutcome::Offline
            }
            BackendError::Auth => {
                self.refuse_credentials(Some(host), generation, kind);
                RunOutcome::Failed
            }
            _ => {
                self.publish(Some(host), g, |s| {
                    s.state = SyncPhase::Error;
                    s.message = Some(e.to_string());
                });
                RunOutcome::Failed
            }
        }
    }

    /// The target refused the credentials: no run (and no look) until a new target.
    fn refuse_credentials(&self, host: Option<&dyn SyncHost>, generation: u64, kind: BackendKind) {
        {
            let mut inner = self.lock();
            if inner.generation == generation {
                inner.auth_rejected = true;
            }
        }
        self.publish(host, Some(generation), |s| {
            s.state = SyncPhase::Error;
            s.auth_rejected = true;
            s.message = Some(auth_failed_message(kind).into());
        });
    }

    /// Remembers `files` as the target's state, unless the target changed since `generation`.
    fn see_remote(&self, generation: u64, files: &[RemoteFile]) {
        let mut inner = self.lock();
        if inner.generation == generation {
            inner.remote_seen = Some(remote_fingerprint(files));
        }
    }

    /// One look at the target (resident sync spec 4.1, 4.2): lists it and asks for a run when
    /// its fingerprint differs from the last one seen. Only `list()` is called; the data folder
    /// is not read. Skipped without a target, while the credentials are refused, while paused,
    /// and while a run is going or wanted (that run lists the target itself). A target switched
    /// while the listing was in flight drops the result. Refused credentials are handled as in a
    /// run (no more looks until a new target); any other failure changes nothing.
    pub async fn check_remote(&self) -> CheckOutcome {
        let Ok(_free) = self.shared.running.try_lock() else {
            return CheckOutcome::Skipped;
        };
        let (backend, generation, kind) = {
            let inner = self.lock();
            match &inner.target {
                Some(t) if !inner.auth_rejected && !inner.paused && inner.due.is_none() => {
                    (Arc::clone(&t.backend), inner.generation, t.kind)
                }
                _ => return CheckOutcome::Skipped,
            }
        };
        // A run may start while this one lists; it lists for itself, and its own fingerprint wins.
        drop(_free);
        // Comments that cannot be listed leave them out, as the run does (its fingerprint then
        // has the workbooks alone too).
        let listed = match backend.list().await {
            Ok(files) => {
                let files = match backend.list_comments().await {
                    Ok(c) => with_comments(files, c.as_deref().unwrap_or_default()),
                    Err(_) => files,
                };
                let mut files = files;
                for folder in LogFolder::ALL {
                    files = match backend.list_log(folder).await {
                        Ok(l) => with_log(folder, files, l.as_deref().unwrap_or_default()),
                        Err(_) => files,
                    };
                }
                let files = match backend.list_docs().await {
                    Ok(d) => with_docs(files, d.as_deref().unwrap_or_default()),
                    Err(_) => files,
                };
                Ok(match backend.list_attachments().await {
                    Ok(a) => with_attachments(files, &a),
                    Err(_) => files,
                })
            }
            Err(e) => Err(e),
        };
        let changed = {
            let mut inner = self.lock();
            if inner.generation != generation {
                return CheckOutcome::Skipped;
            }
            match &listed {
                Ok(files) => {
                    let now = remote_fingerprint(files);
                    // Also a run when nothing was seen yet or the last run was offline: the
                    // target answers again, and the start-up run or an edit made offline is
                    // still waiting (desktops get no network change event).
                    let changed = inner.remote_seen.as_ref().is_none_or(|seen| *seen != now)
                        || inner.status.state == SyncPhase::Offline;
                    inner.remote_seen = Some(now);
                    Some(changed)
                }
                Err(_) => None,
            }
        };
        match (changed, listed) {
            (Some(true), _) => {
                self.request(SyncReason::RemoteChanged);
                CheckOutcome::Changed
            }
            (Some(false), _) => CheckOutcome::Unchanged,
            (None, Err(BackendError::Auth)) => {
                self.refuse_credentials(None, generation, kind);
                CheckOutcome::Failed
            }
            (None, _) => CheckOutcome::Failed,
        }
    }

    /// `is_retry`: this run was asked for by a precondition failure alone. It does not ask for
    /// another retry, so a remote that keeps failing the precondition is retried once and then
    /// left to the normal schedule.
    async fn run(
        &self,
        host: &dyn SyncHost,
        mode: PlanMode,
        is_retry: bool,
        confirmed: Option<u64>,
    ) -> SyncReport {
        let report = self.run_inner(host, mode, is_retry, confirmed).await;
        match report.outcome {
            // Spec 3.3: offline soon after a network change is retried twice.
            RunOutcome::Offline if mode == PlanMode::Normal => {
                let delay = {
                    let mut inner = self.lock();
                    let d = network_retry_delay(
                        inner.network_since,
                        Instant::now(),
                        inner.network_attempts,
                    );
                    if d.is_some() {
                        inner.network_attempts += 1;
                    }
                    d
                };
                if let Some(d) = delay {
                    self.request_after(SyncReason::Network, d);
                }
            }
            RunOutcome::Done => {
                let mut inner = self.lock();
                inner.network_since = None;
                inner.network_attempts = 0;
            }
            _ => {}
        }
        report
    }

    async fn run_inner(
        &self,
        host: &dyn SyncHost,
        mode: PlanMode,
        is_retry: bool,
        confirmed: Option<u64>,
    ) -> SyncReport {
        let _one_at_a_time = self.shared.running.lock().await;
        let mut report = SyncReport::default();
        let snapshot = {
            let mut inner = self.lock();
            // Checked under the run lock, so `wait_idle` returning means no run starts after it.
            if inner.paused {
                // The loop took its request before the pause; give it back for `resume`. A
                // mirror is not a request.
                if mode == PlanMode::Normal {
                    inner.due_retry = is_retry && (inner.due.is_none() || inner.due_retry);
                    let now = Instant::now();
                    inner.due = Some(inner.due.map_or(now, |d| d.min(now)));
                }
                return report;
            }
            // A mirror the user confirmed against an older situation must not run.
            if confirmed.is_some_and(|g| g != inner.generation || inner.status.suspect.is_none()) {
                return report;
            }
            (inner.target.clone(), inner.generation, inner.auth_rejected)
        };
        let (target, generation) = match snapshot {
            (None, g, _) => {
                self.publish(Some(host), Some(g), |s| {
                    *s = SyncStatusView {
                        paused: s.paused,
                        ..SyncStatusView::off()
                    };
                });
                return report;
            }
            // The status still says why.
            (Some(_), _, true) => return report,
            (Some(t), g, false) => (t, g),
        };
        let g = Some(generation);

        // (1) What not to touch, under a short store lock.
        let opened = {
            let guard = host.lock_store();
            guard.as_ref().map(|store| {
                (
                    store.paths().data_dir.clone(),
                    busy_files(store, &host.saving_keys()),
                )
            })
        };
        let Some((data_dir, mut skip)) = opened else {
            self.publish(Some(host), g, |s| {
                *s = SyncStatusView {
                    message: Some("データフォルダが開かれていません".into()),
                    paused: s.paused,
                    ..SyncStatusView::off()
                };
            });
            return report;
        };
        self.publish(Some(host), g, |s| {
            s.state = SyncPhase::Syncing;
            s.message = None;
            s.suspect = None;
            s.auth_rejected = false;
        });

        // (2) The local listing, without the lock.
        let local = match list_local(&data_dir, &mut skip) {
            Ok(files) => files,
            Err(e) => {
                report.outcome = RunOutcome::Failed;
                self.publish(Some(host), g, |s| {
                    s.state = SyncPhase::Error;
                    s.message = Some(format!("データフォルダを読めません: {e}"));
                });
                return report;
            }
        };

        // (3) The remote listing.
        let remote = match target.backend.list().await {
            Ok(files) => files,
            Err(e) => {
                report.outcome = self.backend_failed(host, generation, target.kind, &e);
                return report;
            }
        };
        // The comment files are listed with the rest, so the fingerprint covers them; a failure only
        // leaves the comments out of this run.
        let remote_comments = match target.backend.list_comments().await {
            Ok(c) => Some(c),
            Err(e) => {
                report
                    .failed
                    .push((comments_dir_label(), failure_text(&comments_dir_label(), e)));
                None
            }
        };
        let mut remote_logs: Vec<(LogFolder, Option<Option<Vec<RemoteFile>>>)> = Vec::new();
        for folder in LogFolder::ALL {
            let listed = match target.backend.list_log(folder).await {
                Ok(l) => Some(l),
                Err(e) => {
                    let label = log_dir_label(folder);
                    report.failed.push((label.clone(), failure_text(&label, e)));
                    None
                }
            };
            remote_logs.push((folder, listed));
        }
        let remote_docs = match target.backend.list_docs().await {
            Ok(d) => Some(d),
            Err(e) => {
                report
                    .failed
                    .push((docs_dir_label(), failure_text(&docs_dir_label(), e)));
                None
            }
        };
        let remote_attachments = match target.backend.list_attachments().await {
            Ok(a) => Some(a),
            Err(e) => {
                report.failed.push((
                    attachments_dir_label(),
                    failure_text(&attachments_dir_label(), e),
                ));
                None
            }
        };
        let seen = match &remote_comments {
            Some(c) => with_comments(remote.clone(), c.as_deref().unwrap_or_default()),
            None => remote.clone(),
        };
        let mut seen = seen;
        for (folder, listed) in &remote_logs {
            if let Some(l) = listed {
                seen = with_log(*folder, seen, l.as_deref().unwrap_or_default());
            }
        }
        let seen = match &remote_docs {
            Some(d) => with_docs(seen, d.as_deref().unwrap_or_default()),
            None => seen,
        };
        let seen = match &remote_attachments {
            Some(a) => with_attachments(seen, a),
            None => seen,
        };
        self.see_remote(generation, &seen);
        let listed = versions(&seen);

        // (4) The plan.
        let mut state = SyncState::load(
            &self.shared.app_data_dir,
            &data_dir,
            target.kind,
            &target.remote_root,
        );
        let new_root = adopt_root(&mut state, target.backend.root_identity());
        let dropped =
            mode == PlanMode::Normal && drop_gone_records(&mut state, &local, &remote, &skip);
        if (new_root || dropped) && !self.save_state(generation, &state) {
            report.outcome = RunOutcome::Interrupted;
            return report;
        }
        let mut actions = plan(&local, &remote, &state, &skip, mode);
        if let Some(side) = actions.iter().find_map(|a| match a {
            Action::Suspect { side } => Some(*side),
            _ => None,
        }) {
            report.outcome = RunOutcome::Suspect(side);
            self.publish(Some(host), g, |s| {
                s.state = SyncPhase::Error;
                s.message = Some(suspect_message(side));
                s.pending = 0;
                s.suspect = Some(side);
            });
            return report;
        }
        // The common workbook first: it lists the projects, so a project that came with it is
        // already listed when its file arrives (no adopting with a default color, which would
        // dirty the common workbook and hold back its download).
        actions.sort_by_key(|a| action_file(a) != Some(COMMON_FILE));

        report.skipped = skip.iter().filter(|n| is_sync_target(n)).cloned().collect();
        let records = state.files.clone();
        let comments_dir = data_dir.join(crate::store::comments::DIR);
        let log_root = data_dir.clone();
        let docs_dir = data_dir.join(crate::store::docs::DIR);
        let attachments_dir = data_dir.join(crate::store::attachments::DIR);
        let mut run = Run {
            engine: self,
            host,
            backend: Arc::clone(&target.backend),
            data_dir,
            generation,
            mode,
            is_retry,
            local: local.into_iter().map(|f| (f.name.clone(), f)).collect(),
            remote,
            records,
            state,
            report,
            taken: BTreeSet::new(),
            done: BTreeSet::new(),
        };

        // (5), (6) Each action, saving the records after each file.
        let stop = run.execute(actions).await;
        let Run {
            mut state,
            mut report,
            done,
            ..
        } = run;
        match stop {
            Ok(()) => {}
            Err(Stop::Backend(e)) => {
                report.outcome = self.backend_failed(host, generation, target.kind, &e);
                return report;
            }
            Err(Stop::Changed) => {
                // The new target / folder publishes its own status.
                report.outcome = RunOutcome::Interrupted;
                return report;
            }
        }

        // (6a) The attachment blobs (spec attachments §7): before the comment files, so a record
        // that arrives finds its file already here.
        if let Some(ra) = remote_attachments {
            if let Err(e) = self
                .sync_attachments(host, &target.backend, &attachments_dir, &mut report, ra)
                .await
            {
                report.outcome = self.backend_failed(host, generation, target.kind, &e);
                return report;
            }
        }

        // (6b) The comment files (spec ① §3.4), after the workbooks.
        if let Some(rc) = remote_comments {
            match self
                .sync_comments(
                    host,
                    &target.backend,
                    &comments_dir,
                    &mut state,
                    &mut report,
                    rc,
                    is_retry,
                )
                .await
            {
                Ok(()) => {}
                Err(e) => {
                    report.outcome = self.backend_failed(host, generation, target.kind, &e);
                    return report;
                }
            }
        }

        // (6b2) The completion log and the summaries, right after the comments.
        for (folder, listed) in remote_logs {
            let Some(rl) = listed else { continue };
            let dir = log_root.join(folder.dir());
            match self
                .sync_log(
                    folder,
                    host,
                    &target.backend,
                    &dir,
                    &mut state,
                    &mut report,
                    rl,
                    is_retry,
                )
                .await
            {
                Ok(()) => {}
                Err(e) => {
                    report.outcome = self.backend_failed(host, generation, target.kind, &e);
                    return report;
                }
            }
        }

        // (6c) The project documents, after the comments.
        if let Some(rd) = remote_docs {
            match self
                .sync_docs(
                    host,
                    &target.backend,
                    &docs_dir,
                    &mut state,
                    &mut report,
                    rd,
                    is_retry,
                )
                .await
            {
                Ok(()) => {}
                Err(e) => {
                    report.outcome = self.backend_failed(host, generation, target.kind, &e);
                    return report;
                }
            }
        }

        // (7) Done.
        if mode != PlanMode::Normal {
            // Records are rebuilt from what the mirror copied; names it left for later keep
            // theirs, the rest (stale, archived, junk) go.
            let keep: BTreeSet<String> = done
                .iter()
                .chain(report.left_over())
                .map(|n| fold(n))
                .collect();
            state.files.retain(|name, _| {
                is_comment_key(name)
                    || is_log_key(name)
                    || is_doc_key(name)
                    || keep.contains(&fold(name))
            });
        }
        let now = self.now();
        state.last_sync = Some(now);
        if !self.save_state(generation, &state) {
            report.outcome = RunOutcome::Interrupted;
            return report;
        }
        self.base().retain(&state.files.keys().cloned().collect());
        // What this run sent changed the target: look again, so the next look of
        // `check_remote` does not take our own uploads for someone else's change. A failure
        // only leaves the older fingerprint (the next look then asks for one more run), and so
        // does a file this run did not touch that changed meanwhile (another device's upload,
        // which this run never planned).
        if (!report.uploaded.is_empty()
            || !report.merged.is_empty()
            || !report.archived_remote.is_empty()
            || !report.conflicts.is_empty()
            || !report.comments.is_empty()
            || !report.activity.is_empty()
            || !report.metrics.is_empty()
            || !report.journal.is_empty()
            || !report.docs.is_empty()
            || !report.attachments.is_empty())
            && let Ok(files) = target.backend.list().await
            && let Ok(comment_files) = target.backend.list_comments().await
            && let Ok(activity_files) = target.backend.list_log(LogFolder::Activity).await
            && let Ok(metrics_files) = target.backend.list_log(LogFolder::Metrics).await
            && let Ok(journal_files) = target.backend.list_log(LogFolder::Journal).await
            && let Ok(doc_files) = target.backend.list_docs().await
            && let Ok(blobs) = target.backend.list_attachments().await
        {
            let files = with_comments(files, comment_files.as_deref().unwrap_or_default());
            let files = with_log(
                LogFolder::Activity,
                files,
                activity_files.as_deref().unwrap_or_default(),
            );
            let files = with_log(
                LogFolder::Metrics,
                files,
                metrics_files.as_deref().unwrap_or_default(),
            );
            let files = with_log(
                LogFolder::Journal,
                files,
                journal_files.as_deref().unwrap_or_default(),
            );
            let files = with_docs(files, doc_files.as_deref().unwrap_or_default());
            let files = with_attachments(files, &blobs);
            let blob_keys: Vec<String> = report
                .attachments
                .iter()
                .map(|n| format!("{ATTACHMENT_KEY_PREFIX}{n}"))
                .collect();
            let comment_keys: Vec<String> = report
                .comments
                .iter()
                .map(|n| format!("{COMMENT_KEY_PREFIX}{n}"))
                .collect();
            let activity_keys: Vec<String> = report
                .activity
                .iter()
                .map(|n| format!("{ACTIVITY_KEY_PREFIX}{n}"))
                .chain(
                    report
                        .metrics
                        .iter()
                        .map(|n| format!("{}{n}", LogFolder::Metrics.key_prefix())),
                )
                .chain(
                    report
                        .journal
                        .iter()
                        .map(|n| format!("{}{n}", LogFolder::Journal.key_prefix())),
                )
                .collect();
            let doc_keys: Vec<String> = report
                .docs
                .iter()
                .map(|n| format!("{DOC_KEY_PREFIX}{n}"))
                .collect();
            let touched: BTreeSet<&str> = report
                .uploaded
                .iter()
                .chain(&report.merged)
                .chain(&report.archived_remote)
                .chain(&comment_keys)
                .chain(&activity_keys)
                .chain(&doc_keys)
                .chain(&blob_keys)
                .map(String::as_str)
                .chain(report.conflicts.iter().map(|(name, _)| name.as_str()))
                .collect();
            let now = versions(&files);
            let others_changed = listed
                .keys()
                .chain(now.keys())
                .filter(|name| !touched.contains(name.as_str()))
                .any(|name| listed.get(name) != now.get(name));
            if !others_changed {
                self.see_remote(generation, &files);
            }
        }
        report.outcome = RunOutcome::Done;
        let problems = report.problems();
        let failed = problems.is_some();
        let message = match (problems, report.notice()) {
            (Some(p), Some(n)) => Some(format!("{p} / {n}")),
            (p, n) => p.or(n),
        };
        let pending = report.pending();
        self.publish(Some(host), g, |s| {
            s.state = if failed {
                SyncPhase::Error
            } else {
                SyncPhase::Synced
            };
            s.last_synced = Some(stamp(now));
            s.message = message;
            s.pending = pending;
            s.suspect = None;
        });
        if report.rerun {
            self.request(SyncReason::Retry);
        }
        report
    }
}

/// The file an action is about (`None` for a clash or a suspect side).
fn action_file(a: &Action) -> Option<&str> {
    match a {
        Action::Upload(n)
        | Action::Download(n)
        | Action::ArchiveRemote(n)
        | Action::ArchiveLocal(n)
        | Action::Record(n)
        | Action::Conflict { name: n, .. } => Some(n),
        Action::NameClash { .. } | Action::Suspect { .. } => None,
    }
}

fn file_name_of(key: &str) -> String {
    if key == COMMON_KEY {
        COMMON_FILE.to_string()
    } else {
        format!("{key}.xlsx")
    }
}

/// File names with unsaved, held or in-flight edits: the sync leaves them alone this round.
fn busy_files(store: &ProjectStore, saving: &BTreeSet<String>) -> BTreeSet<String> {
    let mut keys: BTreeSet<String> = store.dirty_projects().into_iter().collect();
    keys.extend(store.held_projects());
    keys.extend(saving.iter().cloned());
    if store.common_dirty() {
        keys.insert(COMMON_KEY.to_string());
    }
    keys.iter().map(|k| file_name_of(k)).collect()
}

fn is_busy(store: &ProjectStore, saving: &BTreeSet<String>, key: &str) -> bool {
    let dirty = if key == COMMON_KEY {
        store.common_dirty()
    } else {
        store.dirty_projects().iter().any(|p| p == key)
    };
    dirty || store.is_held(key) || saving.contains(key)
}

/// How a log folder is named in messages.
fn log_dir_label(folder: LogFolder) -> String {
    format!("{}/", folder.dir())
}

/// How the comments folder is named in messages.
fn comments_dir_label() -> String {
    format!("{}/", crate::store::comments::DIR)
}

/// How the documents folder is named in messages.
fn docs_dir_label() -> String {
    format!("{}/", crate::store::docs::DIR)
}

/// How the attachments folder is named in messages.
fn attachments_dir_label() -> String {
    format!("{}/", crate::store::attachments::DIR)
}

/// The blob names in `dir` (`_attachments/`); a missing folder has none. Temporary files and anything
/// else that is not a blob name are left out.
fn list_attachment_names(dir: &Path) -> std::io::Result<BTreeSet<String>> {
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeSet::new()),
        Err(e) => return Err(e),
    };
    let mut names = BTreeSet::new();
    for entry in entries {
        let entry = entry?;
        if let Ok(name) = entry.file_name().into_string()
            && crate::store::attachments::parse_file_name(&name).is_some()
            && entry.metadata().is_ok_and(|m| m.is_file())
        {
            names.insert(name);
        }
    }
    Ok(names)
}

/// The log files in `dir` (`_activity/`, `_metrics/`, `_journal/`), leaf names; a missing folder has none. Unreadable
/// files are left out (they come back next time).
fn list_log_files(dir: &Path) -> std::io::Result<Vec<LocalFile>> {
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut files = Vec::new();
    for entry in entries {
        let entry = entry?;
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if !is_activity_leaf(&name) {
            continue;
        }
        let path = entry.path();
        let Ok(meta) = std::fs::metadata(&path) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        if let Ok((bytes, mtime)) = std::fs::read(&path).and_then(|b| Ok((b, meta.modified()?))) {
            files.push(LocalFile {
                name,
                hash: sha256_hex(&bytes),
                modified: DateTime::<Local>::from(mtime).naive_local(),
            });
        }
    }
    Ok(files)
}

/// The comment files in `dir` (`_comments/`), leaf names; a missing folder has none. Unreadable
/// files are left out (they come back next time).
fn list_comment_files(dir: &Path) -> std::io::Result<Vec<LocalFile>> {
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut files = Vec::new();
    for entry in entries {
        let entry = entry?;
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if crate::store::comments::parse_file_name(&name).is_none() {
            continue;
        }
        let path = entry.path();
        let Ok(meta) = std::fs::metadata(&path) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        if let Ok((bytes, mtime)) = std::fs::read(&path).and_then(|b| Ok((b, meta.modified()?))) {
            files.push(LocalFile {
                name,
                hash: sha256_hex(&bytes),
                modified: DateTime::<Local>::from(mtime).naive_local(),
            });
        }
    }
    Ok(files)
}

/// The document files in `dir` (`_docs/`), leaf names; a missing folder has none. Unreadable
/// files are left out (they come back next time).
fn list_doc_files(dir: &Path) -> std::io::Result<Vec<LocalFile>> {
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut files = Vec::new();
    for entry in entries {
        let entry = entry?;
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if crate::store::docs::parse_file_name(&name).is_none() {
            continue;
        }
        let path = entry.path();
        let Ok(meta) = std::fs::metadata(&path) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        if let Ok((bytes, mtime)) = std::fs::read(&path).and_then(|b| Ok((b, meta.modified()?))) {
            files.push(LocalFile {
                name,
                hash: sha256_hex(&bytes),
                modified: DateTime::<Local>::from(mtime).naive_local(),
            });
        }
    }
    Ok(files)
}

/// The leaf name of a conflict copy of `loser` that an earlier run already wrote in `dir` (its
/// follow-up failed, so the conflict came back): same body, `updated` and files, a title of
/// `<loser title> (競合 …`. `None` when there is none.
fn existing_conflict_copy(
    dir: &Path,
    project: &str,
    loser: &crate::store::docs::Doc,
) -> Option<String> {
    let prefix = format!("{} (競合 ", loser.title);
    let entries = std::fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        let Some((pj, id)) = crate::store::docs::parse_file_name(&name) else {
            continue;
        };
        if pj != project || id == loser.id {
            continue;
        }
        let Ok(bytes) = std::fs::read(entry.path()) else {
            continue;
        };
        let doc = crate::store::docs::parse(&pj, &id, &String::from_utf8_lossy(&bytes));
        if doc.title.starts_with(&prefix)
            && doc.body == loser.body
            && doc.updated == loser.updated
            && doc.files == loser.files
        {
            return Some(name);
        }
    }
    None
}

/// `true` when `a` was updated later than `b`: compared as instants when both stamps are RFC 3339
/// (the offsets may differ between PCs), as text otherwise.
fn doc_is_newer(a: &str, b: &str) -> bool {
    match (
        DateTime::parse_from_rfc3339(a),
        DateTime::parse_from_rfc3339(b),
    ) {
        (Ok(x), Ok(y)) => x > y,
        _ => a > b,
    }
}

impl SyncEngine {
    /// The attachments pass (spec attachments §7): what only one side has goes to the other, both ways.
    /// Nothing is compared or merged (a name is its content) and a deletion is never passed on. A
    /// download is checked against its name's SHA-256 before it is written, and a local file is
    /// before it is sent; one that does not match is reported and left. Files are held in memory
    /// whole (1 file is 50 MB at most). A file that fails is reported and tried again next run; refused
    /// credentials or no network stop the run.
    async fn sync_attachments(
        &self,
        host: &dyn SyncHost,
        backend: &Arc<dyn StorageBackend>,
        dir: &Path,
        report: &mut SyncReport,
        remote: Vec<RemoteFile>,
    ) -> Result<(), BackendError> {
        let local = match list_attachment_names(dir) {
            Ok(l) => l,
            Err(e) => {
                report.failed.push((
                    attachments_dir_label(),
                    failure_text(&attachments_dir_label(), e),
                ));
                return Ok(());
            }
        };
        // Only blob names: the name becomes a local path below, so nothing a backend lists (a
        // stray or hostile name on the target) may reach `dir.join` unchecked.
        let remotes: BTreeMap<&str, &RemoteFile> = remote
            .iter()
            .filter(|f| crate::store::attachments::parse_file_name(&f.name).is_some())
            .map(|f| (f.name.as_str(), f))
            .collect();
        let mut received = Vec::new();
        let names: BTreeSet<&str> = local
            .iter()
            .map(String::as_str)
            .chain(remotes.keys().copied())
            .collect();
        for name in names {
            let has_local = local.contains(name);
            let r = remotes.get(name).copied();
            let hash = name.split('.').next().unwrap_or_default();
            let result: Result<bool, BackendError> = async {
                match (has_local, r) {
                    (true, Some(_)) | (false, None) => Ok(false),
                    (true, None) => {
                        let bytes = std::fs::read(dir.join(name))
                            .map_err(|e| BackendError::Other(e.to_string()))?;
                        if sha256_hex(&bytes) != hash {
                            return Err(BackendError::Other(
                                "この PC の添付が名前と合いません (壊れている可能性があります)"
                                    .into(),
                            ));
                        }
                        match backend.upload_attachment(name, bytes).await {
                            // Another PC put it there meanwhile: the same content.
                            Ok(_) | Err(BackendError::Precondition) => Ok(true),
                            Err(e) => Err(e),
                        }
                    }
                    (false, Some(r)) => {
                        let bytes = backend.download(r).await?;
                        if sha256_hex(&bytes) != hash {
                            return Err(BackendError::Other(
                                "同期先の添付が名前と合いません (壊れている可能性があります)"
                                    .into(),
                            ));
                        }
                        std::fs::create_dir_all(dir)
                            .map_err(|e| BackendError::Other(e.to_string()))?;
                        crate::store::paths::write_atomic(&dir.join(name), &bytes)
                            .map_err(|e| BackendError::Other(e.to_string()))?;
                        received.push(name.to_string());
                        Ok(true)
                    }
                }
            }
            .await;
            match result {
                Ok(false) => {}
                Ok(true) => report.attachments.push(name.to_string()),
                Err(e @ (BackendError::Auth | BackendError::Offline(_))) => return Err(e),
                Err(e) => report
                    .failed
                    .push((name.to_string(), failure_text(name, e))),
            }
        }
        if !received.is_empty() {
            host.attachments_changed(&received);
        }
        Ok(())
    }

    /// The comments pass (spec ① §3.4): each comment file is decided like a workbook (`decide`),
    /// but both sides' changes are merged by line id (no conflict copy, no base), and nothing goes
    /// through the store. Records live in `state` under `_comments/<leaf>`. A file that fails is
    /// reported and left for the next run; refused credentials or no network stop the run.
    ///
    /// `remote` is `None` when the target has no `_comments` folder. A side without that folder
    /// (archiving leaves it, so it was wiped or never made) is not read as every comment deleted:
    /// the records are dropped and the other side fills it again.
    #[allow(clippy::too_many_arguments)]
    async fn sync_comments(
        &self,
        host: &dyn SyncHost,
        backend: &Arc<dyn StorageBackend>,
        dir: &Path,
        state: &mut SyncState,
        report: &mut SyncReport,
        remote: Option<Vec<RemoteFile>>,
        is_retry: bool,
    ) -> Result<(), BackendError> {
        if remote.is_none() || !dir.is_dir() {
            state.files.retain(|k, _| !is_comment_key(k));
        }
        let remote = remote.unwrap_or_default();
        let local = match list_comment_files(dir) {
            Ok(l) => l,
            Err(e) => {
                report
                    .failed
                    .push((comments_dir_label(), failure_text(&comments_dir_label(), e)));
                return Ok(());
            }
        };
        let key = |leaf: &str| format!("{COMMENT_KEY_PREFIX}{leaf}");
        let locals: BTreeMap<String, &LocalFile> =
            local.iter().map(|f| (f.name.clone(), f)).collect();
        let remotes: BTreeMap<String, &RemoteFile> =
            remote.iter().map(|f| (f.name.clone(), f)).collect();
        let mut names: BTreeSet<String> = locals.keys().chain(remotes.keys()).cloned().collect();
        names.extend(
            state
                .files
                .keys()
                .filter_map(|k| k.strip_prefix(COMMENT_KEY_PREFIX).map(str::to_string)),
        );
        // Projects whose workbook waits for the next run: their comments wait too, or they would
        // attach to whatever task holds that No. before the merge renumbers it.
        let waiting: BTreeSet<String> = report
            .left_over()
            .filter_map(|n| n.strip_suffix(".xlsx").map(str::to_string))
            .collect();
        let mut changed = Vec::new();
        for name in names {
            if crate::store::comments::parse_file_name(&name)
                .is_some_and(|(project, _)| waiting.contains(&project))
            {
                report.deferred.push(name);
                continue;
            }
            let l = locals.get(&name).copied();
            let r = remotes.get(&name).copied();
            let record = state.files.get(&key(&name)).cloned();
            let Some(action) = decide(&name, l, r, record.as_ref(), false) else {
                // Gone from both sides: the record means nothing any more.
                if l.is_none() && r.is_none() {
                    state.files.remove(&key(&name));
                }
                continue;
            };
            let path = dir.join(&name);
            // Ok(Some(local_changed)) for a change, Ok(None) for nothing to report.
            let result: Result<Option<bool>, BackendError> = async {
                match action {
                    Action::Upload(_) => {
                        let bytes =
                            std::fs::read(&path).map_err(|e| BackendError::Other(e.to_string()))?;
                        let hash = sha256_hex(&bytes);
                        let f = backend.upload_comment(&name, r, bytes).await?;
                        put_record(state, key(&name), &f, hash);
                        Ok(Some(false))
                    }
                    Action::Download(_) => {
                        let r = r.expect("a download has a remote file");
                        let bytes = backend.download(r).await?;
                        write_merged_lines(host, &path, &bytes)
                            .map_err(|e| BackendError::Other(e.to_string()))?;
                        put_record(state, key(&name), r, sha256_hex(&bytes));
                        Ok(Some(true))
                    }
                    Action::Conflict { .. } => {
                        let r = r.expect("a conflict has a remote file");
                        let theirs = backend.download(r).await?;
                        let ours =
                            std::fs::read(&path).map_err(|e| BackendError::Other(e.to_string()))?;
                        let merged = crate::store::comments::merge(
                            &String::from_utf8_lossy(&ours),
                            &String::from_utf8_lossy(&theirs),
                        )
                        .into_bytes();
                        let hash = sha256_hex(&merged);
                        let f = backend
                            .upload_comment(&name, Some(r), merged.clone())
                            .await?;
                        write_merged_lines(host, &path, &merged)
                            .map_err(|e| BackendError::Other(e.to_string()))?;
                        put_record(state, key(&name), &f, hash);
                        Ok(Some(true))
                    }
                    Action::ArchiveRemote(_) => {
                        backend
                            .archive_comment(r.expect("an archive has a remote file"))
                            .await?;
                        state.files.remove(&key(&name));
                        Ok(Some(false))
                    }
                    Action::ArchiveLocal(_) => {
                        if let Some((project, no)) = crate::store::comments::parse_file_name(&name)
                        {
                            let paths =
                                crate::store::paths::Paths::new(dir.parent().unwrap_or(dir));
                            crate::store::comments::archive(&paths, &project, Some(no), self.now())
                                .map_err(|e| BackendError::Other(e.to_string()))?;
                        }
                        state.files.remove(&key(&name));
                        Ok(Some(true))
                    }
                    Action::Record(_) => {
                        // Both sides hold the same content: only the record is written (not a change).
                        if let (Some(l), Some(r)) = (l, r) {
                            put_record(state, key(&name), r, l.hash.clone());
                        }
                        Ok(None)
                    }
                    _ => Ok(None),
                }
            }
            .await;
            match result {
                Ok(None) => {}
                Ok(Some(local_changed)) => {
                    report.comments.push(name.clone());
                    if local_changed {
                        changed.push(name);
                    }
                }
                // Like a workbook: retried once at once, then left to the schedule.
                Err(BackendError::Precondition) if !is_retry => {
                    report.deferred.push(name);
                    report.rerun = true;
                }
                Err(BackendError::Precondition) => {
                    let m = format!(
                        "「{name}」は同期先でも更新され続けているため同期できませんでした (次の同期でもう一度試します)"
                    );
                    report.failed.push((name, m));
                }
                Err(e @ (BackendError::Auth | BackendError::Offline(_))) => return Err(e),
                Err(e) => report.failed.push((name.clone(), failure_text(&name, e))),
            }
        }
        if !changed.is_empty() {
            host.comments_changed(&changed);
        }
        Ok(())
    }
}

impl SyncEngine {
    /// The pass of one log folder (the completion log, the summaries, the daily report): like
    /// [`Self::sync_comments`], without the project gate. A file changed on one side only is
    /// copied as it is; a file changed on both sides is merged as text by line id (a line this
    /// version cannot read is kept as written) and written to both sides. They are never
    /// archived: a file gone from one side is copied again from the other. Records live in `state`
    /// under `<folder>/<leaf>`. A file that fails is reported and left for the next run; refused
    /// credentials or no network stop the run.
    ///
    /// `remote` is `None` when the target has no such folder; then the records are dropped and
    /// the local files go up again.
    #[allow(clippy::too_many_arguments)]
    async fn sync_log(
        &self,
        folder: LogFolder,
        host: &dyn SyncHost,
        backend: &Arc<dyn StorageBackend>,
        dir: &Path,
        state: &mut SyncState,
        report: &mut SyncReport,
        remote: Option<Vec<RemoteFile>>,
        is_retry: bool,
    ) -> Result<(), BackendError> {
        if remote.is_none() || !dir.is_dir() {
            state.files.retain(|k, _| {
                !k.strip_prefix(folder.key_prefix())
                    .is_some_and(is_activity_leaf)
            });
        }
        let remote = remote.unwrap_or_default();
        let local = match list_log_files(dir) {
            Ok(l) => l,
            Err(e) => {
                let label = log_dir_label(folder);
                report.failed.push((label.clone(), failure_text(&label, e)));
                return Ok(());
            }
        };
        let prefix = folder.key_prefix();
        let key = |leaf: &str| format!("{prefix}{leaf}");
        let locals: BTreeMap<String, &LocalFile> =
            local.iter().map(|f| (f.name.clone(), f)).collect();
        let remotes: BTreeMap<String, &RemoteFile> =
            remote.iter().map(|f| (f.name.clone(), f)).collect();
        let mut names: BTreeSet<String> = locals.keys().chain(remotes.keys()).cloned().collect();
        names.extend(
            state
                .files
                .keys()
                .filter_map(|k| k.strip_prefix(prefix).map(str::to_string)),
        );
        let mut changed = Vec::new();
        for name in names {
            let l = locals.get(&name).copied();
            let r = remotes.get(&name).copied();
            let record = state.files.get(&key(&name)).cloned();
            let Some(action) = decide(&name, l, r, record.as_ref(), false) else {
                // Gone from both sides: the record means nothing any more.
                if l.is_none() && r.is_none() {
                    state.files.remove(&key(&name));
                }
                continue;
            };
            let path = dir.join(&name);
            // Ok(Some(local_changed)) for a change, Ok(None) for nothing to report.
            let result: Result<Option<bool>, BackendError> = async {
                match action {
                    // A file gone from the target is put there again (never archived locally).
                    Action::Upload(_) | Action::ArchiveLocal(_) => {
                        let bytes =
                            std::fs::read(&path).map_err(|e| BackendError::Other(e.to_string()))?;
                        let hash = sha256_hex(&bytes);
                        let f = backend.upload_log(folder, &name, r, bytes).await?;
                        put_record(state, key(&name), &f, hash);
                        Ok(Some(false))
                    }
                    // A file gone locally is copied down again (never archived on the target).
                    // Only the other side changed: its copy is taken as it is (a journal line
                    // id changes on every save, so merging would bring the old line back).
                    Action::Download(_) | Action::ArchiveRemote(_) => {
                        let r = r.expect("a download has a remote file");
                        let bytes = backend.download(r).await?;
                        write_log_download(host, &path, &bytes, l.map(|l| l.hash.as_str()))
                            .map_err(|e| BackendError::Other(e.to_string()))?;
                        put_record(state, key(&name), r, sha256_hex(&bytes));
                        Ok(Some(true))
                    }
                    Action::Conflict { .. } => {
                        let r = r.expect("a conflict has a remote file");
                        let theirs = backend.download(r).await?;
                        let ours =
                            std::fs::read(&path).map_err(|e| BackendError::Other(e.to_string()))?;
                        let merged = crate::store::comments::merge(
                            &String::from_utf8_lossy(&ours),
                            &String::from_utf8_lossy(&theirs),
                        )
                        .into_bytes();
                        let hash = sha256_hex(&merged);
                        let f = backend
                            .upload_log(folder, &name, Some(r), merged.clone())
                            .await?;
                        write_merged_lines(host, &path, &merged)
                            .map_err(|e| BackendError::Other(e.to_string()))?;
                        put_record(state, key(&name), &f, hash);
                        Ok(Some(true))
                    }
                    Action::Record(_) => {
                        // Both sides hold the same content: only the record is written (not a change).
                        if let (Some(l), Some(r)) = (l, r) {
                            put_record(state, key(&name), r, l.hash.clone());
                        }
                        Ok(None)
                    }
                    _ => Ok(None),
                }
            }
            .await;
            match result {
                Ok(None) => {}
                Ok(Some(local_changed)) => {
                    match folder {
                        LogFolder::Activity => report.activity.push(name.clone()),
                        LogFolder::Metrics => report.metrics.push(name.clone()),
                        LogFolder::Journal => report.journal.push(name.clone()),
                    }
                    if local_changed {
                        changed.push(name);
                    }
                }
                // Like a workbook: retried once at once, then left to the schedule.
                Err(BackendError::Precondition) if !is_retry => {
                    report.deferred.push(name);
                    report.rerun = true;
                }
                Err(BackendError::Precondition) => {
                    let m = format!(
                        "「{name}」は同期先でも更新され続けているため同期できませんでした (次の同期でもう一度試します)"
                    );
                    report.failed.push((name, m));
                }
                Err(e @ (BackendError::Auth | BackendError::Offline(_))) => return Err(e),
                Err(e) => report.failed.push((name.clone(), failure_text(&name, e))),
            }
        }
        if !changed.is_empty() {
            match folder {
                LogFolder::Activity => host.activity_changed(&changed),
                LogFolder::Metrics => host.metrics_changed(&changed),
                LogFolder::Journal => host.journal_changed(&changed),
            }
        }
        Ok(())
    }

    /// The documents pass: each `_docs/<project>.<id>.md` is decided like a workbook (`decide`),
    /// but a change on both sides keeps both versions: the one updated later keeps the name, the
    /// other becomes a new document (a conflict copy) that the next run uploads. Nothing goes
    /// through the store beyond the lock. Records live in `state` under `_docs/<leaf>`. A file that
    /// fails is reported and left for the next run; refused credentials or no network stop the run.
    ///
    /// `remote` is `None` when the target has no `_docs` folder (an older target, or one wiped). A side
    /// without that folder is not read as every document deleted: the records are dropped and the
    /// other side fills it again.
    /// A remote `_docs` that is there but empty while this side has recorded documents is read
    /// the same way (emptied by hand). The cost: archiving the last document of the whole target
    /// is not passed on; another PC uploads it again.
    #[allow(clippy::too_many_arguments)]
    async fn sync_docs(
        &self,
        host: &dyn SyncHost,
        backend: &Arc<dyn StorageBackend>,
        dir: &Path,
        state: &mut SyncState,
        report: &mut SyncReport,
        remote: Option<Vec<RemoteFile>>,
        is_retry: bool,
    ) -> Result<(), BackendError> {
        let local = match list_doc_files(dir) {
            Ok(l) => l,
            Err(e) => {
                report
                    .failed
                    .push((docs_dir_label(), failure_text(&docs_dir_label(), e)));
                return Ok(());
            }
        };
        // A remote `_docs` that is there but empty while both sides had documents was emptied by
        // hand: read like a wiped folder, not as every document archived.
        let emptied = remote.as_ref().is_some_and(|r| r.is_empty())
            && !local.is_empty()
            && state.files.keys().any(|k| is_doc_key(k));
        if remote.is_none() || !dir.is_dir() || emptied {
            state.files.retain(|k, _| !is_doc_key(k));
        }
        let remote = remote.unwrap_or_default();
        let key = |leaf: &str| format!("{DOC_KEY_PREFIX}{leaf}");
        let locals: BTreeMap<String, &LocalFile> =
            local.iter().map(|f| (f.name.clone(), f)).collect();
        let remotes: BTreeMap<String, &RemoteFile> =
            remote.iter().map(|f| (f.name.clone(), f)).collect();
        let mut names: BTreeSet<String> = locals.keys().chain(remotes.keys()).cloned().collect();
        names.extend(
            state
                .files
                .keys()
                .filter_map(|k| k.strip_prefix(DOC_KEY_PREFIX).map(str::to_string)),
        );
        // Projects whose workbook waits for the next run: their documents wait too.
        let waiting: BTreeSet<String> = report
            .left_over()
            .filter_map(|n| n.strip_suffix(".xlsx").map(str::to_string))
            .collect();
        let paths = crate::store::paths::Paths::new(dir.parent().unwrap_or(dir));
        let mut changed = Vec::new();
        for name in names {
            if crate::store::docs::parse_file_name(&name)
                .is_some_and(|(project, _)| waiting.contains(&project))
            {
                report.deferred.push(name);
                continue;
            }
            let l = locals.get(&name).copied();
            let r = remotes.get(&name).copied();
            let record = state.files.get(&key(&name)).cloned();
            let Some(action) = decide(&name, l, r, record.as_ref(), false) else {
                // Gone from both sides: the record means nothing any more.
                if l.is_none() && r.is_none() {
                    state.files.remove(&key(&name));
                }
                continue;
            };
            let path = dir.join(&name);
            // Names of conflict copies this file made (they are new local files).
            let mut copies: Vec<String> = Vec::new();
            // Ok(Some(local_changed)) for a change, Ok(None) for nothing to report.
            let result: Result<Option<bool>, BackendError> = async {
                match action {
                    Action::Upload(_) => {
                        let bytes =
                            std::fs::read(&path).map_err(|e| BackendError::Other(e.to_string()))?;
                        let hash = sha256_hex(&bytes);
                        let f = backend.upload_doc(&name, r, bytes).await?;
                        put_record(state, key(&name), &f, hash);
                        Ok(Some(false))
                    }
                    Action::Download(_) => {
                        let r = r.expect("a download has a remote file");
                        let bytes = backend.download(r).await?;
                        let written = {
                            let _store = host.lock_store();
                            // Written only over the version the plan saw: an edit made while the
                            // download ran is kept and decided next run.
                            let untouched = match std::fs::read(&path) {
                                Ok(current) => l.is_some_and(|l| sha256_hex(&current) == l.hash),
                                Err(e) if e.kind() == std::io::ErrorKind::NotFound => l.is_none(),
                                Err(e) => return Err(BackendError::Other(e.to_string())),
                            };
                            if untouched {
                                if let Some(parent) = path.parent() {
                                    std::fs::create_dir_all(parent)
                                        .map_err(|e| BackendError::Other(e.to_string()))?;
                                }
                                crate::store::paths::write_atomic(&path, &bytes)
                                    .map_err(|e| BackendError::Other(e.to_string()))?;
                            }
                            untouched
                        };
                        if !written {
                            report.deferred.push(name.clone());
                            report.rerun = true;
                            return Ok(None);
                        }
                        put_record(state, key(&name), r, sha256_hex(&bytes));
                        Ok(Some(true))
                    }
                    Action::Conflict { .. } => {
                        let r = r.expect("a conflict has a remote file");
                        let theirs = backend.download(r).await?;
                        let ours =
                            std::fs::read(&path).map_err(|e| BackendError::Other(e.to_string()))?;
                        if ours == theirs {
                            // The same content on both sides (a backend whose version is not the hash).
                            put_record(state, key(&name), r, sha256_hex(&ours));
                            return Ok(None);
                        }
                        let (project, id) = crate::store::docs::parse_file_name(&name)
                            .expect("only document names reach here");
                        let a = crate::store::docs::parse(
                            &project,
                            &id,
                            &String::from_utf8_lossy(&ours),
                        );
                        let b = crate::store::docs::parse(
                            &project,
                            &id,
                            &String::from_utf8_lossy(&theirs),
                        );
                        // The newer `updated` keeps the name; the other becomes a new document.
                        let remote_wins = doc_is_newer(&b.updated, &a.updated);
                        let (loser, winner_bytes) = if remote_wins {
                            (a, theirs)
                        } else {
                            (b, ours.clone())
                        };
                        let now = Local::now();
                        {
                            let _store = host.lock_store();
                            // An edit made while the download ran stays: decided next run.
                            if std::fs::read(&path).ok().as_deref() != Some(ours.as_slice()) {
                                report.deferred.push(name.clone());
                                report.rerun = true;
                                return Ok(None);
                            }
                            // The loser is saved first, so nothing is lost if the next step fails.
                            // A copy an earlier run made (its follow-up failed) is used again.
                            if existing_conflict_copy(dir, &project, &loser).is_none() {
                                let copy = crate::store::docs::conflict_copy(
                                    &paths,
                                    &project,
                                    &loser,
                                    now.fixed_offset(),
                                    now.timestamp_millis() as u64,
                                )
                                .map_err(|e| BackendError::Other(e.to_string()))?;
                                copies.push(crate::store::docs::file_name(&project, &copy.id));
                            }
                            if remote_wins {
                                crate::store::paths::write_atomic(&path, &winner_bytes)
                                    .map_err(|e| BackendError::Other(e.to_string()))?;
                            }
                        }
                        if remote_wins {
                            put_record(state, key(&name), r, sha256_hex(&winner_bytes));
                        } else {
                            let hash = sha256_hex(&winner_bytes);
                            let f = backend.upload_doc(&name, Some(r), winner_bytes).await?;
                            put_record(state, key(&name), &f, hash);
                        }
                        // The copy is a new local file: the next run uploads it.
                        report.rerun = true;
                        Ok(Some(true))
                    }
                    Action::ArchiveRemote(_) => {
                        backend
                            .archive_doc(r.expect("an archive has a remote file"))
                            .await?;
                        state.files.remove(&key(&name));
                        Ok(Some(false))
                    }
                    Action::ArchiveLocal(_) => {
                        if let Some((project, id)) = crate::store::docs::parse_file_name(&name) {
                            let _store = host.lock_store();
                            // Only the version the plan saw is archived: an edit made during the
                            // run stays and is decided next run.
                            let untouched = match std::fs::read(&path) {
                                Ok(current) => l.is_some_and(|l| sha256_hex(&current) == l.hash),
                                Err(e) if e.kind() == std::io::ErrorKind::NotFound => true,
                                Err(e) => return Err(BackendError::Other(e.to_string())),
                            };
                            if !untouched {
                                report.deferred.push(name.clone());
                                report.rerun = true;
                                return Ok(None);
                            }
                            crate::store::docs::archive(&paths, &project, Some(&id), self.now())
                                .map_err(|e| BackendError::Other(e.to_string()))?;
                        }
                        state.files.remove(&key(&name));
                        Ok(Some(true))
                    }
                    Action::Record(_) => {
                        // Both sides hold the same content: only the record is written (not a change).
                        if let (Some(l), Some(r)) = (l, r) {
                            put_record(state, key(&name), r, l.hash.clone());
                        }
                        Ok(None)
                    }
                    _ => Ok(None),
                }
            }
            .await;
            changed.append(&mut copies);
            match result {
                Ok(None) => {}
                Ok(Some(local_changed)) => {
                    report.docs.push(name.clone());
                    if local_changed {
                        changed.push(name);
                    }
                }
                // Like a workbook: retried once at once, then left to the schedule.
                Err(BackendError::Precondition) if !is_retry => {
                    report.deferred.push(name);
                    report.rerun = true;
                }
                Err(BackendError::Precondition) => {
                    let m = format!(
                        "「{name}」は同期先でも更新され続けているため同期できませんでした (次の同期でもう一度試します)"
                    );
                    report.failed.push((name, m));
                }
                Err(e @ (BackendError::Auth | BackendError::Offline(_))) => return Err(e),
                Err(e) => report.failed.push((name.clone(), failure_text(&name, e))),
            }
        }
        if !changed.is_empty() {
            host.docs_changed(&changed);
        }
        Ok(())
    }
}

/// Writes a comment or log file from the remote side, under the store lock (the app appends under it
/// too): what is on disk now is merged in, so a comment written while the run was away is kept.
/// The record keeps the remote content's hash, so a kept local line is uploaded next run.
fn write_merged_lines(
    host: &dyn SyncHost,
    path: &Path,
    incoming: &[u8],
) -> crate::error::AppResult<()> {
    let _store = host.lock_store();
    let bytes = match std::fs::read(path) {
        Ok(current) if current == incoming => return Ok(()),
        Ok(current) => crate::store::comments::merge(
            &String::from_utf8_lossy(&current),
            &String::from_utf8_lossy(incoming),
        )
        .into_bytes(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => incoming.to_vec(),
        Err(e) => return Err(e.into()),
    };
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    crate::store::paths::write_atomic(path, &bytes)
}

/// Writes a log file downloaded because only the remote side changed: the remote bytes replace the
/// local copy exactly. `listed` is the local hash the run listed (`None` when there was no local
/// file). If the app wrote the file while the run was away (its content no longer matches the
/// listing), the lines are merged instead, as in [`write_merged_lines`], and the record (which
/// keeps the remote content's hash) makes the next run upload the merged copy.
fn write_log_download(
    host: &dyn SyncHost,
    path: &Path,
    incoming: &[u8],
    listed: Option<&str>,
) -> crate::error::AppResult<()> {
    let _store = host.lock_store();
    let bytes = match std::fs::read(path) {
        Ok(current) if current == incoming => return Ok(()),
        Ok(current) if listed == Some(sha256_hex(&current).as_str()) => incoming.to_vec(),
        Ok(current) => crate::store::comments::merge(
            &String::from_utf8_lossy(&current),
            &String::from_utf8_lossy(incoming),
        )
        .into_bytes(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => incoming.to_vec(),
        Err(e) => return Err(e.into()),
    };
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    crate::store::paths::write_atomic(path, &bytes)
}

fn put_record(state: &mut SyncState, key: String, remote: &RemoteFile, local_hash: String) {
    state.files.insert(
        key,
        FileRecord {
            remote_id: remote.id.clone(),
            remote_version: remote.version.clone(),
            remote_modified: remote.modified,
            local_hash,
        },
    );
}

/// The sync targets in the data folder with their hash and modification time. A file that
/// cannot be read goes into `skip` (left out of the listing it would read as deleted). An error
/// while listing the folder itself fails the whole listing: it must be complete.
fn list_local(dir: &Path, skip: &mut BTreeSet<String>) -> std::io::Result<Vec<LocalFile>> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if !is_sync_target(&name) {
            continue;
        }
        let path = entry.path();
        let meta = match std::fs::metadata(&path) {
            Ok(m) => m,
            Err(_) => {
                skip.insert(name);
                continue;
            }
        };
        if !meta.is_file() {
            continue;
        }
        match std::fs::read(&path).and_then(|bytes| Ok((bytes, meta.modified()?))) {
            Ok((bytes, mtime)) => files.push(LocalFile {
                name,
                hash: sha256_hex(&bytes),
                modified: DateTime::<Local>::from(mtime).naive_local(),
            }),
            Err(_) => {
                skip.insert(name);
            }
        }
    }
    Ok(files)
}

/// Drops the records of files that are gone from both sides (`true` when any was dropped).
/// They mean nothing any more, and left in place they would keep the wiped-side guard armed.
/// A skipped name keeps its record (it may just be unreadable right now).
fn drop_gone_records(
    state: &mut SyncState,
    local: &[LocalFile],
    remote: &[RemoteFile],
    skip: &BTreeSet<String>,
) -> bool {
    let present: BTreeSet<String> = local
        .iter()
        .map(|f| fold(&f.name))
        .chain(remote.iter().map(|f| fold(&f.name)))
        .chain(skip.iter().map(|n| fold(n)))
        .collect();
    let before = state.files.len();
    // Comment, log and document records belong to their passes, which drop their own.
    state.files.retain(|name, _| {
        is_comment_key(name)
            || is_log_key(name)
            || is_doc_key(name)
            || present.contains(&fold(name))
    });
    state.files.len() != before
}

/// Notes the root folder the listing came from (`StorageBackend::root_identity`); `true` when
/// `state` changed. When it is not the folder the records were made against (Drive found
/// another `PowerToDo` folder, e.g. after two PCs made one each at their first sync), or the
/// records do not say which folder they were made against, they are dropped: read against
/// another folder they would take this PC's files for deleted (archive) and the remote's for
/// updates (overwrite without a copy). Without records both sides are compared by content, as
/// at a first sync. The same folder keeps its records, so an emptied folder is still `Suspect`.
fn adopt_root(state: &mut SyncState, listed: Option<String>) -> bool {
    let Some(listed) = listed else {
        return false;
    };
    if state.remote_root_id.as_deref() == Some(listed.as_str()) {
        return false;
    }
    if !state.files.is_empty() {
        eprintln!("the sync target's root folder changed; comparing the files by content");
        state.files.clear();
    }
    state.remote_root_id = Some(listed);
    true
}

/// Writes `bytes` as a new file at `path`; never replaces an existing one.
fn write_new_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    let mut tmp = tempfile::Builder::new()
        .prefix(".powertodo-")
        .suffix(".tmp")
        .tempfile_in(dir)?;
    tmp.write_all(bytes)?;
    tmp.as_file().sync_all()?;
    tmp.persist_noclobber(path).map_err(|e| e.error)?;
    Ok(())
}

/// How a downloaded file was taken into the store.
enum Loaded {
    Project(String),
    Common,
    New,
}

/// Loads the file just written for `key` into the store.
fn load_written(store: &mut ProjectStore, key: &str, name: &str) -> Result<Loaded, FileError> {
    let loaded = if key == COMMON_KEY {
        store.reload_common().map(|()| Loaded::Common)
    } else if store.summaries().iter().any(|p| p.name == key) {
        store
            .reload_external(key)
            .map(|()| Loaded::Project(key.to_string()))
    } else {
        store.adopt_new_file(key).map(|_| Loaded::New)
    };
    loaded.map_err(|e| FileError::Local(format!("「{name}」を読み込めませんでした: {e}")))
}

/// The office app that has `<dir>/<name>` open, judged by its lock file: Excel's owner file
/// `~$<name>` (for a longer name Excel replaces the first two characters instead, so
/// `~$<name without them>` counts too) or LibreOffice's `.~lock.<name>#`. Replacing or moving a
/// workbook that is open there would be undone by the app's next save, which would also write
/// over what came from the other PC without a conflict copy. Saving it later is an external
/// change (Phase 2) and the next run makes a normal conflict of it.
fn open_in_app(dir: &Path, name: &str) -> Option<&'static str> {
    let rest: String = name.chars().skip(2).collect();
    let excel = [format!("~${name}"), format!("~${rest}")];
    if excel.iter().any(|lock| dir.join(lock).exists()) {
        return Some("Excel");
    }
    if dir.join(format!(".~lock.{name}#")).exists() {
        return Some("LibreOffice");
    }
    None
}

/// Under the store lock, right before a local write: the store still has the run's data folder,
/// `key` has no unsaved, held or in-flight edits, no office app has `name` open, and `name`
/// still has the content the plan saw (`expected`; `None` = no file).
fn check_local(
    store: &ProjectStore,
    saving: &BTreeSet<String>,
    data_dir: &Path,
    key: &str,
    name: &str,
    expected: Option<&str>,
) -> Result<(), FileError> {
    if store.paths().data_dir != data_dir {
        return Err(FileError::Changed);
    }
    if is_busy(store, saving, key) {
        return Err(FileError::Deferred);
    }
    if let Some(app) = open_in_app(data_dir, name) {
        return Err(FileError::Open(app));
    }
    let current = match std::fs::read(data_dir.join(name)) {
        Ok(bytes) => Some(sha256_hex(&bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => return Err(FileError::Deferred),
    };
    if current.as_deref() != expected {
        return Err(FileError::Deferred);
    }
    Ok(())
}

fn key_of(name: &str) -> Result<String, FileError> {
    file_key(name).ok_or_else(|| FileError::Local(format!("「{name}」は同期できません")))
}

/// One run in progress.
struct Run<'a> {
    engine: &'a SyncEngine,
    host: &'a dyn SyncHost,
    backend: Arc<dyn StorageBackend>,
    data_dir: PathBuf,
    generation: u64,
    mode: PlanMode,
    /// This run is the one immediate retry after a failed precondition.
    is_retry: bool,
    /// The local listing the plan saw, by exact name.
    local: BTreeMap<String, LocalFile>,
    remote: Vec<RemoteFile>,
    /// The records the plan saw.
    records: BTreeMap<String, FileRecord>,
    state: SyncState,
    report: SyncReport,
    /// Conflict copy names given out in this run.
    taken: BTreeSet<String>,
    /// Names whose record this run wrote or removed (a mirror keeps only these and the ones it
    /// left for later).
    done: BTreeSet<String>,
}

impl Run<'_> {
    async fn execute(&mut self, actions: Vec<Action>) -> Result<(), Stop> {
        for action in actions {
            let (name, result) = match action {
                Action::Upload(n) => {
                    let r = self.upload(&n).await;
                    (n, r)
                }
                Action::Download(n) => {
                    let r = self.download(&n).await;
                    (n, r)
                }
                Action::ArchiveRemote(n) => {
                    let r = self.archive_remote(&n).await;
                    (n, r)
                }
                Action::ArchiveLocal(n) => {
                    let r = self.archive_local(&n);
                    (n, r)
                }
                Action::Conflict { name, keep } => {
                    let r = self.conflict(&name, keep).await;
                    (name, r)
                }
                Action::Record(n) => {
                    let r = self.record_only(&n);
                    (n, r)
                }
                Action::NameClash { names } => {
                    self.report.clashes.push(names);
                    continue;
                }
                // `run` returns before executing anything when a side is suspect.
                Action::Suspect { .. } => continue,
            };
            match result {
                Ok(()) => {}
                Err(FileError::Deferred) => self.report.deferred.push(name),
                Err(FileError::Open(app)) => {
                    self.report.deferred.push(name.clone());
                    self.report.open.push((name, app));
                }
                // Someone else wrote first: nothing was written, the record stays, and the
                // next run (asked for at once) sees their version and plans a conflict.
                Err(FileError::Backend(BackendError::Precondition)) if !self.is_retry => {
                    self.report.deferred.push(name);
                    self.report.rerun = true;
                }
                // The retry met it again: the file keeps changing on the remote (or the
                // server never honours the condition). Say so instead of looking synced.
                Err(FileError::Backend(BackendError::Precondition)) => {
                    let m = format!(
                        "「{name}」は同期先でも更新され続けているため同期できませんでした (次の同期でもう一度試します)"
                    );
                    self.report.failed.push((name, m));
                }
                Err(FileError::Local(m)) => self.report.failed.push((name, m)),
                Err(FileError::Backend(e @ (BackendError::Auth | BackendError::Offline(_)))) => {
                    return Err(Stop::Backend(e));
                }
                Err(FileError::Backend(e)) => {
                    let m = failure_text(&name, &e);
                    self.report.failed.push((name, m));
                }
                Err(FileError::Changed) => return Err(Stop::Changed),
            }
        }
        Ok(())
    }

    fn planned_hash(&self, name: &str) -> Option<String> {
        self.local.get(name).map(|f| f.hash.clone())
    }

    /// The remote file of `name`. Drive can hold a name twice: then the one in the record.
    fn remote_for(&self, name: &str) -> Option<RemoteFile> {
        let same: Vec<&RemoteFile> = self.remote.iter().filter(|r| r.name == name).collect();
        match same.as_slice() {
            [] => None,
            [one] => Some((*one).clone()),
            many => {
                let id = &self.records.get(name)?.remote_id;
                many.iter().find(|r| &r.id == id).map(|r| (*r).clone())
            }
        }
    }

    fn record(
        &mut self,
        name: &str,
        remote: &RemoteFile,
        local_hash: String,
    ) -> Result<(), FileError> {
        self.engine.base().keep(name, &self.data_dir, &local_hash);
        self.state.files.insert(
            name.to_string(),
            FileRecord {
                remote_id: remote.id.clone(),
                remote_version: remote.version.clone(),
                remote_modified: remote.modified,
                local_hash,
            },
        );
        self.done.insert(name.to_string());
        self.save()
    }

    fn forget(&mut self, name: &str) -> Result<(), FileError> {
        self.engine.base().remove(name);
        self.state.files.remove(name);
        self.done.insert(name.to_string());
        self.save()
    }

    fn save(&self) -> Result<(), FileError> {
        if self.engine.save_state(self.generation, &self.state) {
            Ok(())
        } else {
            Err(FileError::Changed)
        }
    }

    /// The remote file holds content with SHA-256 `hash` (a SHA version says so, otherwise the
    /// content is fetched and compared).
    async fn remote_has(&self, remote: &RemoteFile, hash: &str) -> Result<bool, FileError> {
        if remote.version == hash {
            return Ok(true);
        }
        let bytes = self.backend.download(remote).await?;
        Ok(sha256_hex(&bytes) == hash)
    }

    /// The store could not read this PC's copy of `key` (`LoadedProject::Failed`).
    fn local_load_failed(&self, key: &str) -> bool {
        self.host
            .lock_store()
            .as_ref()
            .is_some_and(|s| s.load_failed(key))
    }

    async fn upload(&mut self, name: &str) -> Result<(), FileError> {
        let planned = self.planned_hash(name).ok_or(FileError::Deferred)?;
        // A workbook this PC cannot read is not sent (a download may still repair it).
        if self.local_load_failed(&key_of(name)?) {
            return Err(FileError::Local(format!(
                "「{name}」はこの PC で読み込めていないため送りません"
            )));
        }
        // Read again: a save since the listing would make the hash wrong. Next round then.
        let bytes = std::fs::read(self.data_dir.join(name)).map_err(|_| FileError::Deferred)?;
        if sha256_hex(&bytes) != planned {
            return Err(FileError::Deferred);
        }
        let mut existing = self.remote_for(name);
        if self.mode == PlanMode::MirrorLocal
            && let Some(old) = existing.clone()
        {
            if self.remote_has(&old, &planned).await? {
                self.record(name, &old, planned)?;
                self.report.recorded.push(name.to_string());
                return Ok(());
            }
            // Keep what the remote held before the mirror replaces it.
            self.backend.move_to_archive(&old).await?;
            // That record is void now (should the upload fail, the next run uploads anew).
            self.state.files.remove(name);
            self.save()?;
            existing = None;
        }
        let uploaded = self.backend.upload(name, existing.as_ref(), bytes).await?;
        self.record(name, &uploaded, planned)?;
        self.report.uploaded.push(name.to_string());
        Ok(())
    }

    async fn download(&mut self, name: &str) -> Result<(), FileError> {
        let remote = self.remote_for(name).ok_or_else(|| missing_remote(name))?;
        let planned = self.planned_hash(name);
        let bytes = self.backend.download(&remote).await?;
        let hash = sha256_hex(&bytes);
        if planned.as_deref() == Some(hash.as_str()) {
            self.record(name, &remote, hash)?;
            self.report.recorded.push(name.to_string());
            return Ok(());
        }
        let staged = stage(&self.data_dir, name, &bytes)?;
        // A mirror keeps the local file it replaces.
        let keep_old = self.mode == PlanMode::MirrorRemote && planned.is_some();
        self.write_local(name, staged, planned.as_deref(), keep_old)?;
        self.record(name, &remote, hash)?;
        self.report.downloaded.push(name.to_string());
        Ok(())
    }

    /// Puts a checked download ([`stage`]) over `<data>/<name>` through the store and loads it,
    /// then tells the UI. `expected` is the content the plan saw (see [`check_local`]).
    fn write_local(
        &mut self,
        name: &str,
        staged: StagedDownload,
        expected: Option<&str>,
        keep_old: bool,
    ) -> Result<(), FileError> {
        let key = key_of(name)?;
        let host = self.host;
        let loaded = {
            let mut guard = host.lock_store();
            let store = guard.as_mut().ok_or(FileError::Changed)?;
            check_local(
                store,
                &host.saving_keys(),
                &self.data_dir,
                &key,
                name,
                expected,
            )?;
            if keep_old {
                store
                    .keep_copy_before_sync(name, self.engine.now())
                    .map_err(|e| failure(name, e))?;
            }
            store
                .install_download(staged)
                .map_err(|e| failure(name, e))?;
            load_written(store, &key, name)
        };
        match loaded? {
            Loaded::Project(p) => host.projects_reloaded(&[p]),
            Loaded::Common => host.project_list_changed(true),
            Loaded::New => host.project_list_changed(false),
        }
        Ok(())
    }

    async fn archive_remote(&mut self, name: &str) -> Result<(), FileError> {
        let remote = self.remote_for(name).ok_or_else(|| missing_remote(name))?;
        {
            // The plan saw no local file. One that is back by now (an app that saves by
            // delete and rename, as Excel on Windows does) is not a deletion to follow.
            let guard = self.host.lock_store();
            let store = guard.as_ref().ok_or(FileError::Changed)?;
            if store.paths().data_dir != self.data_dir {
                return Err(FileError::Changed);
            }
            if std::fs::symlink_metadata(self.data_dir.join(name)).is_ok() {
                return Err(FileError::Deferred);
            }
        }
        self.backend.move_to_archive(&remote).await?;
        self.forget(name)?;
        self.report.archived_remote.push(name.to_string());
        Ok(())
    }

    fn archive_local(&mut self, name: &str) -> Result<(), FileError> {
        let planned = self.planned_hash(name).ok_or(FileError::Deferred)?;
        let key = key_of(name)?;
        let host = self.host;
        {
            let mut guard = host.lock_store();
            let store = guard.as_mut().ok_or(FileError::Changed)?;
            check_local(
                store,
                &host.saving_keys(),
                &self.data_dir,
                &key,
                name,
                Some(&planned),
            )?;
            store.archive_synced(name).map_err(|e| failure(name, e))?;
        }
        host.project_list_changed(false);
        host.project_archived(&key);
        self.forget(name)?;
        self.report.archived_local.push(name.to_string());
        Ok(())
    }

    fn record_only(&mut self, name: &str) -> Result<(), FileError> {
        let hash = self.planned_hash(name).ok_or(FileError::Deferred)?;
        let remote = self.remote_for(name).ok_or_else(|| missing_remote(name))?;
        self.record(name, &remote, hash)?;
        self.report.recorded.push(name.to_string());
        Ok(())
    }

    /// A conflict copy name that is free locally, remotely and in this run.
    fn free_conflict_name(&self, name: &str) -> String {
        let taken = |n: &str| {
            self.taken.contains(n)
                || self.remote.iter().any(|r| fold(&r.name) == fold(n))
                || self.data_dir.join(n).exists()
        };
        let base = conflict_name(name, self.engine.now());
        if !taken(&base) {
            return base;
        }
        let stem = base.strip_suffix(").xlsx").unwrap_or(&base).to_string();
        let mut i = 2;
        loop {
            let candidate = format!("{stem}-{i}).xlsx");
            if !taken(&candidate) {
                return candidate;
            }
            i += 1;
        }
    }

    /// Task-level merge spec section 3: the base of `name`, when the plan saw its record and
    /// the base still has the record's hash.
    fn merge_base(&self, name: &str) -> Option<Vec<u8>> {
        let record = self.records.get(name)?;
        self.engine.base().get(name, &record.local_hash)
    }

    /// The merged content, or `None` (a conflict copy then) when the store could not load the
    /// local file or one of the three contents cannot be merged.
    fn merge(
        &self,
        name: &str,
        key: &str,
        base: &[u8],
        local: &[u8],
        remote: &[u8],
        newer: Side,
    ) -> Option<Merged> {
        let (high_water, holidays) = {
            let guard = self.host.lock_store();
            let store = guard.as_ref()?;
            if store.load_failed(key) {
                return None;
            }
            (store.high_water(key), store.holidays())
        };
        let today = self.engine.now().date();
        match merge_files(
            name, base, local, remote, newer, high_water, &holidays, today,
        ) {
            Ok(m) => Some(m),
            Err(why) => {
                eprintln!("{name}: not merged, making a conflict copy: {why}");
                None
            }
        }
    }

    /// Both sides changed (spec section 3.3). The loser's content is kept as a conflict copy
    /// locally and remotely, then the winner is put on both sides. When the two contents are the
    /// same after all (an etag / md5 cannot tell), only the record is written. A fresh PC's
    /// pristine inbox / common workbook is just replaced (nothing to keep). A local workbook
    /// this PC cannot read never wins.
    async fn conflict(&mut self, name: &str, keep: Side) -> Result<(), FileError> {
        let remote = self.remote_for(name).ok_or_else(|| missing_remote(name))?;
        let planned = self.planned_hash(name).ok_or(FileError::Deferred)?;
        let key = key_of(name)?;
        let remote_bytes = self.backend.download(&remote).await?;
        let remote_hash = sha256_hex(&remote_bytes);
        let local_bytes =
            std::fs::read(self.data_dir.join(name)).map_err(|_| FileError::Deferred)?;
        if sha256_hex(&local_bytes) != planned {
            return Err(FileError::Deferred);
        }
        if remote_hash == planned {
            self.record(name, &remote, planned)?;
            self.report.recorded.push(name.to_string());
            return Ok(());
        }
        // Task-level merge spec section 3: merge when possible, else a conflict copy.
        if let Some(base) = self.merge_base(name) {
            // The local file will be replaced: make sure it can be before merging or uploading
            // (unsaved, being saved, open in Excel: next round).
            {
                let guard = self.host.lock_store();
                let store = guard.as_ref().ok_or(FileError::Changed)?;
                check_local(
                    store,
                    &self.host.saving_keys(),
                    &self.data_dir,
                    &key,
                    name,
                    Some(&planned),
                )?;
            }
            if let Some(merged) = self.merge(name, &key, &base, &local_bytes, &remote_bytes, keep) {
                let staged = stage(&self.data_dir, name, &merged.bytes)?;
                let hash = sha256_hex(&merged.bytes);
                // Up first: a refused upload leaves this side as it was, so the next run merges
                // the same local content against the newer remote.
                let uploaded = self
                    .backend
                    .upload(name, Some(&remote), merged.bytes)
                    .await?;
                self.write_local(name, staged, Some(&planned), false)?;
                if !merged.renumbered.is_empty() {
                    self.host.tasks_renumbered(&key, &merged.renumbered);
                    // Their comment files follow (spec ① §3.5); the comments pass of this run uploads
                    // them under the new No. The highest No. first, so a move never lands on a file
                    // another move still has to take away.
                    // Under the store lock: the app appends comments under it.
                    let _store = self.host.lock_store();
                    let paths = crate::store::paths::Paths::new(&self.data_dir);
                    let mut moves = merged.renumbered.clone();
                    moves.sort_by_key(|m| std::cmp::Reverse(m.0));
                    for (old, new) in moves {
                        if let Err(e) =
                            crate::store::comments::move_task(&paths, (&key, old), (&key, new))
                        {
                            eprintln!("comment files of {key} {old} did not follow to {new}: {e}");
                        }
                    }
                }
                self.record(name, &uploaded, hash)?;
                self.report.merged.push(name.to_string());
                return Ok(());
            }
        }
        let first_sync = !self.records.contains_key(name);
        let (keep, pristine) = {
            let guard = self.host.lock_store();
            let store = guard.as_ref().ok_or(FileError::Changed)?;
            let keep = if store.load_failed(&key) {
                Side::Remote
            } else {
                keep
            };
            if keep == Side::Remote {
                // The local file will be replaced: make sure it can be before making copies, so
                // a busy project does not get a new copy every round.
                check_local(
                    store,
                    &self.host.saving_keys(),
                    &self.data_dir,
                    &key,
                    name,
                    Some(&planned),
                )?;
            }
            (
                keep,
                first_sync && keep == Side::Remote && store.is_pristine(&key),
            )
        };
        // A remote winner must be readable before anything is copied or replaced.
        let staged = match keep {
            Side::Remote => Some(stage(&self.data_dir, name, &remote_bytes)?),
            Side::Local => None,
        };
        if pristine && let Some(staged) = staged {
            self.write_local(name, staged, Some(&planned), false)?;
            self.record(name, &remote, remote_hash)?;
            self.report.downloaded.push(name.to_string());
            return Ok(());
        }
        let copy = self.free_conflict_name(name);
        let loser = match keep {
            Side::Remote => local_bytes.clone(),
            Side::Local => remote_bytes.clone(),
        };
        write_new_file(&self.data_dir.join(&copy), &loser).map_err(|e| failure(name, e))?;
        self.taken.insert(copy.clone());
        self.backend.upload(&copy, None, loser).await?;
        self.report.conflicts.push((name.to_string(), copy.clone()));
        self.host.conflict(name, &copy);
        match (keep, staged) {
            (Side::Remote, Some(staged)) => {
                self.write_local(name, staged, Some(&planned), false)?;
                self.record(name, &remote, remote_hash)?;
            }
            _ => {
                let uploaded = self
                    .backend
                    .upload(name, Some(&remote), local_bytes)
                    .await?;
                self.record(name, &uploaded, planned)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{INBOX, TaskInput, TaskPatch};
    use crate::store::paths::Paths;
    use crate::store::project_book::read_project_book;
    use crate::sync::backend::{BoxFut, Failure, MemoryBackend};
    use std::fs;

    fn dt(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S").unwrap()
    }

    /// The engine's clock: conflict copies are named after it.
    const NOW: &str = "2026-10-16T09:30:00";
    const ROOT: &str = "http://nas:5005/powertodo/";
    const INBOX_FILE: &str = "受信トレイ.xlsx";

    /// A remote whose files are stamped `at` (decides who wins a conflict).
    fn backend_at(at: &str) -> Arc<MemoryBackend> {
        let t = dt(at);
        Arc::new(MemoryBackend::new(move || t))
    }

    fn backend() -> Arc<MemoryBackend> {
        backend_at(NOW)
    }

    fn input(title: &str) -> TaskInput {
        TaskInput {
            title: title.into(),
            section: None,
            priority: None,
            due: None,
            due_time: None,
            note: None,
            labels: vec![],
            parent_no: None,
            rrule: None,
            reminders: vec![],
            weight: None,
            estimate_minutes: None,
        }
    }

    #[derive(Debug, Clone, PartialEq)]
    enum Event {
        Status(SyncStatusView),
        Conflict(String, String),
        Reloaded(Vec<String>),
        ListChanged(bool),
        /// With whether the store lock was free then.
        Archived(String, bool),
        Renumbered(String, Vec<(u32, u32)>),
        MetricsChanged(Vec<String>),
        JournalChanged(Vec<String>),
    }

    #[derive(Default)]
    struct Host {
        store: Mutex<Option<ProjectStore>>,
        saving: Mutex<BTreeSet<String>>,
        events: Mutex<Vec<Event>>,
        /// `before_run` answers `false` while set.
        skip_runs: std::sync::atomic::AtomicBool,
    }

    impl Host {
        fn push(&self, e: Event) {
            self.events.lock().unwrap().push(e);
        }
    }

    impl SyncHost for Host {
        fn lock_store(&self) -> MutexGuard<'_, Option<ProjectStore>> {
            self.store.lock().unwrap()
        }
        fn saving_keys(&self) -> BTreeSet<String> {
            self.saving.lock().unwrap().clone()
        }
        fn status_changed(&self, status: &SyncStatusView) {
            self.push(Event::Status(status.clone()));
        }
        fn conflict(&self, file: &str, conflict_file: &str) {
            self.push(Event::Conflict(file.into(), conflict_file.into()));
        }
        fn projects_reloaded(&self, names: &[String]) {
            self.push(Event::Reloaded(names.to_vec()));
        }
        fn project_list_changed(&self, common_reloaded: bool) {
            self.push(Event::ListChanged(common_reloaded));
        }
        fn before_run(&self) -> bool {
            !self.skip_runs.load(std::sync::atomic::Ordering::SeqCst)
        }
        fn project_archived(&self, project: &str) {
            let free = self.store.try_lock().is_ok();
            self.push(Event::Archived(project.into(), free));
        }
        fn tasks_renumbered(&self, project: &str, moves: &[(u32, u32)]) {
            self.push(Event::Renumbered(project.into(), moves.to_vec()));
        }
        fn metrics_changed(&self, files: &[String]) {
            self.push(Event::MetricsChanged(files.to_vec()));
        }
        fn journal_changed(&self, files: &[String]) {
            self.push(Event::JournalChanged(files.to_vec()));
        }
    }

    fn open_store(data: &Path) -> ProjectStore {
        ProjectStore::open(Paths::new(data), || dt("2026-10-16T09:00:00"), true).unwrap()
    }

    /// One PC: a data folder with an open store, an app data folder, an engine.
    struct Pc {
        _tmp: tempfile::TempDir,
        data: PathBuf,
        app: PathBuf,
        host: Arc<Host>,
        engine: SyncEngine,
    }

    impl Pc {
        fn new(remote: &Arc<MemoryBackend>) -> Pc {
            Pc::with_backend(remote.clone(), None)
        }

        /// `seed`: the `*.xlsx` files of that folder are copied in before the store opens.
        fn with_backend(backend: Arc<dyn StorageBackend>, seed: Option<&Path>) -> Pc {
            let tmp = tempfile::tempdir().unwrap();
            let data = tmp.path().join("data");
            let app = tmp.path().join("app");
            if let Some(seed) = seed {
                fs::create_dir_all(&data).unwrap();
                for e in fs::read_dir(seed).unwrap() {
                    let p = e.unwrap().path();
                    if p.is_file() && p.extension().is_some_and(|x| x == "xlsx") {
                        fs::copy(&p, data.join(p.file_name().unwrap())).unwrap();
                    }
                }
            }
            let host = Arc::new(Host::default());
            *host.store.lock().unwrap() = Some(open_store(&data));
            let engine = SyncEngine::with_clock(app.clone(), || dt(NOW));
            engine.set_backend(Some(backend), BackendKind::Nas, ROOT);
            Pc {
                _tmp: tmp,
                data,
                app,
                host,
                engine,
            }
        }

        fn with<R>(&self, f: impl FnOnce(&mut ProjectStore) -> R) -> R {
            f(self.host.store.lock().unwrap().as_mut().unwrap())
        }

        async fn sync(&self) -> SyncReport {
            self.engine.run_once(self.host.as_ref()).await
        }

        async fn mirror(&self, mode: PlanMode) -> SyncReport {
            self.engine.run_mirror(self.host.as_ref(), mode).await
        }

        fn create(&self, project: &str) {
            self.with(|s| {
                s.create_project(project, "var(--color-text-muted)")
                    .unwrap();
            });
        }

        /// Adds a task and saves the project.
        fn add(&self, project: &str, title: &str) {
            self.with(|s| {
                s.add_task(project, input(title)).unwrap();
                s.save(project).unwrap();
            });
        }

        /// Task titles of the project as the store has it in memory.
        fn titles(&self, project: &str) -> Vec<String> {
            self.with(|s| {
                s.view(project)
                    .unwrap()
                    .tasks
                    .iter()
                    .map(|t| t.title.clone())
                    .collect()
            })
        }

        fn file(&self, name: &str) -> Vec<u8> {
            fs::read(self.data.join(name)).unwrap()
        }

        fn has(&self, name: &str) -> bool {
            self.data.join(name).exists()
        }

        fn events(&self) -> Vec<Event> {
            self.host.events.lock().unwrap().clone()
        }

        fn records(&self) -> BTreeMap<String, FileRecord> {
            SyncState::load(&self.app, &self.data, BackendKind::Nas, ROOT).files
        }

        fn archive_names(&self) -> Vec<String> {
            let Ok(entries) = fs::read_dir(self.data.join("archive")) else {
                return Vec::new();
            };
            let mut names: Vec<String> = entries
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                .collect();
            names.sort();
            names
        }
    }

    fn titles_in(bytes: &[u8]) -> Vec<String> {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("x.xlsx");
        fs::write(&path, bytes).unwrap();
        read_project_book(&path)
            .unwrap()
            .tasks
            .into_iter()
            .map(|t| t.title)
            .collect()
    }

    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    fn sorted(mut v: Vec<String>) -> Vec<String> {
        v.sort();
        v
    }

    /// Nothing was done (no file action at all).
    fn idle(r: &SyncReport) -> bool {
        r.uploaded.is_empty()
            && r.downloaded.is_empty()
            && r.recorded.is_empty()
            && r.archived_local.is_empty()
            && r.archived_remote.is_empty()
            && r.conflicts.is_empty()
            && r.deferred.is_empty()
            && r.failed.is_empty()
            && r.clashes.is_empty()
            && r.merged.is_empty()
            && r.comments.is_empty()
            && r.activity.is_empty()
            && r.metrics.is_empty()
            && r.journal.is_empty()
            && r.docs.is_empty()
            && r.attachments.is_empty()
    }

    /// A with a project 仕事, synced; B joined (its fresh inbox and common workbook became
    /// conflict copies, the rest came down).
    async fn two_pcs(remote: &Arc<MemoryBackend>) -> (Pc, Pc) {
        let a = Pc::new(remote);
        a.add(INBOX, "牛乳を買う");
        a.create("仕事");
        a.add("仕事", "資料を作る");
        let r = a.sync().await;
        assert_eq!(r.outcome, RunOutcome::Done);
        assert_eq!(
            sorted(r.uploaded),
            names(&["_PowerToDo.xlsx", "仕事.xlsx", INBOX_FILE])
        );
        let b = Pc::new(remote);
        let r = b.sync().await;
        assert_eq!(r.outcome, RunOutcome::Done, "{r:?}");
        (a, b)
    }

    #[tokio::test]
    async fn the_base_follows_the_records() {
        let remote = backend();
        let (a, _b) = two_pcs(&remote).await;
        let base = BaseStore::new(&a.app);
        let records = a.records();
        assert!(!records.is_empty());
        for (name, rec) in records {
            assert_eq!(
                base.get(&name, &rec.local_hash),
                Some(a.file(&name)),
                "{name}"
            );
        }
        a.engine.reset_records();
        assert!(
            base.get(INBOX_FILE, &sha256_hex(&a.file(INBOX_FILE)))
                .is_none()
        );
    }

    fn edit_title(title: &str) -> TaskPatch {
        TaskPatch {
            title: Some(title.into()),
            ..Default::default()
        }
    }

    fn three(a: &str, b: &str, c: &str) -> Vec<String> {
        sorted(names(&[a, b, c]))
    }

    #[tokio::test]
    async fn two_pcs_adding_to_the_inbox_merge() {
        let remote = backend_at("2100-01-01T00:00:00");
        let (a, b) = two_pcs(&remote).await;
        a.add(INBOX, "Aの変更");
        b.add(INBOX, "Bの変更");
        assert_eq!(a.sync().await.uploaded, [INBOX_FILE]);
        let r = b.sync().await;
        assert_eq!(r.merged, [INBOX_FILE], "{r:?}");
        assert!(r.conflicts.is_empty());
        assert!(!b.events().iter().any(|e| matches!(e, Event::Conflict(..))));
        assert_eq!(
            sorted(b.titles(INBOX)),
            three("牛乳を買う", "Aの変更", "Bの変更")
        );
        assert_eq!(b.file(INBOX_FILE), remote.get(INBOX_FILE).unwrap());
        // Both added No. 2: A's (on the remote) keeps it, B's moved.
        let moved = b.events().into_iter().find_map(|e| match e {
            Event::Renumbered(p, m) => Some((p, m)),
            _ => None,
        });
        assert_eq!(moved, Some((INBOX.to_string(), vec![(2, 3)])));
        assert_eq!(a.sync().await.downloaded, [INBOX_FILE]);
        assert_eq!(
            sorted(a.titles(INBOX)),
            three("牛乳を買う", "Aの変更", "Bの変更")
        );
        assert!(idle(&b.sync().await));
        assert!(futures_names(&remote).iter().all(|n| !n.contains("競合")));
    }

    #[tokio::test]
    async fn two_pcs_editing_different_tasks_merge() {
        let remote = backend();
        let (a, b) = two_pcs(&remote).await;
        a.add(INBOX, "パン");
        a.sync().await;
        b.sync().await;
        a.with(|s| {
            s.update_task(INBOX, 1, edit_title("牛乳を2本")).unwrap();
            s.save(INBOX).unwrap();
        });
        b.with(|s| {
            s.update_task(INBOX, 2, edit_title("食パン")).unwrap();
            s.save(INBOX).unwrap();
        });
        a.sync().await;
        assert_eq!(b.sync().await.merged, [INBOX_FILE]);
        assert_eq!(b.titles(INBOX), ["牛乳を2本", "食パン"]);
    }

    #[tokio::test]
    async fn without_a_base_a_conflict_copy_is_made() {
        let remote = backend_at("2100-01-01T00:00:00");
        let (a, b) = two_pcs(&remote).await;
        a.add(INBOX, "Aの変更");
        b.add(INBOX, "Bの変更");
        a.sync().await;
        b.engine.base().remove(INBOX_FILE);
        let r = b.sync().await;
        assert!(r.merged.is_empty());
        assert_eq!(r.conflicts.len(), 1);
        assert_eq!(b.titles(INBOX), ["牛乳を買う", "Aの変更"]);
    }

    #[tokio::test]
    async fn merge_upload_refused_merges_again_next_run() {
        let remote = backend_at("2100-01-01T00:00:00");
        let (a, b) = two_pcs(&remote).await;
        a.add(INBOX, "Aの変更");
        b.add(INBOX, "Bの変更");
        a.sync().await;
        // Another upload of A lands right before B's merged upload.
        a.add(INBOX, "Aの2つ目");
        remote.race_upload(INBOX_FILE, &a.file(INBOX_FILE));
        let r = b.sync().await;
        assert!(r.merged.is_empty(), "{r:?}");
        let r = b.sync().await;
        assert_eq!(r.merged, [INBOX_FILE], "{r:?}");
        assert_eq!(
            sorted(b.titles(INBOX)),
            sorted(names(&["牛乳を買う", "Aの変更", "Aの2つ目", "Bの変更"]))
        );
        assert_eq!(b.file(INBOX_FILE), remote.get(INBOX_FILE).unwrap());
    }

    #[tokio::test]
    async fn a_refused_merge_upload_changes_nothing_locally() {
        // Local files are newer than the remote (stamped NOW, in the past).
        let remote = backend();
        let (a, b) = two_pcs(&remote).await;
        a.with(|s| {
            s.update_task(INBOX, 1, edit_title("Y")).unwrap();
            s.save(INBOX).unwrap();
        });
        a.sync().await;
        b.with(|s| {
            let patch = TaskPatch {
                note: Some(Some("スーパーで".into())),
                ..Default::default()
            };
            s.update_task(INBOX, 1, patch).unwrap();
            s.save(INBOX).unwrap();
        });
        let before = b.file(INBOX_FILE);
        // A renames again right before B's merged upload.
        a.with(|s| {
            s.update_task(INBOX, 1, edit_title("Z")).unwrap();
            s.save(INBOX).unwrap();
        });
        remote.race_upload(INBOX_FILE, &a.file(INBOX_FILE));
        let r = b.sync().await;
        assert!(r.merged.is_empty(), "{r:?}");
        assert_eq!(
            b.file(INBOX_FILE),
            before,
            "nothing installed before the upload"
        );
        let r = b.sync().await;
        assert_eq!(r.merged, [INBOX_FILE], "{r:?}");
        let task = b.with(|s| s.view(INBOX).unwrap().tasks[0].clone());
        assert_eq!(task.title, "Z", "A's later rename is not lost");
        assert_eq!(task.note.as_deref(), Some("スーパーで"));
    }

    #[tokio::test]
    async fn a_busy_local_file_is_not_merged() {
        let remote = backend_at("2100-01-01T00:00:00");
        let (a, b) = two_pcs(&remote).await;
        a.add(INBOX, "Aの変更");
        b.add(INBOX, "Bの変更");
        a.sync().await;
        let remote_before = remote.get(INBOX_FILE).unwrap();
        b.host.saving.lock().unwrap().insert(INBOX.to_string());
        let r = b.sync().await;
        assert!(r.merged.is_empty(), "{r:?}");
        assert_eq!(
            remote.get(INBOX_FILE).unwrap(),
            remote_before,
            "nothing uploaded"
        );
    }

    // ---- comments (spec ① §3.4) ----

    fn say(pc: &Pc, project: &str, no: u32, text: &str) {
        use crate::store::comments::{Line, Op, append, new_id};
        let line = Line {
            id: new_id(text.len() as u64),
            op: Op::Add,
            target: None,
            at: "2026-10-25T21:00:00+09:00".into(),
            author: "たろう".into(),
            text: Some(text.into()),
            files: None,
        };
        append(&Paths::new(&pc.data), project, no, &line).unwrap();
    }

    fn said(pc: &Pc, project: &str, no: u32) -> Vec<String> {
        crate::store::comments::read(&Paths::new(&pc.data), project, no)
            .unwrap()
            .into_iter()
            .map(|c| c.text)
            .collect()
    }

    #[tokio::test]
    async fn comment_reaches_the_other_pc() {
        let remote = backend();
        let (a, b) = two_pcs(&remote).await;
        say(&a, "仕事", 1, "見積もりを送った");
        let r = a.sync().await;
        assert_eq!(r.comments, ["仕事.1.jsonl"], "{r:?}");
        let r = b.sync().await;
        assert_eq!(r.comments, ["仕事.1.jsonl"], "{r:?}");
        assert_eq!(said(&b, "仕事", 1), ["見積もりを送った"]);
        assert!(idle(&a.sync().await) && idle(&b.sync().await));
    }

    #[tokio::test]
    async fn comments_on_both_pcs_are_merged() {
        let remote = backend();
        let (a, b) = two_pcs(&remote).await;
        say(&a, "仕事", 1, "A");
        say(&b, "仕事", 1, "BB");
        a.sync().await;
        b.sync().await;
        a.sync().await;
        assert_eq!(sorted(said(&a, "仕事", 1)), names(&["A", "BB"]));
        assert_eq!(sorted(said(&b, "仕事", 1)), names(&["A", "BB"]));
        assert!(b.events().iter().all(|e| !matches!(e, Event::Conflict(..))));
    }

    #[tokio::test]
    async fn deleted_comment_file_is_archived_remotely() {
        let remote = backend();
        let (a, b) = two_pcs(&remote).await;
        say(&a, "仕事", 1, "x");
        a.sync().await;
        b.sync().await;
        crate::store::comments::archive(&Paths::new(&a.data), "仕事", Some(1), dt(NOW)).unwrap();
        a.sync().await;
        assert_eq!(remote.list_comments().await.unwrap(), Some(Vec::new()));
        b.sync().await;
        assert!(said(&b, "仕事", 1).is_empty());
    }

    /// A `_comments` folder that is gone (not emptied: archiving leaves it) is not taken as every
    /// comment deleted; it is filled again from the other side.
    #[tokio::test]
    async fn a_wiped_local_comments_folder_is_filled_again() {
        let remote = backend();
        let (a, _b) = two_pcs(&remote).await;
        say(&a, "仕事", 1, "x");
        say(&a, "仕事", 2, "yy");
        a.sync().await;
        fs::remove_dir_all(a.data.join(crate::store::comments::DIR)).unwrap();
        let r = a.sync().await;
        assert_eq!(r.outcome, RunOutcome::Done, "{r:?}");
        assert_eq!(remote.list_comments().await.unwrap().unwrap().len(), 2);
        assert_eq!(said(&a, "仕事", 1), ["x"]);
        assert_eq!(said(&a, "仕事", 2), ["yy"]);
    }

    #[tokio::test]
    async fn a_wiped_remote_comments_folder_is_filled_again() {
        let remote = backend();
        let (a, b) = two_pcs(&remote).await;
        say(&a, "仕事", 1, "x");
        say(&a, "仕事", 2, "yy");
        a.sync().await;
        b.sync().await;
        remote.wipe_comments();
        let r = a.sync().await;
        assert_eq!(r.outcome, RunOutcome::Done, "{r:?}");
        assert_eq!(said(&a, "仕事", 1), ["x"]);
        assert_eq!(remote.list_comments().await.unwrap().unwrap().len(), 2);
        b.sync().await;
        assert_eq!(said(&b, "仕事", 2), ["yy"]);
    }

    // ---- the activity log (`_activity/`) ----

    fn log_line(id: &str) -> String {
        format!(r#"{{"id":"{id}","op":"done","at":"2026-10-25T21:00:00","device":"d"}}"#)
    }

    fn put_log(pc: &Pc, leaf: &str, lines: &[String]) {
        let dir = pc.data.join(crate::store::activity::ACTIVITY_DIR);
        fs::create_dir_all(&dir).unwrap();
        let mut text = lines.join("\n");
        text.push('\n');
        fs::write(dir.join(leaf), text).unwrap();
    }

    fn log_of(pc: &Pc, leaf: &str) -> Vec<String> {
        let path = pc
            .data
            .join(crate::store::activity::ACTIVITY_DIR)
            .join(leaf);
        fs::read_to_string(path)
            .unwrap()
            .lines()
            .map(str::to_string)
            .collect()
    }

    #[tokio::test]
    async fn activity_on_both_pcs_is_merged_without_duplicates() {
        let remote = backend();
        let (a, b) = two_pcs(&remote).await;
        put_log(&a, "dev-a.jsonl", &[log_line("a1")]);
        put_log(&a, "import.jsonl", &[log_line("i1"), log_line("i2")]);
        put_log(&b, "dev-b.jsonl", &[log_line("b1")]);
        put_log(&b, "import.jsonl", &[log_line("i2"), log_line("i3")]);
        let r = a.sync().await;
        assert_eq!(
            sorted(r.activity.clone()),
            names(&["dev-a.jsonl", "import.jsonl"]),
            "{r:?}"
        );
        b.sync().await;
        a.sync().await;
        let all = [log_line("i1"), log_line("i2"), log_line("i3")];
        for pc in [&a, &b] {
            assert_eq!(log_of(pc, "dev-a.jsonl"), [log_line("a1")]);
            assert_eq!(log_of(pc, "dev-b.jsonl"), [log_line("b1")]);
            assert_eq!(log_of(pc, "import.jsonl"), all);
        }
        assert!(b.events().iter().all(|e| !matches!(e, Event::Conflict(..))));
        assert!(idle(&a.sync().await) && idle(&b.sync().await));
    }

    /// A line of a later version (unknown `op`, unknown key) is merged as text and kept as written.
    #[tokio::test]
    async fn an_activity_line_of_a_later_version_survives_the_merge() {
        let remote = backend();
        let (a, b) = two_pcs(&remote).await;
        let future =
            r#"{"id":"f1","op":"pause","at":"2026-10-25T21:00:00","device":"d","zzz":{"k":[1,2]}}"#;
        put_log(&a, "import.jsonl", &[log_line("i1"), future.to_string()]);
        put_log(&b, "import.jsonl", &[log_line("i2")]);
        a.sync().await;
        b.sync().await;
        a.sync().await;
        for pc in [&a, &b] {
            let got = log_of(pc, "import.jsonl");
            assert_eq!(got.len(), 3, "{got:?}");
            assert!(got.iter().any(|l| l == future), "{got:?}");
        }
    }

    #[tokio::test]
    async fn a_wiped_remote_activity_folder_is_filled_again() {
        let remote = backend();
        let (a, b) = two_pcs(&remote).await;
        put_log(&a, "dev-a.jsonl", &[log_line("a1")]);
        put_log(&a, "import.jsonl", &[log_line("i1")]);
        a.sync().await;
        b.sync().await;
        remote.wipe_activity();
        let r = a.sync().await;
        assert_eq!(r.outcome, RunOutcome::Done, "{r:?}");
        assert_eq!(
            remote
                .list_log(LogFolder::Activity)
                .await
                .unwrap()
                .unwrap()
                .len(),
            2
        );
        assert_eq!(log_of(&a, "dev-a.jsonl"), [log_line("a1")]);
        assert!(remote.archived().is_empty());
        b.sync().await;
        assert_eq!(log_of(&b, "import.jsonl"), [log_line("i1")]);
    }

    #[tokio::test]
    async fn an_activity_file_missing_on_one_side_is_never_archived() {
        let remote = backend();
        let (a, _b) = two_pcs(&remote).await;
        put_log(&a, "dev-a.jsonl", &[log_line("a1")]);
        put_log(&a, "import.jsonl", &[log_line("i1")]);
        a.sync().await;
        // Gone locally: copied down again.
        let path = a.data.join("_activity/dev-a.jsonl");
        fs::remove_file(&path).unwrap();
        let r = a.sync().await;
        assert_eq!(r.activity, ["dev-a.jsonl"], "{r:?}");
        assert_eq!(log_of(&a, "dev-a.jsonl"), [log_line("a1")]);
        // Gone on the target (the folder stays, so it is not a wipe): copied up again.
        remote.empty_activity();
        let r = a.sync().await;
        assert_eq!(
            sorted(r.activity.clone()),
            names(&["dev-a.jsonl", "import.jsonl"]),
            "{r:?}"
        );
        assert_eq!(
            remote
                .list_log(LogFolder::Activity)
                .await
                .unwrap()
                .unwrap()
                .len(),
            2
        );
        assert!(remote.archived().is_empty(), "{:?}", remote.archived());
        assert!(a.data.join("_activity/import.jsonl").is_file());
    }

    // ---- the summaries (`_metrics/`) ----

    fn put_metric(pc: &Pc, leaf: &str, lines: &[String]) {
        let dir = pc.data.join(crate::store::metrics::METRICS_DIR);
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join(leaf),
            lines.iter().map(|l| format!("{l}\n")).collect::<String>(),
        )
        .unwrap();
    }

    fn metric_of(pc: &Pc, leaf: &str) -> Vec<String> {
        let path = pc.data.join(crate::store::metrics::METRICS_DIR).join(leaf);
        fs::read_to_string(path)
            .unwrap()
            .lines()
            .map(str::to_string)
            .collect()
    }

    fn metric_line(date: &str) -> String {
        format!(
            r#"{{"id":"{date}@2026-12-16T08:00:00","date":"{date}","readAt":"2026-12-16T08:00:00","device":"dev-a"}}"#
        )
    }

    #[tokio::test]
    async fn a_metrics_file_is_synced_like_the_log_and_never_archived() {
        let remote = backend();
        let (a, b) = two_pcs(&remote).await;
        put_metric(&a, "health.dev-a.jsonl", &[metric_line("2026-12-15")]);
        let r = a.sync().await;
        assert_eq!(r.metrics, ["health.dev-a.jsonl"], "{r:?}");
        assert!(r.activity.is_empty(), "{r:?}");
        b.sync().await;
        assert_eq!(
            metric_of(&b, "health.dev-a.jsonl"),
            [metric_line("2026-12-15")]
        );
        assert!(b.events().iter().any(
            |e| matches!(e, Event::MetricsChanged(f) if f == &["health.dev-a.jsonl".to_string()])
        ));
        // Gone on the target: copied up again, never archived.
        remote.empty_metrics();
        let r = a.sync().await;
        assert_eq!(r.metrics, ["health.dev-a.jsonl"], "{r:?}");
        assert!(remote.archived().is_empty(), "{:?}", remote.archived());
        // Gone locally: copied down again.
        fs::remove_file(a.data.join("_metrics/health.dev-a.jsonl")).unwrap();
        a.sync().await;
        assert_eq!(
            metric_of(&a, "health.dev-a.jsonl"),
            [metric_line("2026-12-15")]
        );
        assert!(idle(&a.sync().await) && idle(&b.sync().await));
    }

    #[tokio::test]
    async fn a_wiped_remote_metrics_folder_is_filled_again() {
        let remote = backend();
        let (a, _b) = two_pcs(&remote).await;
        put_metric(&a, "health.dev-a.jsonl", &[metric_line("2026-12-15")]);
        a.sync().await;
        remote.wipe_metrics();
        let r = a.sync().await;
        assert_eq!(r.outcome, RunOutcome::Done, "{r:?}");
        assert_eq!(
            remote
                .list_log(LogFolder::Metrics)
                .await
                .unwrap()
                .unwrap()
                .len(),
            1
        );
    }

    // ---- the daily report (`_journal/`) ----

    fn journal_line() -> String {
        r#"{"id":"2026-12-21@x","date":"2026-12-21","device":"dev-a","learned":"a","at":{"learned":"2026-12-21T21:00:00+09:00"}}"#.to_string()
    }

    fn put_journal(pc: &Pc, leaf: &str, lines: &[String]) {
        let dir = pc.data.join(crate::store::journal::JOURNAL_DIR);
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join(leaf),
            lines.iter().map(|l| format!("{l}\n")).collect::<String>(),
        )
        .unwrap();
    }

    fn journal_of(pc: &Pc, leaf: &str) -> Vec<String> {
        let path = pc.data.join(crate::store::journal::JOURNAL_DIR).join(leaf);
        fs::read_to_string(path)
            .unwrap()
            .lines()
            .map(str::to_string)
            .collect()
    }

    #[tokio::test]
    async fn a_journal_file_is_synced_like_the_log_and_never_archived() {
        let remote = backend();
        let (a, b) = two_pcs(&remote).await;
        put_journal(&a, "dev-a.jsonl", &[journal_line()]);
        let r = a.sync().await;
        assert_eq!(r.journal, ["dev-a.jsonl"], "{r:?}");
        assert!(r.activity.is_empty() && r.metrics.is_empty(), "{r:?}");
        b.sync().await;
        assert_eq!(journal_of(&b, "dev-a.jsonl"), [journal_line()]);
        assert!(
            b.events().iter().any(
                |e| matches!(e, Event::JournalChanged(f) if f == &["dev-a.jsonl".to_string()])
            )
        );
        // Gone on the target: copied up again, never archived.
        remote.empty_journal();
        let r = a.sync().await;
        assert_eq!(r.journal, ["dev-a.jsonl"], "{r:?}");
        assert!(remote.archived().is_empty(), "{:?}", remote.archived());
        // Gone locally: copied down again.
        fs::remove_file(a.data.join("_journal/dev-a.jsonl")).unwrap();
        a.sync().await;
        assert_eq!(journal_of(&a, "dev-a.jsonl"), [journal_line()]);
        assert!(idle(&a.sync().await) && idle(&b.sync().await));
    }

    /// A journal line id changes on every save (`date@newest-at`): the device that only reads the
    /// file takes the new copy as it is, never merging its old line back in.
    #[tokio::test]
    async fn a_rewritten_journal_file_replaces_the_old_copy() {
        let at = |s: &str| {
            format!(
                r#"{{"id":"2026-12-21@{s}","date":"2026-12-21","device":"dev-a","learned":"{s}","at":{{"learned":"2026-12-21T21:00:00+09:00"}}}}"#
            )
        };
        let remote = backend();
        let (a, b) = two_pcs(&remote).await;
        put_journal(&a, "dev-a.jsonl", &[at("1")]);
        a.sync().await;
        b.sync().await;
        assert_eq!(journal_of(&b, "dev-a.jsonl"), [at("1")]);
        put_journal(&a, "dev-a.jsonl", &[at("2")]);
        a.sync().await;
        b.sync().await;
        a.sync().await;
        b.sync().await;
        assert!(idle(&a.sync().await) && idle(&b.sync().await));
        assert_eq!(journal_of(&a, "dev-a.jsonl"), [at("2")]);
        assert_eq!(journal_of(&b, "dev-a.jsonl"), [at("2")]);
    }

    #[tokio::test]
    async fn a_wiped_remote_journal_folder_is_filled_again() {
        let remote = backend();
        let (a, _b) = two_pcs(&remote).await;
        put_journal(&a, "dev-a.jsonl", &[journal_line()]);
        a.sync().await;
        remote.wipe_journal();
        let r = a.sync().await;
        assert_eq!(r.outcome, RunOutcome::Done, "{r:?}");
        assert_eq!(
            remote
                .list_log(LogFolder::Journal)
                .await
                .unwrap()
                .unwrap()
                .len(),
            1
        );
    }

    #[tokio::test]
    async fn remote_check_sees_a_new_comment() {
        let remote = backend();
        let (a, b) = two_pcs(&remote).await;
        settled(&a).await;
        a.engine.check_remote().await;
        settled(&a).await;
        assert_eq!(a.engine.check_remote().await, CheckOutcome::Unchanged);
        say(&b, "仕事", 1, "x");
        b.sync().await;
        assert_eq!(a.engine.check_remote().await, CheckOutcome::Changed);
    }

    // ---- project documents (_docs) ----

    fn at(s: &str) -> chrono::DateTime<chrono::FixedOffset> {
        chrono::DateTime::parse_from_rfc3339(s).unwrap()
    }

    fn doc_ids(pc: &Pc, project: &str) -> Vec<String> {
        let mut ids: Vec<String> = crate::store::docs::list(&Paths::new(&pc.data), project)
            .unwrap()
            .into_iter()
            .map(|d| d.id)
            .collect();
        ids.sort();
        ids
    }

    fn doc_body(pc: &Pc, project: &str, id: &str) -> String {
        crate::store::docs::read(&Paths::new(&pc.data), project, id)
            .unwrap()
            .body
    }

    fn save_doc(pc: &Pc, project: &str, id: &str, body: &str, when: &str) {
        let paths = Paths::new(&pc.data);
        let base = crate::store::docs::read(&paths, project, id)
            .unwrap()
            .updated;
        let edit = crate::store::docs::Edit {
            body: Some(body.into()),
            ..Default::default()
        };
        let now = at(when);
        crate::store::docs::save(
            &paths,
            project,
            id,
            &base,
            edit,
            "たろう",
            now,
            now.timestamp_millis() as u64,
        )
        .unwrap();
    }

    fn new_doc(pc: &Pc, project: &str, title: &str, body: &str, when: &str) -> String {
        let now = at(when);
        crate::store::docs::create(
            &Paths::new(&pc.data),
            project,
            None,
            title,
            body,
            "たろう",
            now,
            now.timestamp_millis() as u64,
        )
        .unwrap()
        .id
    }

    #[tokio::test]
    async fn a_document_changed_on_both_sides_keeps_both() {
        let remote = backend();
        let (a, b) = two_pcs(&remote).await;
        let id = new_doc(&a, "仕事", "議事録", "元", "2026-10-25T10:00:00+09:00");
        let r = a.sync().await;
        assert_eq!(r.docs.len(), 1, "{r:?}");
        b.sync().await;
        assert_eq!(doc_body(&b, "仕事", &id), "元");
        save_doc(&a, "仕事", &id, "A の変更", "2026-10-25T10:30:00+09:00");
        save_doc(&b, "仕事", &id, "B の変更", "2026-10-25T10:40:00+09:00");
        a.sync().await;
        let r = b.sync().await;
        assert!(
            r.rerun,
            "the conflict copy is uploaded by the next run: {r:?}"
        );
        assert!(r.failed.is_empty(), "{r:?}");
        // B's edit is newer, so it keeps the name; A's becomes a second document.
        let ids = doc_ids(&b, "仕事");
        assert_eq!(ids.len(), 2, "{ids:?}");
        assert_eq!(doc_body(&b, "仕事", &id), "B の変更");
        let copy = ids.iter().find(|i| **i != id).unwrap().clone();
        assert_eq!(doc_body(&b, "仕事", &copy), "A の変更");
        let title = crate::store::docs::read(&Paths::new(&b.data), "仕事", &copy)
            .unwrap()
            .title;
        assert!(title.starts_with("議事録 (競合 "), "{title}");
        // The copy goes up with the next run, and A gets both.
        let r = b.sync().await;
        assert!(!r.rerun, "no endless reruns: {r:?}");
        assert_eq!(r.docs.len(), 1, "{r:?}");
        a.sync().await;
        assert_eq!(doc_ids(&a, "仕事"), ids);
        assert_eq!(doc_body(&a, "仕事", &id), "B の変更");
        assert_eq!(doc_body(&a, "仕事", &copy), "A の変更");
        assert!(idle(&a.sync().await) && idle(&b.sync().await));
        assert_eq!(remote.list_docs().await.unwrap().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn a_document_changed_on_both_sides_keeps_the_newer_one_whichever_side_it_is_on() {
        let remote = backend();
        let (a, b) = two_pcs(&remote).await;
        let id = new_doc(&a, "仕事", "議事録", "元", "2026-10-25T10:00:00+09:00");
        a.sync().await;
        b.sync().await;
        save_doc(&a, "仕事", &id, "A の変更", "2026-10-25T10:50:00+09:00");
        save_doc(&b, "仕事", &id, "B の変更", "2026-10-25T10:40:00+09:00");
        a.sync().await;
        b.sync().await;
        // A is newer: B takes A's text under the same name and keeps its own as a copy.
        assert_eq!(doc_body(&b, "仕事", &id), "A の変更");
        let ids = doc_ids(&b, "仕事");
        assert_eq!(ids.len(), 2);
        let copy = ids.iter().find(|i| **i != id).unwrap();
        assert_eq!(doc_body(&b, "仕事", copy), "B の変更");
        // The remote holds the winner under the original name.
        let listed = remote.list_docs().await.unwrap().unwrap();
        let remote_name = crate::store::docs::file_name("仕事", &id);
        let f = listed.iter().find(|f| f.name == remote_name).unwrap();
        let bytes = remote.download(f).await.unwrap();
        assert!(String::from_utf8_lossy(&bytes).contains("A の変更"));
    }

    #[tokio::test]
    async fn a_document_changed_on_one_side_is_copied() {
        let remote = backend();
        let (a, b) = two_pcs(&remote).await;
        let id = new_doc(&a, "仕事", "議事録", "元", "2026-10-25T10:00:00+09:00");
        a.sync().await;
        let r = b.sync().await;
        assert_eq!(r.docs.len(), 1, "{r:?}");
        assert_eq!(doc_body(&b, "仕事", &id), "元");
        save_doc(&a, "仕事", &id, "A の変更", "2026-10-25T10:30:00+09:00");
        a.sync().await;
        b.sync().await;
        assert_eq!(doc_body(&b, "仕事", &id), "A の変更");
        assert_eq!(doc_ids(&b, "仕事"), std::slice::from_ref(&id));
        assert!(idle(&a.sync().await) && idle(&b.sync().await));
        // Archiving on one side is passed on, the file is moved, not deleted. Another document
        // stays, so `_docs` is not emptied (an emptied folder is read as wiped).
        let other = new_doc(&a, "仕事", "メモ", "残る", "2026-10-25T11:00:00+09:00");
        a.sync().await;
        b.sync().await;
        crate::store::docs::archive(&Paths::new(&a.data), "仕事", Some(&id), dt(NOW)).unwrap();
        a.sync().await;
        let listed = remote.list_docs().await.unwrap().unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(
            listed[0].name,
            crate::store::docs::file_name("仕事", &other)
        );
        assert_eq!(remote.archived().len(), 1);
        assert!(remote.archived()[0].0.ends_with(".md"));
        b.sync().await;
        assert_eq!(doc_ids(&b, "仕事"), std::slice::from_ref(&other));
        // B's copy is in B's `archive/`, with its text.
        let stem = format!("仕事.{id} (");
        let archived: Vec<std::path::PathBuf> = fs::read_dir(Paths::new(&b.data).archive_dir())
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with(&stem) && n.ends_with(".md"))
            })
            .collect();
        assert_eq!(archived.len(), 1, "{archived:?}");
        assert!(
            fs::read_to_string(&archived[0])
                .unwrap()
                .contains("A の変更")
        );
    }

    #[tokio::test]
    async fn a_failing_upload_after_a_document_conflict_makes_one_copy_only() {
        let remote = backend();
        let (a, b) = two_pcs(&remote).await;
        let id = new_doc(&a, "仕事", "議事録", "元", "2026-10-25T10:00:00+09:00");
        a.sync().await;
        b.sync().await;
        save_doc(&a, "仕事", &id, "A の変更", "2026-10-25T10:30:00+09:00");
        save_doc(&b, "仕事", &id, "B の変更", "2026-10-25T10:40:00+09:00");
        a.sync().await;
        // B's edit is newer, so B uploads it after making the copy; the upload keeps failing.
        let name = crate::store::docs::file_name("仕事", &id);
        remote.fail_doc_upload(&name, Failure::Full);
        let r = b.sync().await;
        assert!(r.failed.iter().any(|(n, _)| *n == name), "{r:?}");
        let r = b.sync().await;
        assert!(r.failed.iter().any(|(n, _)| *n == name), "{r:?}");
        let ids = doc_ids(&b, "仕事");
        assert_eq!(ids.len(), 2, "one conflict copy, not one per run: {ids:?}");
        assert_eq!(doc_body(&b, "仕事", &id), "B の変更");
        let copy = ids.iter().find(|i| **i != id).unwrap().clone();
        assert_eq!(doc_body(&b, "仕事", &copy), "A の変更");
        // The failure clears: both sides end with the two documents.
        remote.clear_failures();
        let r = b.sync().await;
        assert!(r.failed.is_empty(), "{r:?}");
        b.sync().await;
        a.sync().await;
        assert_eq!(doc_ids(&b, "仕事"), ids);
        assert_eq!(doc_ids(&a, "仕事"), ids);
        assert_eq!(doc_body(&a, "仕事", &id), "B の変更");
        assert_eq!(doc_body(&a, "仕事", &copy), "A の変更");
        assert!(idle(&a.sync().await) && idle(&b.sync().await));
        assert_eq!(remote.list_docs().await.unwrap().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn an_emptied_remote_docs_folder_is_not_read_as_every_document_archived() {
        let remote = backend();
        let (a, b) = two_pcs(&remote).await;
        let id = new_doc(&a, "仕事", "議事録", "本文", "2026-10-25T10:00:00+09:00");
        let other = new_doc(
            &a,
            "仕事",
            "メモ",
            "メモの本文",
            "2026-10-25T10:05:00+09:00",
        );
        a.sync().await;
        b.sync().await;
        // The files are deleted by hand; the folder stays.
        remote.empty_docs();
        assert_eq!(remote.list_docs().await.unwrap(), Some(Vec::new()));
        let r = a.sync().await;
        assert_eq!(r.outcome, RunOutcome::Done, "{r:?}");
        assert!(r.failed.is_empty(), "{r:?}");
        let mut both = vec![id.clone(), other.clone()];
        both.sort();
        assert_eq!(doc_ids(&a, "仕事"), both);
        assert_eq!(doc_body(&a, "仕事", &id), "本文");
        assert!(
            !Paths::new(&a.data).archive_dir().exists()
                || fs::read_dir(Paths::new(&a.data).archive_dir())
                    .unwrap()
                    .all(|e| !e.unwrap().file_name().to_string_lossy().ends_with(".md"))
        );
        assert_eq!(remote.list_docs().await.unwrap().unwrap().len(), 2);
        assert!(remote.archived().is_empty());
        b.sync().await;
        assert_eq!(doc_ids(&b, "仕事"), both);
        assert_eq!(doc_body(&b, "仕事", &other), "メモの本文");
    }

    #[tokio::test]
    async fn an_old_target_without_docs_folder_is_not_read_as_deleted() {
        let remote = backend();
        let (a, _b) = two_pcs(&remote).await;
        let id = new_doc(&a, "仕事", "議事録", "本文", "2026-10-25T10:00:00+09:00");
        assert_eq!(remote.list_docs().await.unwrap(), None);
        let r = a.sync().await;
        assert_eq!(r.outcome, RunOutcome::Done, "{r:?}");
        assert_eq!(doc_ids(&a, "仕事"), std::slice::from_ref(&id));
        assert_eq!(doc_body(&a, "仕事", &id), "本文");
        let listed = remote.list_docs().await.unwrap().unwrap();
        assert_eq!(listed.len(), 1);
        assert!(r.archived_local.is_empty() && r.failed.is_empty(), "{r:?}");
    }

    #[tokio::test]
    async fn a_wiped_remote_docs_folder_is_filled_again() {
        let remote = backend();
        let (a, b) = two_pcs(&remote).await;
        let id = new_doc(&a, "仕事", "議事録", "本文", "2026-10-25T10:00:00+09:00");
        a.sync().await;
        b.sync().await;
        remote.wipe_docs();
        let r = a.sync().await;
        assert_eq!(r.outcome, RunOutcome::Done, "{r:?}");
        assert_eq!(doc_body(&a, "仕事", &id), "本文");
        assert_eq!(remote.list_docs().await.unwrap().unwrap().len(), 1);
        b.sync().await;
        assert_eq!(doc_body(&b, "仕事", &id), "本文");
    }

    #[tokio::test]
    async fn a_wiped_local_docs_folder_is_filled_again() {
        let remote = backend();
        let (a, _b) = two_pcs(&remote).await;
        let id = new_doc(&a, "仕事", "議事録", "本文", "2026-10-25T10:00:00+09:00");
        a.sync().await;
        fs::remove_dir_all(a.data.join(crate::store::docs::DIR)).unwrap();
        let r = a.sync().await;
        assert_eq!(r.outcome, RunOutcome::Done, "{r:?}");
        assert_eq!(doc_body(&a, "仕事", &id), "本文");
        assert_eq!(remote.list_docs().await.unwrap().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn remote_check_sees_a_new_document() {
        let remote = backend();
        let (a, b) = two_pcs(&remote).await;
        settled(&a).await;
        a.engine.check_remote().await;
        settled(&a).await;
        assert_eq!(a.engine.check_remote().await, CheckOutcome::Unchanged);
        new_doc(&b, "仕事", "議事録", "本文", "2026-10-25T10:00:00+09:00");
        b.sync().await;
        assert_eq!(a.engine.check_remote().await, CheckOutcome::Changed);
    }

    // ---- attachments (spec attachments §7) ----

    /// Stores `bytes` as a blob on `pc` and returns its file name.
    fn attach(pc: &Pc, bytes: &[u8], name: &str) -> String {
        let info =
            crate::store::attachments::add(&Paths::new(&pc.data), bytes, name, "", None).unwrap();
        crate::store::attachments::file_name(&info.hash, &info.ext)
    }

    fn blob(pc: &Pc, file: &str) -> Option<Vec<u8>> {
        fs::read(pc.data.join(crate::store::attachments::DIR).join(file)).ok()
    }

    #[tokio::test]
    async fn a_blob_is_copied_to_the_other_side_and_back() {
        let remote = backend();
        let (a, b) = two_pcs(&remote).await;
        let from_a = attach(&a, b"from a", "a.png");
        let r = a.sync().await;
        assert_eq!(r.attachments, [from_a.clone()], "{r:?}");
        assert_eq!(remote.attachment(&from_a).unwrap(), b"from a");
        let from_b = attach(&b, b"from b", "b.pdf");
        let r = b.sync().await;
        assert_eq!(
            sorted(r.attachments.clone()),
            sorted(vec![from_a.clone(), from_b.clone()])
        );
        assert_eq!(blob(&b, &from_a).unwrap(), b"from a");
        a.sync().await;
        assert_eq!(blob(&a, &from_b).unwrap(), b"from b");
        assert!(idle(&a.sync().await) && idle(&b.sync().await));
    }

    #[tokio::test]
    async fn a_deleted_blob_is_not_passed_on() {
        let remote = backend();
        let (a, b) = two_pcs(&remote).await;
        let f = attach(&a, b"x", "a.png");
        a.sync().await;
        b.sync().await;
        fs::remove_file(a.data.join(crate::store::attachments::DIR).join(&f)).unwrap();
        a.sync().await;
        assert_eq!(blob(&b, &f).unwrap(), b"x");
        assert_eq!(blob(&a, &f).unwrap(), b"x", "it comes back from the target");
        assert!(remote.attachment(&f).is_some());
    }

    #[tokio::test]
    async fn a_blob_that_does_not_match_its_name_is_refused() {
        let remote = backend();
        let (_a, b) = two_pcs(&remote).await;
        let name = format!("{}.png", sha256_hex(b"right"));
        remote.put_attachment(&name, b"wrong");
        let r = b.sync().await;
        assert!(r.failed.iter().any(|(n, _)| *n == name), "{r:?}");
        assert!(r.attachments.is_empty());
        assert!(blob(&b, &name).is_none());
        let left: Vec<_> = fs::read_dir(b.data.join(crate::store::attachments::DIR))
            .map(|d| d.flatten().collect())
            .unwrap_or_default();
        assert!(left.is_empty(), "no temporary file either");
    }

    #[tokio::test]
    async fn a_remote_name_that_is_not_a_blob_name_is_left_alone() {
        let remote = backend();
        let (_a, b) = two_pcs(&remote).await;
        let content = b"evil";
        let name = format!("{}.x/../../escape", sha256_hex(content));
        remote.put_attachment(&name, content);
        remote.put_attachment("notes.txt", b"n");
        let r = b.sync().await;
        assert!(r.attachments.is_empty() && r.failed.is_empty(), "{r:?}");
        assert!(!b.data.join("escape").exists());
        assert!(!b.data.join(crate::store::attachments::DIR).exists());
    }

    #[tokio::test]
    async fn a_corrupt_local_blob_is_not_uploaded() {
        let remote = backend();
        let (a, _b) = two_pcs(&remote).await;
        let dir = a.data.join(crate::store::attachments::DIR);
        fs::create_dir_all(&dir).unwrap();
        let name = format!("{}.png", sha256_hex(b"right"));
        fs::write(dir.join(&name), b"wrong").unwrap();
        let r = a.sync().await;
        assert!(r.failed.iter().any(|(n, _)| *n == name), "{r:?}");
        assert!(remote.attachment_names().is_empty());
    }

    /// Records what the run sends, in order.
    struct Logged {
        inner: Arc<MemoryBackend>,
        log: std::sync::Mutex<Vec<&'static str>>,
        fail_blobs: bool,
    }

    impl StorageBackend for Logged {
        fn list(&self) -> BoxFut<'_, Vec<RemoteFile>> {
            self.inner.list()
        }
        fn download<'a>(&'a self, file: &'a RemoteFile) -> BoxFut<'a, Vec<u8>> {
            self.inner.download(file)
        }
        fn upload<'a>(
            &'a self,
            name: &'a str,
            existing: Option<&'a RemoteFile>,
            bytes: Vec<u8>,
        ) -> BoxFut<'a, RemoteFile> {
            self.inner.upload(name, existing, bytes)
        }
        fn move_to_archive<'a>(&'a self, file: &'a RemoteFile) -> BoxFut<'a, ()> {
            self.inner.move_to_archive(file)
        }
        fn list_comments(&self) -> BoxFut<'_, Option<Vec<RemoteFile>>> {
            self.inner.list_comments()
        }
        fn upload_comment<'a>(
            &'a self,
            name: &'a str,
            existing: Option<&'a RemoteFile>,
            bytes: Vec<u8>,
        ) -> BoxFut<'a, RemoteFile> {
            self.log.lock().unwrap().push("comment");
            self.inner.upload_comment(name, existing, bytes)
        }
        fn list_attachments(&self) -> BoxFut<'_, Vec<RemoteFile>> {
            self.inner.list_attachments()
        }
        fn upload_attachment<'a>(
            &'a self,
            name: &'a str,
            bytes: Vec<u8>,
        ) -> BoxFut<'a, RemoteFile> {
            self.log.lock().unwrap().push("blob");
            if self.fail_blobs {
                // A write that broke half way: nothing is left on the target.
                return Box::pin(async { Err(BackendError::Other("broken".into())) });
            }
            self.inner.upload_attachment(name, bytes)
        }
    }

    fn logged(remote: &Arc<MemoryBackend>, fail_blobs: bool) -> Arc<Logged> {
        Arc::new(Logged {
            inner: remote.clone(),
            log: Default::default(),
            fail_blobs,
        })
    }

    #[tokio::test]
    async fn blobs_go_before_the_records_that_name_them() {
        let remote = backend();
        let l = logged(&remote, false);
        let a = Pc::with_backend(l.clone(), None);
        a.add(INBOX, "牛乳を買う");
        say(&a, INBOX, 1, "x");
        attach(&a, b"p", "a.png");
        attach(&a, b"q", "b.png");
        a.sync().await;
        assert_eq!(*l.log.lock().unwrap(), ["blob", "blob", "comment"]);
    }

    #[tokio::test]
    async fn a_failed_blob_is_reported_leaves_nothing_and_is_tried_again() {
        let remote = backend();
        let a = Pc::with_backend(logged(&remote, true), None);
        a.add(INBOX, "牛乳を買う");
        let f = attach(&a, b"p", "a.png");
        let r = a.sync().await;
        assert!(r.failed.iter().any(|(n, _)| *n == f), "{r:?}");
        assert!(remote.attachment_names().is_empty());
        // Next run, the target working again: it goes.
        a.engine
            .set_backend(Some(remote.clone()), BackendKind::Nas, ROOT);
        let r = a.sync().await;
        assert!(r.failed.is_empty(), "{r:?}");
        assert_eq!(remote.attachment_names(), [f]);
    }

    #[tokio::test]
    async fn remote_check_sees_a_new_blob() {
        let remote = backend();
        let (a, b) = two_pcs(&remote).await;
        settled(&a).await;
        a.engine.check_remote().await;
        settled(&a).await;
        assert_eq!(a.engine.check_remote().await, CheckOutcome::Unchanged);
        attach(&b, b"x", "a.png");
        b.sync().await;
        assert_eq!(a.engine.check_remote().await, CheckOutcome::Changed);
    }

    #[test]
    fn the_fingerprint_covers_blobs_and_not_strangers() {
        let f = |name: &str, v: &str| RemoteFile {
            id: name.into(),
            name: name.into(),
            version: v.into(),
            modified: dt(NOW),
            size: 1,
        };
        let blob = format!("{ATTACHMENT_KEY_PREFIX}{}.png", "a".repeat(64));
        let base = remote_fingerprint(&[]);
        let with = remote_fingerprint(&[f(&blob, "v1")]);
        assert_ne!(base, with);
        assert_ne!(with, remote_fingerprint(&[f(&blob, "v2")]));
        assert_eq!(
            base,
            remote_fingerprint(&[f("_attachments/x.png.part-1", "v")])
        );
    }

    /// A backend whose next comment download (or upload) first appends a comment on this PC: the
    /// app writing one while the run is between reading the file and writing the new copy.
    struct AppendDuringDownload {
        inner: Arc<MemoryBackend>,
        on_download: Mutex<Option<(PathBuf, &'static str)>>,
        on_upload: Mutex<Option<(PathBuf, &'static str)>>,
    }

    /// Appends the pending comment (to 仕事 No. 1 in that data folder), once.
    fn append_now(pending: &Mutex<Option<(PathBuf, &'static str)>>) {
        if let Some((data, text)) = pending.lock().unwrap().take() {
            let line = crate::store::comments::Line {
                id: crate::store::comments::new_id(text.len() as u64),
                op: crate::store::comments::Op::Add,
                target: None,
                at: "2026-10-25T21:00:00+09:00".into(),
                author: "たろう".into(),
                text: Some(text.into()),
                files: None,
            };
            crate::store::comments::append(&Paths::new(&data), "仕事", 1, &line).unwrap();
        }
    }

    impl StorageBackend for AppendDuringDownload {
        fn list(&self) -> BoxFut<'_, Vec<RemoteFile>> {
            self.inner.list()
        }
        fn download<'a>(&'a self, file: &'a RemoteFile) -> BoxFut<'a, Vec<u8>> {
            if file.name.ends_with(".jsonl") {
                append_now(&self.on_download);
            }
            self.inner.download(file)
        }
        fn upload<'a>(
            &'a self,
            name: &'a str,
            existing: Option<&'a RemoteFile>,
            bytes: Vec<u8>,
        ) -> BoxFut<'a, RemoteFile> {
            self.inner.upload(name, existing, bytes)
        }
        fn move_to_archive<'a>(&'a self, file: &'a RemoteFile) -> BoxFut<'a, ()> {
            self.inner.move_to_archive(file)
        }
        fn list_comments(&self) -> BoxFut<'_, Option<Vec<RemoteFile>>> {
            self.inner.list_comments()
        }
        fn upload_comment<'a>(
            &'a self,
            name: &'a str,
            existing: Option<&'a RemoteFile>,
            bytes: Vec<u8>,
        ) -> BoxFut<'a, RemoteFile> {
            append_now(&self.on_upload);
            self.inner.upload_comment(name, existing, bytes)
        }
        fn archive_comment<'a>(&'a self, file: &'a RemoteFile) -> BoxFut<'a, ()> {
            self.inner.archive_comment(file)
        }
    }

    async fn pc_appending_during_download(
        remote: &Arc<MemoryBackend>,
    ) -> (Pc, Pc, Arc<AppendDuringDownload>) {
        let (a, _) = two_pcs(remote).await;
        let wrapper = Arc::new(AppendDuringDownload {
            inner: remote.clone(),
            on_download: Mutex::new(None),
            on_upload: Mutex::new(None),
        });
        let b = Pc::with_backend(wrapper.clone(), None);
        assert_eq!(b.sync().await.outcome, RunOutcome::Done);
        (a, b, wrapper)
    }

    #[tokio::test]
    async fn comment_written_during_a_download_is_kept() {
        let remote = backend();
        let (a, b, wrapper) = pc_appending_during_download(&remote).await;
        say(&a, "仕事", 1, "A");
        a.sync().await;
        *wrapper.on_download.lock().unwrap() = Some((b.data.clone(), "BB"));
        b.sync().await;
        assert_eq!(sorted(said(&b, "仕事", 1)), names(&["A", "BB"]));
        b.sync().await;
        a.sync().await;
        assert_eq!(sorted(said(&a, "仕事", 1)), names(&["A", "BB"]));
    }

    #[tokio::test]
    async fn comment_written_during_a_merge_is_kept() {
        let remote = backend();
        let (a, b, wrapper) = pc_appending_during_download(&remote).await;
        say(&a, "仕事", 1, "A");
        say(&b, "仕事", 1, "BB");
        a.sync().await;
        *wrapper.on_upload.lock().unwrap() = Some((b.data.clone(), "CCC"));
        b.sync().await;
        assert_eq!(sorted(said(&b, "仕事", 1)), names(&["A", "BB", "CCC"]));
        b.sync().await;
        a.sync().await;
        assert_eq!(sorted(said(&a, "仕事", 1)), names(&["A", "BB", "CCC"]));
    }

    /// A target whose comments folder cannot be listed.
    struct CommentsUnlisted(Arc<MemoryBackend>);

    impl StorageBackend for CommentsUnlisted {
        fn list(&self) -> BoxFut<'_, Vec<RemoteFile>> {
            self.0.list()
        }
        fn download<'a>(&'a self, file: &'a RemoteFile) -> BoxFut<'a, Vec<u8>> {
            self.0.download(file)
        }
        fn upload<'a>(
            &'a self,
            name: &'a str,
            existing: Option<&'a RemoteFile>,
            bytes: Vec<u8>,
        ) -> BoxFut<'a, RemoteFile> {
            self.0.upload(name, existing, bytes)
        }
        fn move_to_archive<'a>(&'a self, file: &'a RemoteFile) -> BoxFut<'a, ()> {
            self.0.move_to_archive(file)
        }
        fn list_comments(&self) -> BoxFut<'_, Option<Vec<RemoteFile>>> {
            Box::pin(async { Err(BackendError::Other("壊れた一覧".into())) })
        }
    }

    /// The workbooks are still watched while the comments cannot be listed, and a run that
    /// leaves the comments out still settles the 30-second look.
    #[tokio::test]
    async fn remote_check_works_while_comments_cannot_be_listed() {
        let remote = backend();
        let (_a, b) = two_pcs(&remote).await;
        let c = Pc::with_backend(Arc::new(CommentsUnlisted(remote.clone())), None);
        settled(&c).await;
        c.engine.check_remote().await;
        settled(&c).await;
        assert_eq!(c.engine.check_remote().await, CheckOutcome::Unchanged);
        b.add("仕事", "見積もりを送る");
        b.sync().await;
        assert_eq!(c.engine.check_remote().await, CheckOutcome::Changed);
    }

    #[tokio::test]
    async fn renumbered_task_keeps_its_comments() {
        let remote = backend_at("2100-01-01T00:00:00");
        let (a, b) = two_pcs(&remote).await;
        a.add(INBOX, "Aの変更");
        say(&a, INBOX, 2, "Aのコメント");
        b.add(INBOX, "Bの変更");
        say(&b, INBOX, 2, "Bのコメント");
        a.sync().await;
        let r = b.sync().await;
        assert_eq!(r.merged, [INBOX_FILE], "{r:?}");
        // B's task (and its comment) moved to No. 3; No. 2 is A's task with A's comment.
        assert_eq!(said(&b, INBOX, 3), ["Bのコメント"]);
        assert_eq!(said(&b, INBOX, 2), ["Aのコメント"]);
        a.sync().await;
        assert_eq!(said(&a, INBOX, 3), ["Bのコメント"]);
        assert_eq!(said(&a, INBOX, 2), ["Aのコメント"]);
    }

    /// The comments of a project wait while its workbook waits: synced now they would attach to
    /// whatever task holds that No. before the merge renumbers it.
    #[tokio::test]
    async fn comments_wait_for_their_workbook() {
        let remote = backend_at("2100-01-01T00:00:00");
        let (a, b) = two_pcs(&remote).await;
        a.add(INBOX, "Aの変更");
        say(&a, INBOX, 2, "Aのコメント");
        b.add(INBOX, "Bの変更");
        say(&b, INBOX, 2, "Bのコメント");
        a.sync().await;
        b.host.saving.lock().unwrap().insert(INBOX.to_string());
        let r = b.sync().await;
        assert!(r.deferred.contains(&format!("{INBOX}.2.jsonl")), "{r:?}");
        assert_eq!(said(&b, INBOX, 2), ["Bのコメント"]);
        b.host.saving.lock().unwrap().clear();
        b.sync().await;
        assert_eq!(said(&b, INBOX, 3), ["Bのコメント"]);
        assert_eq!(said(&b, INBOX, 2), ["Aのコメント"]);
    }

    /// A rename reaches the other PC as an archive of the old project and a new one (a sync cannot
    /// tell a rename from a delete plus an add). A comment written there on the old project before
    /// it synced goes to that PC's `archive/` with the project: kept, not attached to the new name.
    #[tokio::test]
    async fn rename_then_comment_on_other_pc() {
        let remote = backend();
        let (a, b) = two_pcs(&remote).await;
        a.with(|s| {
            s.rename_project("仕事", "業務").unwrap();
            s.save("業務").unwrap();
            s.save_common().unwrap();
        });
        a.sync().await;
        say(&b, "仕事", 1, "Bのコメント");
        let r = b.sync().await;
        assert_eq!(r.outcome, RunOutcome::Done, "{r:?}");
        assert!(said(&b, "仕事", 1).is_empty());
        assert!(
            b.archive_names()
                .iter()
                .any(|n| n.starts_with("仕事.1 (") && n.ends_with(".jsonl")),
            "{:?}",
            b.archive_names()
        );
        assert!(
            remote
                .list_comments()
                .await
                .unwrap()
                .unwrap_or_default()
                .iter()
                .all(|f| !f.name.starts_with("仕事."))
        );
    }

    #[tokio::test]
    async fn two_pcs_round_trip() {
        let remote = backend();
        let (a, b) = two_pcs(&remote).await;
        for name in ["_PowerToDo.xlsx", INBOX_FILE, "仕事.xlsx"] {
            assert_eq!(
                sha256_hex(&b.file(name)),
                sha256_hex(&a.file(name)),
                "{name}"
            );
            assert_eq!(remote.get(name).unwrap(), a.file(name), "{name}");
        }
        assert_eq!(b.titles(INBOX), ["牛乳を買う"]);
        assert_eq!(b.titles("仕事"), ["資料を作る"]);
        assert!(b.with(|s| {
            s.summaries()
                .iter()
                .any(|p| p.name == "仕事" && p.load_error.is_none())
        }));

        b.add("仕事", "見積もりを送る");
        let r = b.sync().await;
        assert_eq!(r.uploaded, ["仕事.xlsx"]);
        let r = a.sync().await;
        assert_eq!(r.downloaded, ["仕事.xlsx"]);
        assert_eq!(a.titles("仕事"), ["資料を作る", "見積もりを送る"]);
        assert_eq!(a.file("仕事.xlsx"), b.file("仕事.xlsx"));
        assert!(a.events().contains(&Event::Reloaded(names(&["仕事"]))));
        let status = a.engine.status();
        assert_eq!(status.state, SyncPhase::Synced);
        assert_eq!(status.last_synced.as_deref(), Some(NOW));
        assert_eq!(status.pending, 0);
        // Both sides agree now.
        assert!(idle(&a.sync().await));
        assert!(idle(&b.sync().await));
    }

    fn conflict_events(pc: &Pc) -> Vec<String> {
        let copies: Vec<String> = pc
            .events()
            .iter()
            .filter_map(|e| match e {
                Event::Conflict(_, c) => Some(c.clone()),
                _ => None,
            })
            .collect();
        sorted(copies)
    }

    #[tokio::test]
    async fn first_sync_replaces_pristine_defaults_without_copies() {
        let remote = backend();
        let (a, b) = two_pcs(&remote).await;
        // B's fresh inbox and common workbook held nothing: the remote's came down, no copy.
        assert!(conflict_events(&b).is_empty());
        assert!(
            fs::read_dir(&b.data)
                .unwrap()
                .all(|e| { !e.unwrap().file_name().to_string_lossy().contains("競合") })
        );
        assert!(futures_names(&remote).iter().all(|n| !n.contains("競合")));
        assert_eq!(b.file(INBOX_FILE), a.file(INBOX_FILE));
        assert_eq!(b.file("_PowerToDo.xlsx"), a.file("_PowerToDo.xlsx"));
    }

    #[tokio::test]
    async fn first_sync_keeps_a_used_inbox_and_common_as_conflict_copies() {
        let remote = backend();
        let a = Pc::new(&remote);
        a.add(INBOX, "Aのタスク");
        a.sync().await;
        let b = Pc::new(&remote);
        // B was used before joining: a task in the inbox, a project in the common workbook.
        b.add(INBOX, "Bのタスク");
        b.create("Bの仕事");
        let r = b.sync().await;
        assert_eq!(r.outcome, RunOutcome::Done, "{r:?}");
        let copies = conflict_events(&b);
        assert_eq!(
            copies,
            names(&[
                "_PowerToDo (競合 2026-10-16 0930).xlsx",
                "受信トレイ (競合 2026-10-16 0930).xlsx"
            ])
        );
        for c in &copies {
            assert!(b.has(c));
            assert_eq!(remote.get(c).unwrap(), b.file(c));
        }
        assert_eq!(
            titles_in(&b.file("受信トレイ (競合 2026-10-16 0930).xlsx")),
            ["Bのタスク"]
        );
        assert_eq!(b.titles(INBOX), ["Aのタスク"]);
        // Conflict copies are not projects.
        assert!(b.with(|s| s.summaries().iter().all(|p| !p.name.contains("競合"))));
    }

    #[tokio::test]
    async fn two_pcs_conflict() {
        // The remote copy is the newer one (stamped far ahead).
        let remote = backend_at("2100-01-01T00:00:00");
        let (a, b) = two_pcs(&remote).await;
        a.add(INBOX, "Aの変更");
        b.add(INBOX, "Bの変更");
        assert_eq!(a.sync().await.uploaded, [INBOX_FILE]);
        // Without a base (e.g. the first conflict after updating the app) it is a conflict copy.
        b.engine.base().remove(INBOX_FILE);
        // A copy of that name is already there: the new one gets a number.
        fs::write(
            b.data.join("受信トレイ (競合 2026-10-16 0930).xlsx"),
            b"older copy",
        )
        .unwrap();
        let r = b.sync().await;
        let copy = "受信トレイ (競合 2026-10-16 0930-2).xlsx".to_string();
        assert_eq!(r.conflicts, [(INBOX_FILE.to_string(), copy.clone())]);
        assert_eq!(
            b.file("受信トレイ (競合 2026-10-16 0930).xlsx"),
            b"older copy"
        );
        assert!(
            b.events()
                .contains(&Event::Conflict(INBOX_FILE.into(), copy.clone()))
        );
        // The winner (A's) on both sides of B, the loser (B's) in the copy on both sides.
        assert_eq!(b.titles(INBOX), ["牛乳を買う", "Aの変更"]);
        assert_eq!(b.file(INBOX_FILE), remote.get(INBOX_FILE).unwrap());
        assert_eq!(titles_in(&b.file(&copy)), ["牛乳を買う", "Bの変更"]);
        assert_eq!(remote.get(&copy).unwrap(), b.file(&copy));
        assert!(!b.with(|s| s.changed_on_disk(INBOX)));
        // Nothing more to do; A does not fetch conflict copies.
        assert!(idle(&b.sync().await));
        assert!(idle(&a.sync().await));
        assert!(!a.has(&copy));
    }

    #[tokio::test]
    async fn conflict_with_the_newer_local_side_keeps_local() {
        // The remote copy is the older one.
        let remote = backend_at("2000-01-01T00:00:00");
        let (a, b) = two_pcs(&remote).await;
        a.add(INBOX, "Aの変更");
        b.add(INBOX, "Bの変更");
        a.sync().await;
        b.engine.base().remove(INBOX_FILE);
        let r = b.sync().await;
        let copy = "受信トレイ (競合 2026-10-16 0930).xlsx".to_string();
        assert_eq!(r.conflicts, [(INBOX_FILE.to_string(), copy.clone())]);
        // B's content stays and goes up; A's is the copy on both sides.
        assert_eq!(b.titles(INBOX), ["牛乳を買う", "Bの変更"]);
        assert_eq!(remote.get(INBOX_FILE).unwrap(), b.file(INBOX_FILE));
        assert_eq!(titles_in(&b.file(&copy)), ["牛乳を買う", "Aの変更"]);
        assert_eq!(remote.get(&copy).unwrap(), b.file(&copy));
        assert_eq!(a.sync().await.downloaded, [INBOX_FILE]);
        assert_eq!(a.titles(INBOX), ["牛乳を買う", "Bの変更"]);
    }

    #[tokio::test]
    async fn downloaded_file_is_not_an_external_change() {
        let remote = backend();
        let (a, b) = two_pcs(&remote).await;
        for key in ["仕事", INBOX, "_common"] {
            assert!(!b.with(|s| s.changed_on_disk(key)), "{key}");
        }
        a.add("仕事", "追加");
        a.sync().await;
        assert_eq!(b.sync().await.downloaded, ["仕事.xlsx"]);
        assert!(!b.with(|s| s.changed_on_disk("仕事")));
        assert!(b.with(|s| s.dirty_projects().is_empty() && !s.is_held("仕事")));
        assert_eq!(b.titles("仕事"), ["資料を作る", "追加"]);
    }

    #[tokio::test]
    async fn skips_dirty_held_and_saving() {
        let remote = backend();
        let a = Pc::new(&remote);
        for p in ["p0", "p1", "p2", "p3"] {
            a.create(p);
        }
        a.sync().await;
        let b = Pc::new(&remote);
        b.sync().await;
        for p in ["p0", "p1", "p2", "p3"] {
            b.add(p, "Bの変更");
        }
        assert_eq!(b.sync().await.uploaded.len(), 4);

        // p1 has unsaved edits, p2 changed on disk and waits for the user's choice, p3 is being
        // written. All of them changed remotely; p2 changed locally too.
        a.with(|s| s.add_task("p1", input("未保存")).unwrap());
        fs::write(a.data.join("p2.xlsx"), a.file("p0.xlsx")).unwrap();
        a.with(|s| s.hold("p2"));
        a.host.saving.lock().unwrap().insert("p3".into());
        let before: Vec<Vec<u8>> = ["p1", "p2", "p3"]
            .iter()
            .map(|p| a.file(&format!("{p}.xlsx")))
            .collect();
        let remote_before: Vec<Vec<u8>> = ["p1", "p2", "p3"]
            .iter()
            .map(|p| remote.get(&format!("{p}.xlsx")).unwrap())
            .collect();
        let records_before = a.records();

        let r = a.sync().await;
        assert_eq!(r.downloaded, ["p0.xlsx"]);
        assert!(r.uploaded.is_empty());
        assert_eq!(r.skipped, names(&["p1.xlsx", "p2.xlsx", "p3.xlsx"]));
        for (i, p) in ["p1", "p2", "p3"].iter().enumerate() {
            let name = format!("{p}.xlsx");
            assert_eq!(a.file(&name), before[i], "{name}");
            assert_eq!(remote.get(&name).unwrap(), remote_before[i], "{name}");
            assert_eq!(a.records().get(&name), records_before.get(&name), "{name}");
        }
        // The unsaved edit is still there.
        assert_eq!(a.titles("p1"), ["未保存"]);
        assert!(a.with(|s| s.dirty_projects()).contains(&"p1".to_string()));
        let status = a.engine.status();
        assert_eq!(status.state, SyncPhase::Synced);
        assert_eq!(status.pending, 3);
    }

    /// A backend that runs a hook once, when it is listed (after the local listing was taken).
    struct Hooked {
        inner: Arc<MemoryBackend>,
        on_list: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    }

    impl Hooked {
        fn new(inner: &Arc<MemoryBackend>) -> Arc<Hooked> {
            Arc::new(Hooked {
                inner: inner.clone(),
                on_list: Mutex::new(None),
            })
        }
        fn on_list(&self, f: impl FnOnce() + Send + 'static) {
            *self.on_list.lock().unwrap() = Some(Box::new(f));
        }
    }

    impl StorageBackend for Hooked {
        fn list(&self) -> BoxFut<'_, Vec<RemoteFile>> {
            let hook = self.on_list.lock().unwrap().take();
            if let Some(f) = hook {
                f();
            }
            self.inner.list()
        }
        fn download<'a>(&'a self, file: &'a RemoteFile) -> BoxFut<'a, Vec<u8>> {
            self.inner.download(file)
        }
        fn upload<'a>(
            &'a self,
            name: &'a str,
            existing: Option<&'a RemoteFile>,
            bytes: Vec<u8>,
        ) -> BoxFut<'a, RemoteFile> {
            self.inner.upload(name, existing, bytes)
        }
        fn move_to_archive<'a>(&'a self, file: &'a RemoteFile) -> BoxFut<'a, ()> {
            self.inner.move_to_archive(file)
        }
    }

    /// Every upload meets a concurrent change: `Precondition`, counted.
    struct AlwaysStale {
        inner: Arc<MemoryBackend>,
        uploads: std::sync::atomic::AtomicUsize,
    }

    impl StorageBackend for AlwaysStale {
        fn list(&self) -> BoxFut<'_, Vec<RemoteFile>> {
            self.inner.list()
        }
        fn download<'a>(&'a self, file: &'a RemoteFile) -> BoxFut<'a, Vec<u8>> {
            self.inner.download(file)
        }
        fn upload<'a>(
            &'a self,
            _name: &'a str,
            _existing: Option<&'a RemoteFile>,
            _bytes: Vec<u8>,
        ) -> BoxFut<'a, RemoteFile> {
            self.uploads
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Box::pin(async { Err(BackendError::Precondition) })
        }
        fn move_to_archive<'a>(&'a self, file: &'a RemoteFile) -> BoxFut<'a, ()> {
            self.inner.move_to_archive(file)
        }
    }

    #[test]
    fn network_retry_delay_follows_5_then_15_seconds_inside_the_window() {
        let t0 = Instant::now();
        assert_eq!(
            network_retry_delay(Some(t0), t0 + Duration::from_secs(3), 0),
            Some(Duration::from_secs(5))
        );
        assert_eq!(
            network_retry_delay(Some(t0), t0 + Duration::from_secs(10), 1),
            Some(Duration::from_secs(15))
        );
        assert_eq!(
            network_retry_delay(Some(t0), t0 + Duration::from_secs(10), 2),
            None
        );
    }

    #[test]
    fn network_retry_delay_is_none_outside_the_window_or_without_a_change() {
        let t0 = Instant::now();
        assert_eq!(
            network_retry_delay(Some(t0), t0 + Duration::from_secs(31), 0),
            None
        );
        assert_eq!(network_retry_delay(None, t0, 0), None);
    }

    /// Lists are counted; they fail offline while `offline` is set.
    struct Flaky {
        inner: Arc<MemoryBackend>,
        lists: std::sync::atomic::AtomicUsize,
        offline: std::sync::atomic::AtomicBool,
    }

    impl Flaky {
        fn new(inner: &Arc<MemoryBackend>) -> Arc<Flaky> {
            Arc::new(Flaky {
                inner: inner.clone(),
                lists: Default::default(),
                offline: std::sync::atomic::AtomicBool::new(true),
            })
        }
        fn lists(&self) -> usize {
            self.lists.load(std::sync::atomic::Ordering::SeqCst)
        }
    }

    impl StorageBackend for Flaky {
        fn list(&self) -> BoxFut<'_, Vec<RemoteFile>> {
            self.lists.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if self.offline.load(std::sync::atomic::Ordering::SeqCst) {
                return Box::pin(async { Err(BackendError::Offline("down".into())) });
            }
            self.inner.list()
        }
        fn download<'a>(&'a self, file: &'a RemoteFile) -> BoxFut<'a, Vec<u8>> {
            self.inner.download(file)
        }
        fn upload<'a>(
            &'a self,
            name: &'a str,
            existing: Option<&'a RemoteFile>,
            bytes: Vec<u8>,
        ) -> BoxFut<'a, RemoteFile> {
            self.inner.upload(name, existing, bytes)
        }
        fn move_to_archive<'a>(&'a self, file: &'a RemoteFile) -> BoxFut<'a, ()> {
            self.inner.move_to_archive(file)
        }
    }

    // ---- the look at the target every 30 s (resident sync spec 4) ----

    fn remote_file(name: &str, version: &str) -> RemoteFile {
        RemoteFile {
            id: format!("id-{name}"),
            name: name.into(),
            version: version.into(),
            modified: dt("2026-10-25T09:00:00"),
            size: 1,
        }
    }

    /// Syncs and drops the run that attaching the target asked for (`set_backend` requests
    /// one; `run_once` does not use it up), so the next look is not skipped for a wanted run.
    async fn settled(pc: &Pc) -> SyncReport {
        let r = pc.sync().await;
        pc.engine.take_due(Instant::now());
        r
    }

    #[test]
    fn remote_fingerprint_depends_on_names_and_versions_only() {
        let a = vec![
            remote_file("仕事.xlsx", "v1"),
            remote_file("_PowerToDo.xlsx", "v1"),
        ];
        let b = vec![
            remote_file("_PowerToDo.xlsx", "v1"),
            remote_file("仕事.xlsx", "v1"),
        ];
        assert_eq!(
            remote_fingerprint(&a),
            remote_fingerprint(&b),
            "order does not matter"
        );
        let c = vec![
            remote_file("仕事.xlsx", "v2"),
            remote_file("_PowerToDo.xlsx", "v1"),
        ];
        assert_ne!(remote_fingerprint(&a), remote_fingerprint(&c));
        let d = vec![
            remote_file("仕事.xlsx", "v1"),
            remote_file("_PowerToDo.xlsx", "v1"),
            remote_file("仕事 (競合 2026-10-25 0900).xlsx", "x"),
        ];
        assert_eq!(
            remote_fingerprint(&a),
            remote_fingerprint(&d),
            "conflict copies are not targets"
        );
        let mut e = a.clone();
        e[0].modified = dt("2026-10-25T10:00:00");
        e[0].id = "other".into();
        assert_eq!(
            remote_fingerprint(&a),
            remote_fingerprint(&e),
            "only names and versions count"
        );
    }

    #[tokio::test]
    async fn unchanged_remote_does_not_ask_for_a_run() {
        let remote = backend();
        let a = Pc::new(&remote);
        settled(&a).await;
        assert_eq!(a.engine.check_remote().await, CheckOutcome::Unchanged);
        assert_eq!(a.engine.next_due(), None);
    }

    #[tokio::test]
    async fn remote_change_asks_for_one_run() {
        let remote = backend();
        let a = Pc::new(&remote);
        let b = Pc::new(&remote);
        settled(&a).await;
        settled(&b).await;
        // b's first run may or may not have changed the target (same initial files): settle.
        a.engine.check_remote().await;
        settled(&a).await;
        b.create("仕事");
        b.add("仕事", "牛乳");
        assert_eq!(b.sync().await.outcome, RunOutcome::Done);
        assert_eq!(a.engine.check_remote().await, CheckOutcome::Changed);
        assert!(a.engine.next_due().is_some(), "a run was asked for");
        // Asked once: the next look sees the same listing.
        a.engine.take_due(Instant::now());
        assert_eq!(a.engine.check_remote().await, CheckOutcome::Unchanged);
    }

    #[tokio::test]
    async fn own_upload_is_not_a_remote_change() {
        let remote = backend();
        let a = Pc::new(&remote);
        settled(&a).await;
        a.create("仕事");
        a.add("仕事", "牛乳");
        let r = settled(&a).await;
        assert_eq!(r.outcome, RunOutcome::Done);
        assert!(!r.uploaded.is_empty(), "{r:?}");
        assert_eq!(a.engine.check_remote().await, CheckOutcome::Unchanged);
        assert_eq!(a.engine.next_due(), None);
    }

    #[tokio::test]
    async fn own_merged_upload_is_not_a_remote_change() {
        let remote = backend_at("2100-01-01T00:00:00");
        let (a, b) = two_pcs(&remote).await;
        a.add(INBOX, "Aの変更");
        b.add(INBOX, "Bの変更");
        a.sync().await;
        let r = settled(&b).await;
        assert_eq!(r.merged, [INBOX_FILE], "{r:?}");
        assert_eq!(b.engine.check_remote().await, CheckOutcome::Unchanged);
    }

    #[tokio::test]
    async fn auth_failure_on_check_stops_checking() {
        let remote = backend();
        let a = Pc::new(&remote);
        settled(&a).await;
        remote.fail_list(Failure::Auth);
        assert_eq!(a.engine.check_remote().await, CheckOutcome::Failed);
        assert!(a.engine.auth_rejected());
        assert_eq!(a.engine.check_remote().await, CheckOutcome::Skipped);
    }

    #[tokio::test]
    async fn offline_check_changes_nothing() {
        let remote = backend();
        let a = Pc::new(&remote);
        settled(&a).await;
        let before = a.engine.status();
        remote.fail_list(Failure::Offline);
        assert_eq!(a.engine.check_remote().await, CheckOutcome::Failed);
        assert_eq!(
            a.engine.status(),
            before,
            "a failed look does not change the status"
        );
        assert!(!a.engine.auth_rejected());
    }

    #[tokio::test]
    async fn first_successful_look_after_an_offline_start_asks_for_a_run() {
        let remote = backend();
        let flaky = Flaky::new(&remote);
        let a = Pc::with_backend(flaky.clone(), None);
        a.engine.take_due(Instant::now());
        assert_eq!(a.sync().await.outcome, RunOutcome::Offline);
        a.engine.take_due(Instant::now());
        flaky
            .offline
            .store(false, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(a.engine.check_remote().await, CheckOutcome::Changed);
        assert!(a.engine.next_due().is_some());
    }

    #[tokio::test]
    async fn look_after_an_offline_run_asks_for_a_run() {
        let remote = backend();
        let flaky = Flaky::new(&remote);
        flaky
            .offline
            .store(false, std::sync::atomic::Ordering::SeqCst);
        let a = Pc::with_backend(flaky.clone(), None);
        settled(&a).await;
        // An edit made offline: its run fails, the target itself did not change.
        flaky
            .offline
            .store(true, std::sync::atomic::Ordering::SeqCst);
        a.create("仕事");
        assert_eq!(a.sync().await.outcome, RunOutcome::Offline);
        a.engine.take_due(Instant::now());
        flaky
            .offline
            .store(false, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(a.engine.check_remote().await, CheckOutcome::Changed);
    }

    /// The second `list()` (the look again after own uploads) first lets another device upload.
    struct Sneak {
        inner: Arc<MemoryBackend>,
        lists: std::sync::atomic::AtomicUsize,
        at: usize,
    }

    impl StorageBackend for Sneak {
        fn list(&self) -> BoxFut<'_, Vec<RemoteFile>> {
            Box::pin(async move {
                let n = self.lists.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                if n == self.at {
                    self.inner.upload("他.xlsx", None, b"x".to_vec()).await?;
                }
                self.inner.list().await
            })
        }
        fn download<'a>(&'a self, file: &'a RemoteFile) -> BoxFut<'a, Vec<u8>> {
            self.inner.download(file)
        }
        fn upload<'a>(
            &'a self,
            name: &'a str,
            existing: Option<&'a RemoteFile>,
            bytes: Vec<u8>,
        ) -> BoxFut<'a, RemoteFile> {
            self.inner.upload(name, existing, bytes)
        }
        fn move_to_archive<'a>(&'a self, file: &'a RemoteFile) -> BoxFut<'a, ()> {
            self.inner.move_to_archive(file)
        }
    }

    #[tokio::test]
    async fn another_devices_upload_during_a_run_is_not_taken_as_seen() {
        let remote = backend();
        let sneak = Arc::new(Sneak {
            inner: remote.clone(),
            lists: Default::default(),
            // 1: the first run's listing, 2: its look again after the first uploads,
            // 3: the second run's listing, 4: its look again.
            at: 4,
        });
        let a = Pc::with_backend(sneak.clone(), None);
        settled(&a).await;
        a.create("仕事");
        let r = settled(&a).await;
        assert!(!r.uploaded.is_empty(), "{r:?}");
        assert_eq!(sneak.lists.load(std::sync::atomic::Ordering::SeqCst), 4);
        assert_eq!(a.engine.check_remote().await, CheckOutcome::Changed);
    }

    /// `list()` waits until released (to switch the target in the middle of a look).
    struct Gate {
        inner: Arc<MemoryBackend>,
        open: tokio::sync::Notify,
        entered: tokio::sync::Notify,
    }

    impl StorageBackend for Gate {
        fn list(&self) -> BoxFut<'_, Vec<RemoteFile>> {
            Box::pin(async move {
                self.entered.notify_one();
                self.open.notified().await;
                self.inner.list().await
            })
        }
        fn download<'a>(&'a self, file: &'a RemoteFile) -> BoxFut<'a, Vec<u8>> {
            self.inner.download(file)
        }
        fn upload<'a>(
            &'a self,
            name: &'a str,
            existing: Option<&'a RemoteFile>,
            bytes: Vec<u8>,
        ) -> BoxFut<'a, RemoteFile> {
            self.inner.upload(name, existing, bytes)
        }
        fn move_to_archive<'a>(&'a self, file: &'a RemoteFile) -> BoxFut<'a, ()> {
            self.inner.move_to_archive(file)
        }
    }

    #[tokio::test]
    async fn check_result_of_an_old_target_is_dropped() {
        let remote = backend();
        let gate = Arc::new(Gate {
            inner: remote.clone(),
            open: tokio::sync::Notify::new(),
            entered: tokio::sync::Notify::new(),
        });
        let a = Pc::with_backend(gate.clone(), None);
        a.engine.take_due(Instant::now());
        let engine = a.engine.clone();
        let look = tokio::spawn(async move { engine.check_remote().await });
        gate.entered.notified().await;
        // The target is switched while the listing is in flight.
        a.engine.set_backend(
            Some(backend()),
            BackendKind::Nas,
            "http://other:5005/powertodo/",
        );
        a.engine.take_due(Instant::now());
        gate.open.notify_one();
        assert_eq!(look.await.unwrap(), CheckOutcome::Skipped);
        assert_eq!(
            a.engine.next_due(),
            None,
            "no run for the old target's listing"
        );
        assert!(a.engine.lock().remote_seen.is_none());
    }

    #[tokio::test]
    async fn no_check_while_paused_running_or_wanted() {
        let remote = backend();
        let a = Pc::new(&remote);
        settled(&a).await;
        a.engine.pause_for_update();
        assert_eq!(a.engine.check_remote().await, CheckOutcome::Skipped);
        a.engine.resume();
        a.engine.take_due(Instant::now());
        a.engine.request(SyncReason::SyncNow);
        assert_eq!(
            a.engine.check_remote().await,
            CheckOutcome::Skipped,
            "a run is wanted"
        );
        a.engine.take_due(Instant::now());
        let running = a.engine.shared.running.lock().await;
        assert_eq!(
            a.engine.check_remote().await,
            CheckOutcome::Skipped,
            "a run is going"
        );
        drop(running);
        assert_eq!(a.engine.check_remote().await, CheckOutcome::Unchanged);
    }

    #[tokio::test(start_paused = true)]
    async fn two_pcs_see_each_other_within_30_seconds() {
        let remote = backend();
        let a = Pc::new(&remote);
        let b = Pc::new(&remote);
        let ta = tokio::spawn(a.engine.clone().run_loop(a.host.clone()));
        let tb = tokio::spawn(b.engine.clone().run_loop(b.host.clone()));
        tokio::time::sleep(Duration::from_secs(1)).await;
        b.create("仕事");
        b.add("仕事", "牛乳");
        b.engine.request(SyncReason::SyncNow);
        tokio::time::sleep(Duration::from_secs(40)).await;
        assert!(
            a.data.join("仕事.xlsx").is_file(),
            "a got b's project within 40 s"
        );
        ta.abort();
        tb.abort();
    }

    #[tokio::test(start_paused = true)]
    async fn network_failure_retries_twice_then_stops() {
        let remote = backend();
        let flaky = Flaky::new(&remote);
        let a = Pc::with_backend(flaky.clone(), None);
        a.engine.without_remote_checks();
        let host: Arc<dyn SyncHost> = a.host.clone();
        let task = tokio::spawn(a.engine.clone().run_loop(host));
        // The start-up run fails offline; with no network change it is not retried.
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert_eq!(flaky.lists(), 1);
        tokio::time::sleep(Duration::from_secs(60)).await;
        assert_eq!(flaky.lists(), 1);

        a.engine.network_changed();
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert_eq!(flaky.lists(), 2, "immediate run");
        tokio::time::sleep(Duration::from_secs(5)).await;
        assert_eq!(flaky.lists(), 3, "retry after 5 s");
        tokio::time::sleep(Duration::from_secs(15)).await;
        assert_eq!(flaky.lists(), 4, "retry after 15 s more");
        tokio::time::sleep(Duration::from_secs(60)).await;
        assert_eq!(flaky.lists(), 4, "no fourth retry");
        assert_eq!(a.engine.status().state, SyncPhase::Offline);
        task.abort();
    }

    #[tokio::test(start_paused = true)]
    async fn network_success_closes_the_window() {
        let remote = backend();
        let flaky = Flaky::new(&remote);
        let a = Pc::with_backend(flaky.clone(), None);
        a.engine.without_remote_checks();
        let host: Arc<dyn SyncHost> = a.host.clone();
        let task = tokio::spawn(a.engine.clone().run_loop(host));
        tokio::time::sleep(Duration::from_secs(1)).await;
        a.engine.network_changed();
        tokio::time::sleep(Duration::from_secs(1)).await;
        let before = flaky.lists();
        // Back online before the first retry: it succeeds.
        flaky
            .offline
            .store(false, std::sync::atomic::Ordering::SeqCst);
        tokio::time::sleep(Duration::from_secs(5)).await;
        // The run lists once, and once more after its uploads (resident sync spec 4.1).
        assert_eq!(flaky.lists(), before + 2);
        assert_eq!(a.engine.status().state, SyncPhase::Synced);
        // Offline again inside the old window: no retry, the window is closed.
        flaky
            .offline
            .store(true, std::sync::atomic::Ordering::SeqCst);
        a.engine.request(SyncReason::SyncNow);
        tokio::time::sleep(Duration::from_secs(1)).await;
        let after_fail = flaky.lists();
        assert_eq!(a.engine.status().state, SyncPhase::Offline);
        tokio::time::sleep(Duration::from_secs(25)).await;
        assert_eq!(flaky.lists(), after_fail, "no retry after success");
        task.abort();
    }

    #[tokio::test(start_paused = true)]
    async fn before_run_false_skips_the_run() {
        let remote = backend();
        let a = Pc::new(&remote);
        a.create("x");
        a.host
            .skip_runs
            .store(true, std::sync::atomic::Ordering::SeqCst);
        let host: Arc<dyn SyncHost> = a.host.clone();
        let task = tokio::spawn(a.engine.clone().run_loop(host));
        tokio::time::sleep(Duration::from_secs(30)).await;
        // No run: no status change was published and nothing reached the target.
        assert!(
            !a.host
                .events
                .lock()
                .unwrap()
                .iter()
                .any(|e| matches!(e, Event::Status(_))),
            "a run started"
        );
        assert!(remote.get("x.xlsx").is_none(), "something was uploaded");
        // The request was consumed: nothing is due until the interval.
        assert_eq!(a.engine.next_due(), None);
        task.abort();
    }

    #[tokio::test(start_paused = true)]
    async fn a_failing_precondition_is_retried_once_then_left_to_the_schedule() {
        let remote = backend();
        let stale = Arc::new(AlwaysStale {
            inner: remote.clone(),
            uploads: Default::default(),
        });
        let a = Pc::with_backend(stale.clone(), None);
        let host: Arc<dyn SyncHost> = a.host.clone();
        let task = tokio::spawn(a.engine.clone().run_loop(host));
        // The start-up run uploads (and fails), then exactly one immediate retry.
        tokio::time::sleep(Duration::from_secs(10)).await;
        let count = |s: &AlwaysStale| s.uploads.load(std::sync::atomic::Ordering::SeqCst);
        let after_retry = count(&stale);
        assert!(after_retry >= 2, "the retry did not happen");
        tokio::time::sleep(Duration::from_secs(60)).await;
        assert_eq!(count(&stale), after_retry, "the retry chain did not stop");
        // The interval run is a normal run again: it tries (and then retries once) once more.
        tokio::time::sleep(INTERVAL).await;
        assert_eq!(count(&stale), after_retry * 2);
        task.abort();
    }

    /// Every comment upload meets another PC's write.
    struct StaleComments(Arc<MemoryBackend>);

    impl StorageBackend for StaleComments {
        fn list(&self) -> BoxFut<'_, Vec<RemoteFile>> {
            self.0.list()
        }
        fn download<'a>(&'a self, file: &'a RemoteFile) -> BoxFut<'a, Vec<u8>> {
            self.0.download(file)
        }
        fn upload<'a>(
            &'a self,
            name: &'a str,
            existing: Option<&'a RemoteFile>,
            bytes: Vec<u8>,
        ) -> BoxFut<'a, RemoteFile> {
            self.0.upload(name, existing, bytes)
        }
        fn move_to_archive<'a>(&'a self, file: &'a RemoteFile) -> BoxFut<'a, ()> {
            self.0.move_to_archive(file)
        }
        fn list_comments(&self) -> BoxFut<'_, Option<Vec<RemoteFile>>> {
            self.0.list_comments()
        }
        fn upload_comment<'a>(
            &'a self,
            _name: &'a str,
            _existing: Option<&'a RemoteFile>,
            _bytes: Vec<u8>,
        ) -> BoxFut<'a, RemoteFile> {
            Box::pin(async { Err(BackendError::Precondition) })
        }
    }

    #[tokio::test]
    async fn a_retry_run_does_not_ask_for_another_comments_retry() {
        let remote = backend();
        let a = Pc::with_backend(Arc::new(StaleComments(remote.clone())), None);
        a.add(INBOX, "牛乳を買う");
        say(&a, INBOX, 1, "x");
        let r = a.sync().await;
        assert!(r.rerun, "{r:?}");
        let r = a
            .engine
            .run(a.host.as_ref(), PlanMode::Normal, true, None)
            .await;
        assert!(!r.rerun, "{r:?}");
        let name = format!("{INBOX}.1.jsonl");
        assert!(r.failed.iter().any(|(n, _)| *n == name), "{r:?}");
    }

    #[tokio::test]
    async fn a_retry_run_does_not_ask_for_another_retry() {
        let remote = backend();
        let a = Pc::with_backend(
            Arc::new(AlwaysStale {
                inner: remote.clone(),
                uploads: Default::default(),
            }),
            None,
        );
        a.engine.take_due(Instant::now());
        let r = a.sync().await;
        assert!(r.rerun);
        // The run asked for a retry, alone.
        assert_eq!(a.engine.take_due_run(Instant::now()), Some(true));
        let r = a
            .engine
            .run(a.host.as_ref(), PlanMode::Normal, true, None)
            .await;
        assert!(!r.rerun);
        assert_eq!(a.engine.take_due_run(Instant::now()), None);
        // The failure is visible: the status is an error naming a file, not "synced".
        assert!(r.deferred.is_empty());
        assert_eq!(r.failed.len(), 2);
        let status = a.engine.status();
        assert_eq!(status.state, SyncPhase::Error);
        let message = status.message.unwrap();
        assert!(message.contains(&r.failed[0].0), "{message}");
        assert!(
            message.contains("同期先でも更新され続けている"),
            "{message}"
        );
        assert_eq!(status.pending, 2);
        // A retry joined by another reason is a normal run.
        a.engine.request(SyncReason::Retry);
        a.engine.request(SyncReason::SyncNow);
        assert_eq!(a.engine.take_due_run(Instant::now()), Some(false));
    }

    #[tokio::test]
    async fn upload_waits_when_the_file_changed_after_the_listing() {
        let remote = backend();
        let hooked = Hooked::new(&remote);
        let a = Pc::with_backend(hooked.clone(), None);
        a.sync().await;
        let uploaded_before = remote.get(INBOX_FILE).unwrap();
        a.add(INBOX, "1");
        let path = a.data.join(INBOX_FILE);
        hooked.on_list(move || fs::write(path, b"saved again").unwrap());
        let r = a.sync().await;
        assert_eq!(r.deferred, [INBOX_FILE]);
        assert!(r.uploaded.is_empty());
        assert_eq!(remote.get(INBOX_FILE).unwrap(), uploaded_before);
        assert_eq!(a.engine.status().pending, 1);
    }

    #[tokio::test]
    async fn download_waits_when_the_project_is_edited_during_the_run() {
        let remote = backend();
        let hooked = Hooked::new(&remote);
        let a = Pc::with_backend(hooked.clone(), None);
        a.create("p0");
        a.create("p1");
        a.sync().await;
        let b = Pc::new(&remote);
        b.sync().await;
        b.add("p0", "Bの変更");
        b.sync().await;
        let before = a.file("p0.xlsx");
        let host = a.host.clone();
        hooked.on_list(move || {
            let mut g = host.store.lock().unwrap();
            g.as_mut().unwrap().add_task("p0", input("編集中")).unwrap();
        });
        let r = a.sync().await;
        assert_eq!(r.deferred, ["p0.xlsx"]);
        assert_eq!(a.file("p0.xlsx"), before);
        assert_eq!(a.titles("p0"), ["編集中"]);
    }

    #[tokio::test]
    async fn auth_failure_stops_retrying() {
        let remote = backend();
        let a = Pc::new(&remote);
        remote.fail_list(Failure::Auth);
        let r = a.sync().await;
        assert_eq!(r.outcome, RunOutcome::Failed);
        assert!(a.engine.auth_rejected());
        let status = a.engine.status();
        assert_eq!(status.state, SyncPhase::Error);
        assert!(status.message.unwrap().contains("認証"));
        // No automatic run is accepted, and a run that is started anyway does nothing.
        assert!(a.engine.take_due(Instant::now()));
        for reason in [
            SyncReason::Interval,
            SyncReason::AfterSave,
            SyncReason::Startup,
            SyncReason::SyncNow,
        ] {
            assert!(!a.engine.request(reason));
        }
        assert!(!a.engine.take_due(Instant::now() + INTERVAL));
        remote.clear_failures();
        assert_eq!(a.sync().await.outcome, RunOutcome::NotRun);
        assert!(remote.get(INBOX_FILE).is_none());

        a.engine.clear_auth_rejected();
        assert!(a.engine.request(SyncReason::SyncNow));
        let r = a.sync().await;
        assert_eq!(r.outcome, RunOutcome::Done);
        assert!(r.uploaded.contains(&INBOX_FILE.to_string()));
    }

    #[tokio::test]
    async fn a_google_login_that_stopped_working_asks_for_a_new_login() {
        let remote = backend();
        let a = Pc::new(&remote);
        a.engine
            .set_backend(Some(remote.clone()), BackendKind::Gdrive, "gdrive:default");
        remote.fail_list(Failure::Auth);
        assert_eq!(a.sync().await.outcome, RunOutcome::Failed);
        let m = a.engine.status().message.unwrap();
        assert!(m.contains("ログイン") && !m.contains("確かめる"), "{m}");
        // The NAS keeps its own wording.
        assert!(auth_failed_message(BackendKind::Nas).contains("確かめる"));
    }

    #[tokio::test]
    async fn the_status_says_when_the_credentials_were_refused_and_only_then() {
        let remote = backend();
        let a = Pc::new(&remote);
        // A failure that logging in again would not fix (no space) is an error without the flag.
        remote.fail(INBOX_FILE, Failure::Full);
        a.sync().await;
        let s = a.engine.status();
        assert_eq!(s.state, SyncPhase::Error);
        assert!(!s.auth_rejected, "{s:?}");
        assert!(
            serde_json::to_value(&s)
                .unwrap()
                .get("authRejected")
                .is_none()
        );
        remote.clear_failures();

        // A refusal sets it, and it goes out in the event's JSON.
        remote.fail_list(Failure::Auth);
        a.sync().await;
        let s = a.engine.status();
        assert!(s.auth_rejected && s.state == SyncPhase::Error);
        assert_eq!(serde_json::to_value(&s).unwrap()["authRejected"], true);

        // A new target (a new login) clears it, and so does the run that follows.
        remote.clear_failures();
        a.engine
            .set_backend(Some(remote.clone()), BackendKind::Gdrive, "gdrive:default");
        assert!(!a.engine.status().auth_rejected);
        a.sync().await;
        let s = a.engine.status();
        assert_eq!(s.state, SyncPhase::Synced);
        assert!(!s.auth_rejected);

        // Removing the target clears it too.
        remote.fail_list(Failure::Auth);
        a.engine.clear_auth_rejected();
        a.engine.request(SyncReason::SyncNow);
        a.sync().await;
        assert!(a.engine.status().auth_rejected);
        a.engine.set_backend(None, BackendKind::Gdrive, "");
        assert!(!a.engine.status().auth_rejected);
    }

    #[tokio::test]
    async fn a_new_target_clears_auth_rejected() {
        let remote = backend();
        let a = Pc::new(&remote);
        remote.fail_list(Failure::Auth);
        a.sync().await;
        assert!(a.engine.auth_rejected());
        remote.clear_failures();
        a.engine
            .set_backend(Some(remote.clone()), BackendKind::Nas, ROOT);
        assert!(!a.engine.auth_rejected());
        assert_eq!(a.sync().await.outcome, RunOutcome::Done);
    }

    #[tokio::test]
    async fn offline_is_quiet() {
        let remote = backend();
        let a = Pc::new(&remote);
        a.sync().await;
        let saved = fs::read(a.app.join(SyncState::FILE)).unwrap();
        let remote_inbox = remote.get(INBOX_FILE).unwrap();
        a.add(INBOX, "オフライン中");

        remote.fail_list(Failure::Offline);
        let r = a.sync().await;
        assert_eq!(r.outcome, RunOutcome::Offline);
        assert_eq!(a.engine.status().state, SyncPhase::Offline);
        assert_eq!(fs::read(a.app.join(SyncState::FILE)).unwrap(), saved);
        assert!(!a.engine.auth_rejected());

        // Failing in the middle (the upload) stops the run the same way.
        remote.clear_failures();
        remote.fail(INBOX_FILE, Failure::Offline);
        let r = a.sync().await;
        assert_eq!(r.outcome, RunOutcome::Offline);
        assert_eq!(a.engine.status().state, SyncPhase::Offline);
        assert_eq!(fs::read(a.app.join(SyncState::FILE)).unwrap(), saved);
        assert_eq!(remote.get(INBOX_FILE).unwrap(), remote_inbox);

        // Back online: the next request catches up.
        remote.clear_failures();
        assert!(a.engine.request(SyncReason::Interval));
        let r = a.sync().await;
        assert_eq!(r.uploaded, [INBOX_FILE]);
        assert_eq!(remote.get(INBOX_FILE).unwrap(), a.file(INBOX_FILE));
        assert_eq!(a.engine.status().state, SyncPhase::Synced);
    }

    #[tokio::test]
    async fn other_backend_errors_fail_only_that_file() {
        let remote = backend();
        let a = Pc::new(&remote);
        a.create("p0");
        remote.fail("p0.xlsx", Failure::Full);
        let r = a.sync().await;
        assert_eq!(r.outcome, RunOutcome::Done);
        assert_eq!(r.failed.len(), 1);
        assert_eq!(r.failed[0].0, "p0.xlsx");
        assert!(r.uploaded.contains(&INBOX_FILE.to_string()));
        let status = a.engine.status();
        assert_eq!(status.state, SyncPhase::Error);
        assert!(status.message.unwrap().contains("容量"));
        remote.clear_failures();
        assert_eq!(a.sync().await.uploaded, ["p0.xlsx"]);
        assert_eq!(a.engine.status().state, SyncPhase::Synced);
    }

    #[tokio::test]
    async fn remote_deleted_archives_local() {
        let remote = backend();
        let a = Pc::new(&remote);
        a.create("p0");
        a.create("p1");
        a.add("p1", "古いタスク");
        a.sync().await;
        let content = a.file("p1.xlsx");
        assert!(remote.remove("p1.xlsx"));
        let r = a.sync().await;
        assert_eq!(r.archived_local, ["p1.xlsx"]);
        assert!(!a.has("p1.xlsx"));
        let archived = a.archive_names();
        assert_eq!(archived.len(), 1);
        assert!(archived[0].starts_with("p1 ("), "{archived:?}");
        assert_eq!(
            fs::read(a.data.join("archive").join(&archived[0])).unwrap(),
            content
        );
        assert!(a.with(|s| s.summaries().iter().all(|p| p.name != "p1")));
        assert!(!a.records().contains_key("p1.xlsx"));
        assert!(a.events().contains(&Event::ListChanged(false)));
        // Its reminders are forgotten, as for a project deleted in the app (outside the lock).
        assert!(a.events().contains(&Event::Archived("p1".into(), true)));
        // The common workbook (no p1 any more) goes up next.
        assert_eq!(a.sync().await.uploaded, ["_PowerToDo.xlsx"]);
    }

    #[tokio::test]
    async fn local_deleted_archives_remote() {
        let remote = backend();
        let a = Pc::new(&remote);
        a.create("p0");
        a.create("p1");
        a.add("p1", "古いタスク");
        a.sync().await;
        let content = remote.get("p1.xlsx").unwrap();
        a.with(|s| s.delete_project("p1").unwrap());
        let r = a.sync().await;
        assert_eq!(r.archived_remote, ["p1.xlsx"]);
        assert_eq!(r.uploaded, ["_PowerToDo.xlsx"]);
        assert!(remote.get("p1.xlsx").is_none());
        assert_eq!(remote.archived(), [("p1.xlsx".to_string(), content)]);
        assert!(!a.records().contains_key("p1.xlsx"));
    }

    #[tokio::test]
    async fn a_remote_archive_waits_when_the_local_file_came_back() {
        let remote = backend();
        let hooked = Hooked::new(&remote);
        let a = Pc::with_backend(hooked.clone(), None);
        a.create("p0");
        a.create("p1");
        a.sync().await;
        let content = a.file("p1.xlsx");
        a.with(|s| s.delete_project("p1").unwrap());
        // After the local listing, the file is back (Excel on Windows saves by delete and
        // rename, so it is briefly missing).
        let path = a.data.join("p1.xlsx");
        hooked.on_list(move || fs::write(&path, &content).unwrap());
        let r = a.sync().await;
        assert!(r.archived_remote.is_empty(), "{r:?}");
        assert_eq!(r.deferred, ["p1.xlsx"]);
        assert!(remote.get("p1.xlsx").is_some());
        assert!(remote.archived().is_empty());
        assert!(a.records().contains_key("p1.xlsx"));
    }

    #[tokio::test]
    async fn records_of_files_gone_from_both_sides_are_dropped() {
        let remote = backend();
        let a = Pc::new(&remote);
        a.create("p0");
        a.create("p1");
        a.sync().await;
        // Deleted here by hand and on the remote by another PC: no file on either side.
        a.with(|s| s.delete_project("p1").unwrap());
        assert!(remote.remove("p1.xlsx"));
        assert!(a.records().contains_key("p1.xlsx"));
        let r = a.sync().await;
        assert_eq!(r.outcome, RunOutcome::Done);
        assert!(!a.records().contains_key("p1.xlsx"));
        // Deleting p0 too empties the local side of ordinary files; with the stale p1 record
        // gone this is not mistaken for a wiped folder.
        a.with(|s| s.delete_project("p0").unwrap());
        assert!(remote.remove("p0.xlsx"));
        assert_eq!(a.sync().await.outcome, RunOutcome::Done);
        assert_eq!(a.engine.status().suspect, None);
    }

    #[tokio::test]
    async fn apparent_conflict_with_equal_content_records_only() {
        // Etag-like versions: the plan cannot see that the contents are the same.
        let remote = Arc::new(MemoryBackend::new(|| dt(NOW)).opaque_versions());
        let a = Pc::new(&remote);
        a.add(INBOX, "同じ内容");
        a.create("p0");
        a.sync().await;
        let listed = |r: &MemoryBackend| {
            let mut v: Vec<String> = futures_names(r);
            v.sort();
            v
        };
        let remote_names = listed(&remote);
        // B starts with a byte copy of A's folder.
        let b = Pc::with_backend(remote.clone(), Some(&a.data));
        let r = b.sync().await;
        assert_eq!(r.outcome, RunOutcome::Done);
        assert!(r.conflicts.is_empty());
        assert_eq!(
            sorted(r.recorded),
            names(&["_PowerToDo.xlsx", "p0.xlsx", INBOX_FILE])
        );
        assert!(r.uploaded.is_empty() && r.downloaded.is_empty());
        assert!(!b.events().iter().any(|e| matches!(e, Event::Conflict(..))));
        assert!(
            fs::read_dir(&b.data)
                .unwrap()
                .all(|e| { !e.unwrap().file_name().to_string_lossy().contains("競合") })
        );
        assert_eq!(listed(&remote), remote_names);
        assert!(remote.archived().is_empty());
        assert!(idle(&b.sync().await));
    }

    /// Names in the remote root (`MemoryBackend::list` is ready at once).
    fn futures_names(r: &MemoryBackend) -> Vec<String> {
        let list = r.list();
        let out = futures_ready(list);
        out.unwrap().into_iter().map(|f| f.name).collect()
    }

    /// Polls a future that is ready on the first poll.
    fn futures_ready<T>(mut f: BoxFut<'_, T>) -> Result<T, BackendError> {
        use std::task::{Context, Poll, Waker};
        let mut cx = Context::from_waker(Waker::noop());
        match f.as_mut().poll(&mut cx) {
            Poll::Ready(v) => v,
            Poll::Pending => panic!("not ready"),
        }
    }

    /// Removes every file of the data folder (an emptied or unmounted folder) and opens it
    /// again, which recreates the inbox and the common workbook.
    fn wipe_local(pc: &Pc) {
        *pc.host.store.lock().unwrap() = None;
        for e in fs::read_dir(&pc.data).unwrap() {
            let p = e.unwrap().path();
            if p.is_file() {
                fs::remove_file(p).unwrap();
            }
        }
        *pc.host.store.lock().unwrap() = Some(open_store(&pc.data));
    }

    #[tokio::test]
    async fn suspect_stops_and_mirror_remote_recovers() {
        let remote = backend();
        let a = Pc::new(&remote);
        a.add(INBOX, "受信のタスク");
        a.create("p0");
        a.create("p1");
        a.add("p1", "大事なタスク");
        a.sync().await;
        let remote_before: Vec<(String, Vec<u8>)> = futures_names(&remote)
            .into_iter()
            .map(|n| {
                let bytes = remote.get(&n).unwrap();
                (n, bytes)
            })
            .collect();

        wipe_local(&a);
        let fresh_inbox = a.file(INBOX_FILE);
        let r = a.sync().await;
        assert_eq!(r.outcome, RunOutcome::Suspect(Side::Local));
        assert!(idle(&r));
        let status = a.engine.status();
        assert_eq!(status.state, SyncPhase::Error);
        assert_eq!(
            status.message.as_deref(),
            Some("この PC のデータフォルダが空に見えるため同期を止めました")
        );
        assert_eq!(status.suspect, Some(Side::Local));
        // Neither side was touched; the next run stops the same way.
        let remote_now: Vec<(String, Vec<u8>)> = futures_names(&remote)
            .into_iter()
            .map(|n| {
                let bytes = remote.get(&n).unwrap();
                (n, bytes)
            })
            .collect();
        assert_eq!(remote_now, remote_before);
        assert!(remote.archived().is_empty());
        assert!(!a.has("p1.xlsx"));
        assert_eq!(a.sync().await.outcome, RunOutcome::Suspect(Side::Local));

        // The user chooses to take everything from the remote.
        let r = a.mirror(PlanMode::MirrorRemote).await;
        assert_eq!(r.outcome, RunOutcome::Done, "{r:?}");
        assert_eq!(
            sorted(r.downloaded),
            names(&["_PowerToDo.xlsx", "p0.xlsx", "p1.xlsx", INBOX_FILE])
        );
        for (name, bytes) in &remote_before {
            assert_eq!(&a.file(name), bytes, "{name}");
        }
        assert_eq!(a.titles("p1"), ["大事なタスク"]);
        assert_eq!(a.titles(INBOX), ["受信のタスク"]);
        // The replaced local files (the recreated, differing inbox and common) were kept.
        assert_eq!(
            a.archive_names(),
            names(&[
                "_PowerToDo (同期前 2026-10-16 0930).xlsx",
                "受信トレイ (同期前 2026-10-16 0930).xlsx"
            ])
        );
        assert_eq!(
            fs::read(
                a.data
                    .join("archive/受信トレイ (同期前 2026-10-16 0930).xlsx")
            )
            .unwrap(),
            fresh_inbox
        );
        let status = a.engine.status();
        assert_eq!(status.state, SyncPhase::Synced);
        assert_eq!(status.suspect, None);
        // The remote was not touched by the mirror.
        assert!(remote.archived().is_empty());
        assert!(idle(&a.sync().await));
    }

    #[tokio::test]
    async fn suspect_remote_is_reported() {
        let remote = backend();
        let a = Pc::new(&remote);
        a.create("p0");
        a.sync().await;
        for n in futures_names(&remote) {
            remote.remove(&n);
        }
        let r = a.sync().await;
        assert_eq!(r.outcome, RunOutcome::Suspect(Side::Remote));
        let status = a.engine.status();
        assert_eq!(
            status.message.as_deref(),
            Some("同期先が空に見えるため同期を止めました")
        );
        assert_eq!(status.suspect, Some(Side::Remote));
        assert!(futures_names(&remote).is_empty());
        // The user puts this folder back on the remote.
        let r = a.mirror(PlanMode::MirrorLocal).await;
        assert_eq!(r.uploaded.len(), 3);
        assert_eq!(remote.get("p0.xlsx").unwrap(), a.file("p0.xlsx"));
        assert!(idle(&a.sync().await));
    }

    #[tokio::test]
    async fn mirror_local_keeps_overwritten_remote_in_archive() {
        let remote = Arc::new(MemoryBackend::new(|| dt(NOW)).opaque_versions());
        let a = Pc::new(&remote);
        a.create("p0");
        a.add("p0", "Aの内容");
        a.sync().await;
        let other = a.file(INBOX_FILE);
        // Another PC replaced p0 and added a file of its own.
        remote.put("p0.xlsx", &other);
        remote.put("extra.xlsx", b"extra");
        let local_before = a.file("p0.xlsx");

        let r = a.mirror(PlanMode::MirrorLocal).await;
        assert_eq!(r.outcome, RunOutcome::Done);
        assert_eq!(r.uploaded, ["p0.xlsx"]);
        assert_eq!(r.archived_remote, ["extra.xlsx"]);
        assert_eq!(sorted(r.recorded), names(&["_PowerToDo.xlsx", INBOX_FILE]));
        let mut archived = remote.archived();
        archived.sort();
        assert_eq!(
            archived,
            [
                ("extra.xlsx".to_string(), b"extra".to_vec()),
                ("p0.xlsx".to_string(), other)
            ]
        );
        assert_eq!(remote.get("p0.xlsx").unwrap(), local_before);
        assert!(remote.get("extra.xlsx").is_none());
        // The local folder was not touched.
        assert_eq!(a.file("p0.xlsx"), local_before);
        assert!(a.archive_names().is_empty());
        assert!(!a.records().contains_key("extra.xlsx"));
        assert!(idle(&a.sync().await));
    }

    #[tokio::test]
    async fn records_rebuilt_after_mirror() {
        let remote = backend();
        let a = Pc::new(&remote);
        a.create("p0");
        a.create("p1");
        a.sync().await;
        // Records that no longer describe anything: a wrong hash, a missing file, one gone.
        let mut state = SyncState::load(&a.app, &a.data, BackendKind::Nas, ROOT);
        state.files.get_mut("p0.xlsx").unwrap().local_hash = "wrong".into();
        state.files.remove("p1.xlsx");
        let any = state.files.values().next().unwrap().clone();
        state.files.insert("old.xlsx".into(), any);
        state.save(&a.app).unwrap();

        let r = a.mirror(PlanMode::MirrorLocal).await;
        assert_eq!(r.outcome, RunOutcome::Done);
        let records = a.records();
        assert_eq!(
            records.keys().cloned().collect::<Vec<_>>(),
            names(&["_PowerToDo.xlsx", "p0.xlsx", "p1.xlsx", INBOX_FILE])
        );
        for (name, rec) in &records {
            assert_eq!(rec.local_hash, sha256_hex(&a.file(name)), "{name}");
        }
        assert!(idle(&a.sync().await));
    }

    #[tokio::test]
    async fn name_clash_reports_error() {
        let remote = backend();
        let a = Pc::new(&remote);
        a.create("p1");
        remote.put("P1.xlsx", &a.file("p1.xlsx"));
        let r = a.sync().await;
        assert_eq!(r.clashes, [names(&["P1.xlsx", "p1.xlsx"])]);
        // The other files still sync; the clashing ones are left alone.
        assert!(r.uploaded.contains(&INBOX_FILE.to_string()));
        assert!(remote.get("p1.xlsx").is_none());
        assert!(!a.records().contains_key("p1.xlsx"));
        let status = a.engine.status();
        assert_eq!(status.state, SyncPhase::Error);
        let message = status.message.unwrap();
        assert!(
            message.contains("P1.xlsx") && message.contains("p1.xlsx"),
            "{message}"
        );
        assert!(message.contains("大文字・小文字") && message.contains("見えない文字"));
        assert_eq!(status.pending, 2);
    }

    #[tokio::test]
    async fn no_target_or_no_data_folder_is_off() {
        let tmp = tempfile::tempdir().unwrap();
        let engine = SyncEngine::with_clock(tmp.path().to_path_buf(), || dt(NOW));
        let host = Host::default();
        assert_eq!(engine.status().state, SyncPhase::Off);
        assert!(!engine.request(SyncReason::SyncNow));
        assert_eq!(engine.run_once(&host).await.outcome, RunOutcome::NotRun);
        engine.set_backend(Some(backend()), BackendKind::Nas, ROOT);
        // No data folder open yet.
        assert_eq!(engine.run_once(&host).await.outcome, RunOutcome::NotRun);
        let status = engine.status();
        assert_eq!(status.state, SyncPhase::Off);
        assert!(status.message.is_some());
        engine.set_backend(None, BackendKind::Nas, ROOT);
        assert_eq!(engine.status().state, SyncPhase::Off);
        assert!(!engine.request(SyncReason::SyncNow));
    }

    #[tokio::test]
    async fn reset_records_starts_over() {
        let remote = backend();
        let a = Pc::new(&remote);
        a.create("p0");
        a.sync().await;
        assert!(!a.records().is_empty());
        assert!(a.engine.take_due(Instant::now()));
        a.engine.reset_records();
        assert!(a.records().is_empty());
        // It says so and asks for a run.
        assert_eq!(a.engine.status().state, SyncPhase::Syncing);
        assert_eq!(a.engine.status().last_synced, None);
        assert!(a.engine.take_due(Instant::now()));
        // Same content on both sides: only records again.
        let r = a.sync().await;
        assert_eq!(r.recorded.len(), 3);
        assert!(r.conflicts.is_empty());
    }

    #[tokio::test]
    async fn status_events_and_json_shape() {
        let remote = backend();
        let a = Pc::new(&remote);
        a.sync().await;
        let statuses: Vec<SyncStatusView> = a
            .events()
            .into_iter()
            .filter_map(|e| match e {
                Event::Status(s) => Some(s),
                _ => None,
            })
            .collect();
        assert_eq!(statuses.first().unwrap().state, SyncPhase::Syncing);
        assert_eq!(statuses.last().unwrap().state, SyncPhase::Synced);
        let v = serde_json::to_value(a.engine.status()).unwrap();
        assert_eq!(
            v,
            serde_json::json!({ "state": "synced", "lastSynced": NOW, "pending": 0 })
        );
        let v = serde_json::to_value(SyncStatusView {
            state: SyncPhase::Error,
            last_synced: None,
            message: Some("m".into()),
            pending: 1,
            suspect: Some(Side::Remote),
            auth_rejected: false,
            paused: false,
        })
        .unwrap();
        assert_eq!(
            v,
            serde_json::json!({ "state": "error", "message": "m", "pending": 1, "suspect": "remote" })
        );
    }

    #[tokio::test(start_paused = true)]
    async fn requests_after_saves_wait_and_join_into_one_run() {
        let tmp = tempfile::tempdir().unwrap();
        let e = SyncEngine::with_clock(tmp.path().to_path_buf(), || dt(NOW));
        e.set_backend(Some(backend()), BackendKind::Nas, ROOT);
        // Setting the target asks for a run.
        assert!(e.take_due(Instant::now()));
        assert!(!e.take_due(Instant::now()));
        assert!(e.request(SyncReason::AfterSave));
        assert!(!e.take_due(Instant::now()));
        tokio::time::advance(Duration::from_secs(3)).await;
        // Joins the pending one: still due 5 s after the first save.
        assert!(e.request(SyncReason::AfterSave));
        tokio::time::advance(Duration::from_secs(2)).await;
        assert!(e.take_due(Instant::now()));
        assert!(!e.take_due(Instant::now() + INTERVAL));
        // An immediate request moves a delayed one forward; both are one run.
        e.request(SyncReason::AfterSave);
        e.request(SyncReason::SyncNow);
        assert!(e.take_due(Instant::now()));
        assert!(!e.take_due(Instant::now() + INTERVAL));
    }

    #[tokio::test]
    async fn a_request_during_a_run_gives_one_more_run() {
        let remote = backend();
        let hooked = Hooked::new(&remote);
        let a = Pc::with_backend(hooked.clone(), None);
        assert!(a.engine.take_due(Instant::now()));
        let engine = a.engine.clone();
        hooked.on_list(move || {
            engine.request(SyncReason::AfterSave);
            engine.request(SyncReason::SyncNow);
            engine.request(SyncReason::Interval);
        });
        a.sync().await;
        assert!(a.engine.take_due(Instant::now()));
        assert!(!a.engine.take_due(Instant::now() + INTERVAL));
    }

    #[tokio::test(start_paused = true)]
    async fn a_request_while_paused_runs_after_resume() {
        let remote = backend();
        let a = Pc::new(&remote);
        a.engine.pause_for_update();
        assert!(a.engine.status().paused);
        assert!(a.engine.request(SyncReason::AfterSave));
        // Every way into a run is refused, and the request is kept.
        assert_eq!(a.sync().await.outcome, RunOutcome::NotRun);
        assert_eq!(
            a.mirror(PlanMode::MirrorLocal).await.outcome,
            RunOutcome::NotRun
        );
        let generation = a.engine.snapshot().2;
        let r = a
            .engine
            .run_mirror_confirmed(a.host.as_ref(), PlanMode::MirrorLocal, generation)
            .await;
        assert_eq!(r.outcome, RunOutcome::NotRun);
        assert!(remote.get(INBOX_FILE).is_none());
        assert!(a.engine.next_due().is_some());

        a.engine.resume();
        assert!(!a.engine.status().paused);
        assert_eq!(a.sync().await.outcome, RunOutcome::Done);
        assert!(remote.get(INBOX_FILE).is_some());
    }

    #[tokio::test(start_paused = true)]
    async fn a_request_taken_just_before_a_pause_is_kept() {
        let remote = backend();
        let a = Pc::new(&remote);
        // The loop took a retry request, then the pause came before the run got the lock.
        a.engine.take_due(Instant::now());
        a.engine.request(SyncReason::Retry);
        assert_eq!(a.engine.take_due_run(Instant::now()), Some(true));
        a.engine.pause_for_update();
        let r = a
            .engine
            .run(a.host.as_ref(), PlanMode::Normal, true, None)
            .await;
        assert_eq!(r.outcome, RunOutcome::NotRun);
        // Still asked for, and still a retry.
        assert_eq!(a.engine.take_due_run(Instant::now()), Some(true));

        // A request that joined meanwhile makes it a normal run.
        a.engine.request(SyncReason::SyncNow);
        let r = a
            .engine
            .run(a.host.as_ref(), PlanMode::Normal, true, None)
            .await;
        assert_eq!(r.outcome, RunOutcome::NotRun);
        assert_eq!(a.engine.take_due_run(Instant::now()), Some(false));

        // A mirror is not a request: nothing is left behind by it.
        let r = a.mirror(PlanMode::MirrorLocal).await;
        assert_eq!(r.outcome, RunOutcome::NotRun);
        assert_eq!(a.engine.take_due_run(Instant::now()), None);
    }

    #[tokio::test(start_paused = true)]
    async fn wait_idle_waits_for_a_running_run_and_times_out() {
        let remote = backend();
        let a = Pc::new(&remote);
        // Nothing runs: idle at once.
        assert!(a.engine.wait_idle(Duration::from_secs(60)).await);

        let guard = a.engine.shared.running.lock().await; // a run in progress
        let waiter = {
            let e = a.engine.clone();
            tokio::spawn(async move { e.wait_idle(Duration::from_secs(60)).await })
        };
        tokio::time::advance(Duration::from_secs(10)).await;
        assert!(!waiter.is_finished());
        drop(guard);
        assert!(waiter.await.unwrap());

        let _guard = a.engine.shared.running.lock().await;
        assert!(!a.engine.wait_idle(Duration::from_secs(60)).await);
    }

    #[tokio::test]
    async fn pausing_does_not_stop_a_run_in_progress_and_new_runs_start_nothing() {
        let remote = backend();
        let a = Pc::new(&remote);
        let guard = a.engine.shared.running.lock().await;
        let run = {
            let (e, h) = (a.engine.clone(), a.host.clone());
            tokio::spawn(async move { e.run_once(h.as_ref()).await })
        };
        tokio::task::yield_now().await;
        a.engine.pause_for_update();
        drop(guard);
        // The queued run got the lock after the pause and so does nothing.
        assert_eq!(run.await.unwrap().outcome, RunOutcome::NotRun);
        assert!(remote.get(INBOX_FILE).is_none());
    }

    #[tokio::test]
    async fn the_paused_flag_goes_out_in_the_status_and_survives_a_new_target() {
        let remote = backend();
        let a = Pc::new(&remote);
        let v = serde_json::to_value(a.engine.status()).unwrap();
        assert!(v.get("paused").is_none());

        a.engine.pause_for_update();
        assert_eq!(
            serde_json::to_value(a.engine.status()).unwrap()["paused"],
            true
        );

        // Rebuilding the status from `off` keeps the mark.
        a.engine
            .set_backend(Some(remote.clone()), BackendKind::Nas, ROOT);
        assert!(a.engine.status().paused);
        a.engine.reset_records();
        assert!(a.engine.status().paused);
        a.engine.set_backend(None, BackendKind::Nas, "");
        assert!(a.engine.status().paused);

        a.engine.resume();
        assert!(!a.engine.status().paused);
    }

    #[tokio::test(start_paused = true)]
    async fn the_loop_starts_nothing_while_paused_and_catches_up_after_resume() {
        let remote = backend();
        let a = Pc::new(&remote);
        a.engine.pause_for_update();
        let host: Arc<dyn SyncHost> = a.host.clone();
        let task = tokio::spawn(a.engine.clone().run_loop(host));
        // Past the start-up request and an interval: still nothing.
        tokio::time::sleep(INTERVAL + Duration::from_secs(10)).await;
        assert!(remote.get(INBOX_FILE).is_none());

        a.engine.resume();
        tokio::time::sleep(Duration::from_millis(10)).await;
        assert_eq!(remote.get(INBOX_FILE).unwrap(), a.file(INBOX_FILE));
        // The loop told the host about the end of the pause.
        assert!(
            a.events()
                .iter()
                .any(|e| matches!(e, Event::Status(s) if !s.paused))
        );
        task.abort();
    }

    #[tokio::test(start_paused = true)]
    async fn the_loop_runs_at_start_after_a_save_and_when_the_target_changes() {
        let remote = backend();
        let a = Pc::new(&remote);
        let host: Arc<dyn SyncHost> = a.host.clone();
        let task = tokio::spawn(a.engine.clone().run_loop(host));
        tokio::time::sleep(Duration::from_millis(10)).await;
        // The start-up run.
        assert_eq!(remote.get(INBOX_FILE).unwrap(), a.file(INBOX_FILE));

        a.add(INBOX, "保存した");
        assert!(a.engine.request(SyncReason::AfterSave));
        tokio::time::sleep(Duration::from_secs(4)).await;
        assert_ne!(remote.get(INBOX_FILE).unwrap(), a.file(INBOX_FILE));
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert_eq!(remote.get(INBOX_FILE).unwrap(), a.file(INBOX_FILE));

        // Nobody asks; the look at the target every 30 s brings a remote file down (resident
        // sync spec 4.3), well before the 5-minute interval.
        remote.put("p9.xlsx", &a.file(INBOX_FILE));
        tokio::time::sleep(Duration::from_millis(10)).await;
        assert!(!a.has("p9.xlsx"));
        tokio::time::sleep(REMOTE_CHECK_INTERVAL + Duration::from_secs(1)).await;
        assert!(a.has("p9.xlsx"));
        assert!(a.with(|s| s.summaries().iter().any(|p| p.name == "p9")));
        task.abort();
    }

    #[tokio::test]
    async fn corrupt_download_changes_nothing() {
        let remote = backend();
        let a = Pc::new(&remote);
        a.create("p0");
        a.add("p0", "大事");
        a.sync().await;
        let before = a.file("p0.xlsx");
        let record = a.records()["p0.xlsx"].clone();
        // Another PC (say, on a newer app version) sent something this one cannot read.
        remote.put("p0.xlsx", b"not a workbook");
        let r = a.sync().await;
        assert_eq!(
            r.failed,
            [(
                "p0.xlsx".to_string(),
                "「p0.xlsx」を同期先から読み込めません".to_string()
            )]
        );
        assert_eq!(a.file("p0.xlsx"), before);
        assert_eq!(a.records()["p0.xlsx"], record);
        assert_eq!(a.titles("p0"), ["大事"]);
        assert!(!a.with(|s| s.changed_on_disk("p0")));
        let status = a.engine.status();
        assert_eq!(status.state, SyncPhase::Error);
        assert_eq!(
            status.message.as_deref(),
            Some("「p0.xlsx」を同期先から読み込めません")
        );
        // No temp file is left behind.
        assert!(fs::read_dir(&a.data).unwrap().all(|e| {
            !e.unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".powertodo-")
        }));
        // The next run tries again (nothing was recorded).
        assert_eq!(a.sync().await.failed.len(), 1);
    }

    #[tokio::test]
    async fn corrupt_remote_winner_makes_no_conflict_copy() {
        let remote = backend_at("2100-01-01T00:00:00");
        let a = Pc::new(&remote);
        a.create("p0");
        a.sync().await;
        a.add("p0", "ローカルの変更");
        let before = a.file("p0.xlsx");
        remote.put("p0.xlsx", b"not a workbook");
        let r = a.sync().await;
        assert!(r.conflicts.is_empty());
        assert_eq!(r.failed.len(), 1);
        assert_eq!(a.file("p0.xlsx"), before);
        assert!(
            fs::read_dir(&a.data)
                .unwrap()
                .all(|e| { !e.unwrap().file_name().to_string_lossy().contains("競合") })
        );
    }

    #[tokio::test]
    async fn concurrent_upload_becomes_a_conflict() {
        // The remote copy is the newer one.
        let remote = backend_at("2100-01-01T00:00:00");
        let (a, b) = two_pcs(&remote).await;
        b.add(INBOX, "Bの変更");
        let theirs = b.file(INBOX_FILE);
        a.add(INBOX, "Aの変更");
        let record = a.records()[INBOX_FILE].clone();
        a.engine.take_due(Instant::now());
        // B's upload lands between A's listing and A's upload.
        remote.race_upload(INBOX_FILE, &theirs);
        let r = a.sync().await;
        assert_eq!(r.deferred, [INBOX_FILE]);
        assert!(r.uploaded.is_empty());
        assert!(r.rerun);
        assert_eq!(remote.get(INBOX_FILE).unwrap(), theirs);
        assert_eq!(a.records()[INBOX_FILE], record);
        // The rerun was asked for, and it merges: both contents survive in the one file.
        assert!(a.engine.take_due(Instant::now()));
        let r = a.sync().await;
        assert_eq!(r.merged, [INBOX_FILE], "{r:?}");
        assert!(r.conflicts.is_empty());
        assert_eq!(
            sorted(a.titles(INBOX)),
            sorted(names(&["牛乳を買う", "Aの変更", "Bの変更"]))
        );
        assert_eq!(remote.get(INBOX_FILE).unwrap(), a.file(INBOX_FILE));
    }

    #[tokio::test]
    async fn a_mirror_keeps_the_records_of_files_it_left_alone() {
        let remote = backend();
        let a = Pc::new(&remote);
        a.create("p0");
        a.create("p1");
        a.sync().await;
        let record = a.records()["p1.xlsx"].clone();
        a.with(|s| s.add_task("p1", input("未保存")).unwrap());
        let r = a.mirror(PlanMode::MirrorLocal).await;
        assert_eq!(r.skipped, ["p1.xlsx"]);
        assert_eq!(a.records().get("p1.xlsx"), Some(&record));
    }

    #[tokio::test]
    async fn an_old_targets_failure_keeps_the_new_targets_status() {
        let old = backend();
        old.fail_list(Failure::Offline);
        let hooked = Hooked::new(&old);
        let a = Pc::with_backend(hooked.clone(), None);
        let engine = a.engine.clone();
        let new = backend();
        hooked.on_list(move || engine.set_backend(Some(new), BackendKind::Gdrive, "folder"));
        assert_eq!(a.sync().await.outcome, RunOutcome::Offline);
        assert_eq!(a.engine.status().state, SyncPhase::Syncing);
        assert!(!a.engine.auth_rejected());
    }

    #[tokio::test]
    async fn the_last_sync_time_is_shown_from_the_start() {
        let remote = backend();
        let a = Pc::new(&remote);
        a.sync().await;
        let again = SyncEngine::with_clock(a.app.clone(), || dt(NOW));
        again.set_backend(Some(remote.clone()), BackendKind::Nas, ROOT);
        assert_eq!(again.status().last_synced.as_deref(), Some(NOW));
        let other = SyncEngine::with_clock(a.app.clone(), || dt(NOW));
        other.set_backend(Some(remote.clone()), BackendKind::Nas, "http://other/");
        assert_eq!(other.status().last_synced, None);
    }

    #[tokio::test]
    async fn a_workbook_that_failed_to_load_is_not_uploaded_but_can_be_repaired() {
        let remote = backend();
        let (a, b) = two_pcs(&remote).await;
        let good = remote.get("仕事.xlsx").unwrap();
        // A's copy breaks; the store keeps it as failed to load.
        fs::write(a.data.join("仕事.xlsx"), b"broken").unwrap();
        *a.host.store.lock().unwrap() = Some(open_store(&a.data));
        assert!(a.with(|s| s.load_failed("仕事")));
        let r = a.sync().await;
        assert!(r.uploaded.is_empty());
        assert_eq!(r.failed.len(), 1);
        assert!(r.failed[0].1.contains("読み込めていない"), "{r:?}");
        assert_eq!(remote.get("仕事.xlsx").unwrap(), good);
        // B changes it; A takes B's version (its broken file is kept as a copy).
        b.add("仕事", "Bの変更");
        b.sync().await;
        let r = a.sync().await;
        assert_eq!(r.conflicts.len(), 1, "{r:?}");
        assert!(!a.with(|s| s.load_failed("仕事")));
        assert_eq!(a.titles("仕事"), ["資料を作る", "Bの変更"]);
        assert_eq!(a.file(&r.conflicts[0].1), b"broken");
    }

    #[test]
    fn has_target_follows_set_backend() {
        let tmp = tempfile::tempdir().unwrap();
        let e = SyncEngine::with_clock(tmp.path().to_path_buf(), || dt(NOW));
        assert!(!e.has_target());
        e.set_backend(Some(backend()), BackendKind::Nas, ROOT);
        assert!(e.has_target());
        e.set_backend(None, BackendKind::Nas, ROOT);
        assert!(!e.has_target());
    }

    #[test]
    fn unreachable_target_shows_offline_without_a_target() {
        let tmp = tempfile::tempdir().unwrap();
        let e = SyncEngine::with_clock(tmp.path().to_path_buf(), || dt(NOW));
        let host: Arc<Host> = Arc::new(Host::default());
        e.lock().host = Some(host.clone());
        e.set_offline("NAS が tailnet にありません");
        let s = e.status();
        assert_eq!(s.state, SyncPhase::Offline);
        assert_eq!(s.message.as_deref(), Some("NAS が tailnet にありません"));
        assert_eq!(s.pending, 0);
        // Told to the UI, and no run is asked for (there is nothing to run against).
        assert!(matches!(
            host.events.lock().unwrap().last(),
            Some(Event::Status(v)) if v.state == SyncPhase::Offline
        ));
        assert!(!e.request(SyncReason::SyncNow));
        // Removing the target afterwards still reads as off.
        e.set_backend(None, BackendKind::Nas, ROOT);
        assert_eq!(e.status().state, SyncPhase::Off);
    }

    #[test]
    fn a_known_refusal_is_shown_without_a_target() {
        let tmp = tempfile::tempdir().unwrap();
        let e = SyncEngine::with_clock(tmp.path().to_path_buf(), || dt(NOW));
        let host: Arc<Host> = Arc::new(Host::default());
        e.lock().host = Some(host.clone());
        e.show_rejected(BackendKind::Nas);
        let s = e.status();
        assert_eq!(s.state, SyncPhase::Error);
        assert!(s.auth_rejected);
        assert_eq!(
            s.message.as_deref(),
            Some(auth_failed_message(BackendKind::Nas))
        );
        assert!(matches!(
            host.events.lock().unwrap().last(),
            Some(Event::Status(v)) if v.auth_rejected
        ));
        // A target attached meanwhile owns the status.
        e.set_backend(Some(backend()), BackendKind::Nas, ROOT);
        let before = e.status();
        e.show_rejected(BackendKind::Nas);
        assert_eq!(e.status(), before);
    }

    #[test]
    fn unreachable_target_does_not_overwrite_the_status_of_a_target() {
        let tmp = tempfile::tempdir().unwrap();
        let e = SyncEngine::with_clock(tmp.path().to_path_buf(), || dt(NOW));
        let host: Arc<Host> = Arc::new(Host::default());
        e.lock().host = Some(host.clone());
        // A backend attached meanwhile (the status says syncing): a late "offline" is ignored.
        e.set_backend(Some(backend()), BackendKind::Nas, ROOT);
        let before = e.status();
        let events = host.events.lock().unwrap().len();
        e.set_offline("x");
        assert!(e.has_target());
        assert_eq!(e.status(), before);
        assert_eq!(host.events.lock().unwrap().len(), events);
    }

    #[tokio::test]
    async fn a_confirmed_mirror_runs_only_for_the_situation_that_was_flagged() {
        let remote = backend();
        let a = Pc::new(&remote);
        a.create("p1");
        a.add("p1", "大事なタスク");
        a.sync().await;
        wipe_local(&a);
        assert_eq!(a.sync().await.outcome, RunOutcome::Suspect(Side::Local));
        let (has_target, status, generation) = a.engine.snapshot();
        assert!(has_target);
        assert_eq!(status.suspect, Some(Side::Local));

        // The user changes the target before the confirmed recovery starts.
        a.engine
            .set_backend(Some(backend()), BackendKind::Nas, "http://other/");
        let before = a.engine.status();
        let r = a
            .engine
            .run_mirror_confirmed(a.host.as_ref(), PlanMode::MirrorRemote, generation)
            .await;
        assert_eq!(r.outcome, RunOutcome::NotRun);
        assert!(idle(&r));
        // Nothing ran and the status was not touched.
        assert_eq!(a.engine.status(), before);
        assert!(!a.has("p1.xlsx"));

        // Back on the first remote: flagged again, confirmed against what the user saw.
        a.engine
            .set_backend(Some(remote.clone()), BackendKind::Nas, ROOT);
        assert_eq!(a.sync().await.outcome, RunOutcome::Suspect(Side::Local));
        let (_, status, generation) = a.engine.snapshot();
        assert!(status.suspect.is_some());
        let r = a
            .engine
            .run_mirror_confirmed(a.host.as_ref(), PlanMode::MirrorRemote, generation)
            .await;
        assert_eq!(r.outcome, RunOutcome::Done, "{r:?}");
        assert!(a.has("p1.xlsx"));

        // A mirror needs the stopped state it was confirmed for: not stopped any more, no run.
        let (_, status, generation) = a.engine.snapshot();
        assert_eq!(status.suspect, None);
        let r = a
            .engine
            .run_mirror_confirmed(a.host.as_ref(), PlanMode::MirrorLocal, generation)
            .await;
        assert_eq!(r.outcome, RunOutcome::NotRun);
    }

    /// A remote that finds its root folder by searching (like Google Drive): it reports which
    /// root it listed, and can be pointed at another one.
    struct Rooted {
        current: Mutex<(String, Arc<MemoryBackend>)>,
    }

    impl Rooted {
        fn new(id: &str, inner: &Arc<MemoryBackend>) -> Arc<Rooted> {
            Arc::new(Rooted {
                current: Mutex::new((id.to_string(), inner.clone())),
            })
        }
        fn switch(&self, id: &str, inner: &Arc<MemoryBackend>) {
            *self.current.lock().unwrap() = (id.to_string(), inner.clone());
        }
        fn inner(&self) -> Arc<MemoryBackend> {
            self.current.lock().unwrap().1.clone()
        }
    }

    impl StorageBackend for Rooted {
        fn list(&self) -> BoxFut<'_, Vec<RemoteFile>> {
            let inner = self.inner();
            Box::pin(async move { inner.list().await })
        }
        fn download<'a>(&'a self, file: &'a RemoteFile) -> BoxFut<'a, Vec<u8>> {
            let inner = self.inner();
            Box::pin(async move { inner.download(file).await })
        }
        fn upload<'a>(
            &'a self,
            name: &'a str,
            existing: Option<&'a RemoteFile>,
            bytes: Vec<u8>,
        ) -> BoxFut<'a, RemoteFile> {
            let inner = self.inner();
            Box::pin(async move { inner.upload(name, existing, bytes).await })
        }
        fn move_to_archive<'a>(&'a self, file: &'a RemoteFile) -> BoxFut<'a, ()> {
            let inner = self.inner();
            Box::pin(async move { inner.move_to_archive(file).await })
        }
        fn root_identity(&self) -> Option<String> {
            Some(self.current.lock().unwrap().0.clone())
        }
    }

    fn saved_state(pc: &Pc) -> SyncState {
        SyncState::load(&pc.app, &pc.data, BackendKind::Nas, ROOT)
    }

    #[tokio::test]
    async fn a_new_root_folder_compares_by_content_instead_of_by_records() {
        // A and B did their first sync at the same moment and each made a root folder. A's
        // wins from now on; B's first files went into the losing one.
        let root_a = backend();
        let root_b = backend();
        let a = Pc::with_backend(Rooted::new("root-a", &root_a), None);
        a.add(INBOX, "Aのタスク");
        assert_eq!(a.sync().await.outcome, RunOutcome::Done);
        let b_side = Rooted::new("root-b", &root_b);
        let b = Pc::with_backend(b_side.clone(), None);
        b.add(INBOX, "Bのタスク");
        b.create("Bの仕事");
        b.add("Bの仕事", "Bだけの予定");
        let r = b.sync().await;
        assert_eq!(r.uploaded.len(), 3, "{r:?}");
        assert_eq!(saved_state(&b).remote_root_id.as_deref(), Some("root-b"));

        b_side.switch("root-a", &root_a);
        let r = b.sync().await;
        assert_eq!(r.outcome, RunOutcome::Done, "{r:?}");
        // B's own project is not taken for deleted by the other PC: it goes up.
        assert!(r.archived_local.is_empty(), "{r:?}");
        assert!(b.has("Bの仕事.xlsx"));
        assert!(r.uploaded.contains(&"Bの仕事.xlsx".to_string()), "{r:?}");
        assert_eq!(root_a.get("Bの仕事.xlsx").unwrap(), b.file("Bの仕事.xlsx"));
        // B's inbox is not silently replaced: the remote one wins, B's stays as a copy.
        let copy = "受信トレイ (競合 2026-10-16 0930).xlsx";
        assert!(
            r.conflicts
                .contains(&(INBOX_FILE.to_string(), copy.to_string())),
            "{r:?}"
        );
        assert_eq!(b.titles(INBOX), ["Aのタスク"]);
        assert_eq!(titles_in(&b.file(copy)), ["Bのタスク"]);
        assert_eq!(saved_state(&b).remote_root_id.as_deref(), Some("root-a"));
        // From now on the records are about root-a: the files B uploaded meanwhile stay
        // put, and A does not lose its own.
        let r = b.sync().await;
        assert!(
            r.archived_local.is_empty() && r.conflicts.is_empty(),
            "{r:?}"
        );
        let r = a.sync().await;
        assert!(
            r.archived_local.is_empty() && r.conflicts.is_empty(),
            "{r:?}"
        );
        assert!(a.has("Bの仕事.xlsx"));
    }

    #[tokio::test]
    async fn the_first_run_only_stores_the_root_folder() {
        let remote = backend();
        let side = Rooted::new("root-a", &remote);
        let a = Pc::with_backend(side, None);
        a.create("p0");
        let r = a.sync().await;
        assert_eq!(r.outcome, RunOutcome::Done);
        assert_eq!(r.uploaded.len(), 3);
        let state = saved_state(&a);
        assert_eq!(state.remote_root_id.as_deref(), Some("root-a"));
        assert_eq!(state.files.len(), 3);
        assert!(idle(&a.sync().await));
    }

    #[tokio::test]
    async fn records_without_a_known_root_folder_are_not_trusted() {
        // Records saved before the root folder was noted (or by a backend that did not say):
        // nothing is archived on their word, everything is compared by content.
        let remote = backend();
        let a = Pc::new(&remote);
        a.create("p0");
        a.create("p1");
        a.sync().await;
        assert_eq!(saved_state(&a).remote_root_id, None);
        assert!(remote.remove("p1.xlsx"));
        a.engine
            .set_backend(Some(Rooted::new("root-a", &remote)), BackendKind::Nas, ROOT);
        let r = a.sync().await;
        assert_eq!(r.outcome, RunOutcome::Done, "{r:?}");
        assert!(r.archived_local.is_empty(), "{r:?}");
        assert_eq!(r.uploaded, ["p1.xlsx"]);
        assert_eq!(saved_state(&a).remote_root_id.as_deref(), Some("root-a"));
    }

    #[tokio::test]
    async fn an_emptied_root_folder_that_stayed_the_same_is_still_suspect() {
        let remote = backend();
        let a = Pc::with_backend(Rooted::new("root-a", &remote), None);
        a.create("p0");
        a.sync().await;
        for n in futures_names(&remote) {
            remote.remove(&n);
        }
        let r = a.sync().await;
        assert_eq!(r.outcome, RunOutcome::Suspect(Side::Remote));
        assert!(idle(&r));
        assert!(a.has("p0.xlsx"));
        assert_eq!(saved_state(&a).files.len(), 3);
    }

    /// The lock files an office suite leaves next to an open `name`, with the app the status
    /// names: Excel's owner file (the whole name, or with the first two characters replaced
    /// for a longer name) and LibreOffice's.
    fn lock_files(name: &str) -> Vec<(String, &'static str)> {
        let rest: String = name.chars().skip(2).collect();
        vec![
            (format!("~${name}"), "Excel"),
            (format!("~${rest}"), "Excel"),
            (format!(".~lock.{name}#"), "LibreOffice"),
        ]
    }

    fn open_in(pc: &Pc, lock: &str) {
        fs::write(pc.data.join(lock), b"owner").unwrap();
    }

    fn assert_open_notice(pc: &Pc, name: &str, app: &str) {
        let status = pc.engine.status();
        // Not an error: the file waits for the app to close it.
        assert_eq!(status.state, SyncPhase::Synced, "{status:?}");
        assert_eq!(
            status.message.as_deref(),
            Some(format!("「{name}」が {app} で開かれているため、閉じてから同期します。閉じても続くときは、データフォルダにある「~$」か「.~lock.」で始まるファイルを消してください").as_str())
        );
        assert!(status.pending >= 1);
    }

    #[tokio::test]
    async fn a_download_waits_while_the_workbook_is_open() {
        const LONG: &str = "週次ミーティング資料";
        let file = format!("{LONG}.xlsx");
        for (lock, app) in lock_files(&file) {
            let remote = backend();
            let a = Pc::new(&remote);
            a.create(LONG);
            a.sync().await;
            let b = Pc::new(&remote);
            b.sync().await;
            a.add(LONG, "Aの変更");
            a.sync().await;
            let before = b.file(&file);
            open_in(&b, &lock);
            let r = b.sync().await;
            assert_eq!(r.deferred, std::slice::from_ref(&file), "{lock}: {r:?}");
            assert!(r.downloaded.is_empty() && r.conflicts.is_empty(), "{lock}");
            assert_eq!(b.file(&file), before, "{lock}");
            assert_open_notice(&b, &file, app);
            // Closed: the next run brings it down.
            fs::remove_file(b.data.join(&lock)).unwrap();
            assert_eq!(
                b.sync().await.downloaded,
                std::slice::from_ref(&file),
                "{lock}"
            );
            assert_eq!(b.titles(LONG), ["Aの変更"]);
            assert_eq!(b.engine.status().message, None);
        }
    }

    #[tokio::test]
    async fn an_archive_after_a_remote_delete_waits_while_the_workbook_is_open() {
        for (lock, app) in lock_files("p1.xlsx") {
            let remote = backend();
            let a = Pc::new(&remote);
            a.create("p0");
            a.create("p1");
            a.sync().await;
            assert!(remote.remove("p1.xlsx"));
            open_in(&a, &lock);
            let r = a.sync().await;
            assert_eq!(r.deferred, ["p1.xlsx"], "{lock}: {r:?}");
            assert!(r.archived_local.is_empty(), "{lock}");
            assert!(a.has("p1.xlsx"), "{lock}");
            assert!(a.records().contains_key("p1.xlsx"), "{lock}");
            assert_open_notice(&a, "p1.xlsx", app);
        }
    }

    #[tokio::test]
    async fn a_conflict_that_replaces_the_local_side_waits_while_the_workbook_is_open() {
        for (lock, app) in lock_files(INBOX_FILE) {
            let remote = backend_at("2100-01-01T00:00:00");
            let (a, b) = two_pcs(&remote).await;
            a.add(INBOX, "Aの変更");
            b.add(INBOX, "Bの変更");
            a.sync().await;
            open_in(&b, &lock);
            let before = b.file(INBOX_FILE);
            let r = b.sync().await;
            assert_eq!(r.deferred, [INBOX_FILE], "{lock}: {r:?}");
            assert!(r.conflicts.is_empty(), "{lock}");
            assert_eq!(b.file(INBOX_FILE), before, "{lock}");
            assert!(conflict_events(&b).is_empty(), "{lock}");
            assert_open_notice(&b, INBOX_FILE, app);
        }
    }

    #[tokio::test]
    async fn a_mirror_waits_for_an_open_workbook() {
        for (lock, app) in lock_files(INBOX_FILE) {
            let remote = backend();
            let a = Pc::new(&remote);
            a.add(INBOX, "受信のタスク");
            a.create("p0");
            a.sync().await;
            wipe_local(&a);
            assert_eq!(a.sync().await.outcome, RunOutcome::Suspect(Side::Local));
            open_in(&a, &lock);
            let fresh = a.file(INBOX_FILE);
            let r = a.mirror(PlanMode::MirrorRemote).await;
            assert_eq!(r.deferred, [INBOX_FILE], "{lock}: {r:?}");
            assert_eq!(a.file(INBOX_FILE), fresh, "{lock}");
            assert!(a.has("p0.xlsx"), "{lock}");
            assert_open_notice(&a, INBOX_FILE, app);
        }
    }

    #[tokio::test]
    async fn another_workbooks_lock_file_does_not_hold_a_download_back() {
        let remote = backend();
        let (a, b) = two_pcs(&remote).await;
        a.add("仕事", "追加");
        a.sync().await;
        // Open: an unrelated workbook, and a file whose name only ends like this one.
        open_in(&b, "~$見積.xlsx");
        open_in(&b, ".~lock.他の仕事.xlsx#");
        let r = b.sync().await;
        assert_eq!(r.downloaded, ["仕事.xlsx"], "{r:?}");
        assert!(r.deferred.is_empty());
        assert_eq!(b.engine.status().message, None);
    }
}

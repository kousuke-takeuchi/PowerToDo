//! The sync engine's host for a process without a window: logs what the engine reports and
//! saves whatever its reloads left dirty.

use std::collections::BTreeSet;
use std::sync::{Mutex, MutexGuard};

use powertodo_core::error::{AppError, AppResult};
use powertodo_core::store::project_store::ProjectStore;
use powertodo_core::sync::{SyncHost, SyncStatusView};

use crate::service::Store;

const COMMON: &str = "_common";

pub(crate) fn locked(key: &str) -> AppError {
    AppError::Locked {
        message: format!(
            "「{key}」はほかの場所で変更されています。PowerToDo のアプリで確かめてください"
        ),
    }
}

/// What one pass of `save_pass` did.
pub struct SavePass {
    /// At least one file was written.
    pub saved: bool,
    /// The first failure among the files `own` accepts (a file held for an outside change, or a
    /// failed write).
    pub error: Option<AppError>,
}

/// Saves every dirty project and the common workbook. A file already held is skipped. A file
/// that changed on disk since it was read is held instead of overwritten; that fails the pass
/// only for the names `own` accepts. Failed writes always count.
pub fn save_pass(store: &mut ProjectStore, own: impl Fn(&str) -> bool) -> SavePass {
    let mut saved = false;
    let mut error: Option<AppError> = None;
    let mut names = store.dirty_projects();
    if store.common_dirty() {
        names.push(COMMON.to_string());
    }
    for name in names {
        if store.is_held(&name) {
            continue;
        }
        if store.changed_on_disk(&name) {
            store.hold(&name);
            if own(&name) && error.is_none() {
                error = Some(locked(&name));
            }
            continue;
        }
        let r = if name == COMMON {
            store.save_common()
        } else {
            store.save(&name)
        };
        match r {
            Ok(()) => saved = true,
            Err(e) => {
                if error.is_none() {
                    error = Some(e);
                }
            }
        }
    }
    SavePass { saved, error }
}

/// Saves every dirty project and the common workbook, holding the ones whose file changed on
/// disk. Returns the first error.
pub fn save_dirty(store: &mut ProjectStore) -> AppResult<()> {
    match save_pass(store, |_| true).error {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

pub struct HeadlessHost {
    store: Store,
    last_status: Mutex<Option<SyncStatusView>>,
}

impl HeadlessHost {
    pub fn new(store: Store) -> HeadlessHost {
        HeadlessHost {
            store,
            last_status: Mutex::new(None),
        }
    }

    pub fn last_status(&self) -> Option<SyncStatusView> {
        self.last_status
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn save_after_reload(&self, what: &str) {
        let mut guard = self.lock_store();
        if let Some(s) = guard.as_mut()
            && let Err(e) = save_dirty(s)
        {
            eprintln!(
                "save after sync failed ({what}): {}",
                crate::tools::kind_of(&e)
            );
        }
    }
}

impl SyncHost for HeadlessHost {
    fn lock_store(&self) -> MutexGuard<'_, Option<ProjectStore>> {
        self.store.lock().unwrap_or_else(|e| e.into_inner())
    }

    // Saves happen under the store lock, so none is ever in flight here.
    fn saving_keys(&self) -> BTreeSet<String> {
        BTreeSet::new()
    }

    fn status_changed(&self, status: &SyncStatusView) {
        eprintln!("sync: {:?}", status.state);
        *self.last_status.lock().unwrap_or_else(|e| e.into_inner()) = Some(status.clone());
    }

    fn conflict(&self, _file: &str, _conflict_file: &str) {
        eprintln!("sync conflict: 1 file");
    }

    fn projects_reloaded(&self, names: &[String]) {
        self.save_after_reload(&format!("{} projects reloaded", names.len()));
    }

    fn project_list_changed(&self, _common_reloaded: bool) {
        self.save_after_reload("project list changed");
    }

    fn project_archived(&self, _project: &str) {
        eprintln!("sync moved 1 project to archive/");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDateTime;
    use powertodo_core::domain::{Priority, TaskInput};
    use powertodo_core::store::paths::Paths;
    use std::sync::Arc;

    fn clock() -> NaiveDateTime {
        chrono::NaiveDate::from_ymd_opt(2026, 12, 10)
            .unwrap()
            .and_hms_opt(9, 0, 0)
            .unwrap()
    }

    fn input(title: &str) -> TaskInput {
        TaskInput {
            title: title.into(),
            section: None,
            priority: Some(Priority(2)),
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

    fn open() -> (tempfile::TempDir, Paths, ProjectStore) {
        let tmp = tempfile::tempdir().unwrap();
        let paths = Paths::new(tmp.path());
        let mut s = ProjectStore::open(paths.clone(), clock, true).unwrap();
        s.create_project("仕事", "#3b82f6").unwrap();
        save_dirty(&mut s).unwrap();
        (tmp, paths, s)
    }

    #[test]
    fn projects_reloaded_saves_what_is_dirty() {
        let (_tmp, paths, mut s) = open();
        s.add_task("仕事", input("unsaved")).unwrap();
        assert_eq!(s.dirty_projects(), vec!["仕事".to_string()]);
        let before = std::fs::read(paths.project("仕事").unwrap()).unwrap();
        let store: Store = Arc::new(Mutex::new(Some(s)));
        let host = HeadlessHost::new(store.clone());
        host.projects_reloaded(&["仕事".to_string()]);
        let g = store.lock().unwrap();
        assert!(g.as_ref().unwrap().dirty_projects().is_empty());
        drop(g);
        assert_ne!(
            std::fs::read(paths.project("仕事").unwrap()).unwrap(),
            before
        );
    }

    #[test]
    fn project_list_changed_saves_what_is_dirty() {
        let (_tmp, _paths, mut s) = open();
        s.create_project("家", "#22c55e").unwrap();
        s.add_task("家", input("unsaved")).unwrap();
        assert!(!s.dirty_projects().is_empty());
        let store: Store = Arc::new(Mutex::new(Some(s)));
        HeadlessHost::new(store.clone()).project_list_changed(true);
        let g = store.lock().unwrap();
        let s = g.as_ref().unwrap();
        assert!(s.dirty_projects().is_empty());
        assert!(!s.common_dirty());
    }

    #[test]
    fn status_is_kept_and_saving_keys_is_empty() {
        let (_tmp, _paths, s) = open();
        let host = HeadlessHost::new(Arc::new(Mutex::new(Some(s))));
        assert!(host.last_status().is_none());
        assert!(host.saving_keys().is_empty());
        let status = SyncStatusView {
            state: powertodo_core::sync::SyncPhase::Synced,
            last_synced: None,
            message: None,
            pending: 0,
            suspect: None,
            auth_rejected: false,
            paused: false,
        };
        host.status_changed(&status);
        assert_eq!(host.last_status(), Some(status));
    }

    #[test]
    fn save_dirty_holds_a_project_changed_on_disk_and_returns_locked() {
        let (_tmp, paths, mut s) = open();
        s.add_task("仕事", input("unsaved")).unwrap();
        // Another writer replaces the file behind the store.
        let other = tempfile::tempdir().unwrap();
        let mut o = ProjectStore::open(Paths::new(other.path()), clock, true).unwrap();
        o.create_project("仕事", "#3b82f6").unwrap();
        o.add_task("仕事", input("from outside")).unwrap();
        o.save("仕事").unwrap();
        let dst = paths.project("仕事").unwrap();
        std::fs::copy(Paths::new(other.path()).project("仕事").unwrap(), &dst).unwrap();
        let outside = std::fs::read(&dst).unwrap();

        let e = save_dirty(&mut s).unwrap_err();
        assert!(matches!(e, AppError::Locked { .. }));
        assert!(s.is_held("仕事"));
        assert_eq!(s.dirty_projects(), vec!["仕事".to_string()]);
        assert_eq!(std::fs::read(&dst).unwrap(), outside);
        // A second pass skips the held project quietly.
        save_dirty(&mut s).unwrap();
    }

    #[test]
    fn a_held_project_fails_the_pass_only_for_its_own_names() {
        let (_tmp, paths, mut s) = open();
        s.add_task("仕事", input("unsaved")).unwrap();
        std::fs::write(paths.project("仕事").unwrap(), b"changed").unwrap();
        let pass = save_pass(&mut s, |n| n != "仕事");
        assert!(pass.error.is_none() && !pass.saved);
        assert!(s.is_held("仕事"));
    }
}

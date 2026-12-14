# Productivity and Karma (Plan 1) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Record every completion in a synced log, and show Todoist-style productivity (daily and weekly goals, streaks, karma points, levels) on desktop and iPhone.

**Architecture:** Each completion appends one JSON line to `_activity/<device>.jsonl` in the data folder. The file is synced like `_comments/`. A pure Rust module computes the points, goals, streaks and levels from all lines plus the shared productivity settings (rows of the common workbook). One command returns the summary to the screens. Nothing is stored that can be recomputed.

**Tech Stack:** Rust (powertodo-core store and domain, Tauri commands, sync engine with WebDAV and Google Drive backends), React + TypeScript, `node --test`, Storybook.

**Spec:** `docs/superpowers/specs/2026-12-14-productivity-health-design.md` (approved 2026-12-14), sections 1.1, 2, 3.1, 4, 5 (plan 1). Approved designs: `design/opendesign/screens/D-19.html`, `M-19.html`, `M-19b.html`, `M-19c.html`, `M-20.html`, `M-21.html`. Research: `docs/internal/research/2026-12-14-todoist-productivity.md`.

## Global Constraints

- The xlsx files stay the source of truth for tasks. The activity log and the productivity settings never change a task.
- Activity log: `_activity/<device>.jsonl`, one file per device, synced "the same way as `_comments`". Old versions ignore the unknown folder.
- One line holds: time, device, project, task No., task name, weight, estimate, due, on time or not, recurring or not, undo or not. An undo adds a line; nothing is deleted.
- First run: import the completed tasks that the xlsx files already hold, once, from 完了日時.
- Points of one completion: `1 + weight (unset = 1) + 1 if on time + one point per 30 minutes of estimate (rounded down, at most 4; unset = 0)`.
- Goals: daily and weekly counts, defaults 5 and 25. 0 turns that goal off, and an off goal always counts as met. A day or week that meets its goal earns a bonus.
- Streaks: consecutive days (weeks) that met the goal. Days off (weekdays) neither add nor remove points and are not counted in the daily streak (they do not break it). Vacation mode: missing a goal affects neither streaks nor points.
- Penalty: a day with an open task 4 or more days past due loses 30 points, once a day. Not on days off, not during vacation. Points never go below 0.
- Levels (Todoist names and limits): 0-499 初心者, 500-2499 新米, 2500-4999 中級者, 5000-7499 プロフェッショナル, 7500-9999 エキスパート, 10000-19999 マスター, 20000-49999 グランド マスター, 50000 以上 達人.
- Points are computed from the log every time, never stored.
- The productivity settings are shared through the common workbook's 設定 rows.
- Screen text is Todoist's Japanese text (see the research note) and does not change with progress.
- User-facing text in Japanese. Identifiers, comments, commit messages in English. No `Co-Authored-By` or any AI attribution line in commits.
- Desktop (macOS, Windows, Linux) and iOS. Pure screen logic in `.ts` files tested with `node --test`.
- Docs change in the same commit as the behavior (`docs/03-desktop.md`, `docs/04-iphone.md`, `docs/internal/data-model.md`). Screen images are re-captured from Storybook (`npm run capture:docs`) with invented data only.

## Decisions taken in this plan (the spec leaves them open)

- **Bonus amounts:** +5 points for a day that meets the daily goal, +20 for a week that meets the weekly goal. A goal set to 0 earns no bonus (it is "met" only so it never breaks a streak).
- **Days off apply to all of history**, as the spec says points are recomputed with the current rules. Vacation mode is different: it is recorded as dated on/off lines in the log, so turning it on does not erase past penalties.
- **Karma off** (「カルマを使用」 off): the summary has no points, the karma tab and the level row are hidden, and missed goals do not break streaks.
- **Penalties are only recorded on days the app runs.** The check runs with the scheduler tick and writes at most one penalty line per date (the id is `penalty-<date>`, so several devices merge to one).
- **A completion done on a day off earns no points** (help: 「カルマの増減は平日のみ」), but it is still counted in the charts and the goal of the week.
- **"On time"** means completed on or before the due date. A task without a due date gets no on-time point.
- **The celebration** (「目標達成のお祝い」 on) is the existing note toast with 「1日のゴールを達成しました」 or 「1週間のゴールを達成しました」 when a completion makes today's or this week's count reach the goal. Todoist's exact wording is not known.
- **No points for adding tasks or for advanced features.** The spec's rule is completions only.
- **The undo of a recurring completion** is recorded only when this run of the app recorded the completion (in-memory map). Other reopenings look up the latest open "done" line of that task.

## Review Focus

1. A task completed, reopened and completed again: counts once, not twice and not zero (Task 2 tests).
2. Two devices completing tasks while offline, then syncing: both devices' lines appear on both, and the import file written by both merges without duplicates (Task 3 tests).
3. Weekly streak around the week start setting (`週の開始` = sun): weeks begin on Sunday everywhere in the summary (Task 5 tests).
4. An old app version saving the common workbook: the new productivity rows survive (kept as unknown rows) (Task 4 tests).
5. A day off inside a daily streak, and today not yet met: the streak neither breaks nor counts those days (Task 5 tests).

## File Structure

| File | Responsibility |
|---|---|
| `src-tauri/core/src/store/activity.rs` (new) | Line format, read all files, append, import once, file name rules |
| `src-tauri/core/src/store/paths.rs` | `activity_dir()`; `AppSettings.device_id` |
| `src-tauri/core/src/store/project_store.rs` | Record completions and reopenings in `mutate`; device id; penalty check |
| `src-tauri/core/src/store/common_book.rs` | `ProductivitySettings` rows |
| `src-tauri/core/src/domain/karma.rs` (new) | Pure: points, goals, streaks, levels, trend, updates, charts |
| `src-tauri/core/src/sync/{backend,engine,webdav}.rs`, `src-tauri/src/sync/gdrive.rs` | Sync of `_activity/` |
| `src-tauri/src/commands/productivity.rs` (new) | `productivity_summary`, `productivity_settings`, `set_productivity_settings` |
| `src-tauri/src/scheduler/mod.rs` | Penalty check on tick |
| `src/api/client.ts`, `src/api/types.ts` (or the file that holds DTO types) | Types and calls |
| `src/app/productivity.ts` (new) | Pure formatting for the screens (labels, bar widths, ring fraction) |
| `src/views/Productivity.tsx` (new) | D-19 dialog: tabs, settings pane, levels pane |
| `src/views/mobile/MobileProductivity.tsx` (new) | M-19, M-19b, M-19c, M-20, M-21 |
| `src/views/Sidebar.tsx`, `src/views/mobile/MobileBrowse.tsx` | Entry points |

---

### Task 1: Activity log store and device id

**Files:**
- Create: `src-tauri/core/src/store/activity.rs`
- Modify: `src-tauri/core/src/store/mod.rs` (add `pub mod activity;`)
- Modify: `src-tauri/core/src/store/paths.rs` (`activity_dir`, `AppSettings.device_id`)
- Modify: `docs/internal/data-model.md` (new section 「完了の記録 (`_activity/`)」)

**Interfaces:**
- Produces:
  - `pub const ACTIVITY_DIR: &str = "_activity";`
  - `Paths::activity_dir(&self) -> PathBuf`
  - `AppSettings.device_id: Option<String>` (serde default, skipped when None) and `pub fn ensure_device_id(&mut self) -> bool` (true when it made one)
  - `pub enum Op { Done, Undo, Penalty, Vacation }` serialized lowercase as `"op"`
  - `pub struct Entry { id: String, op: Op, at: NaiveDateTime, device: String, project: Option<String>, no: Option<u32>, title: Option<String>, weight: Option<u8>, estimate: Option<u32>, due: Option<NaiveDate>, on_time: Option<bool>, recurring: Option<bool>, of: Option<String>, on: Option<bool> }` (all pub, `skip_serializing_if = "Option::is_none"`)
  - `pub fn append(paths: &Paths, device: &str, entries: &[Entry]) -> AppResult<()>`
  - `pub fn read_all(paths: &Paths) -> AppResult<Vec<Entry>>` (every `*.jsonl` in the folder, merged by id, sorted by `at` then id; unreadable lines skipped)
  - `pub fn import_once(paths: &Paths, device: &str, books: &[(String, &ProjectBook)]) -> AppResult<bool>` (writes `_activity/import.jsonl` when the folder has no `*.jsonl`; returns true when it wrote)
  - `pub fn done_entry(id: String, at: NaiveDateTime, device: &str, project: &str, t: &Task, recurring: bool) -> Entry`

- [ ] **Step 1: Write the failing tests** (in `activity.rs`, `#[cfg(test)] mod tests`, using `tempfile::tempdir()` like `comments.rs` tests)

```rust
#[test]
fn append_then_read_round_trips_and_sorts_by_time() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::new(dir.path());
    let a = Entry::penalty(dt("2026-12-10T09:00"), "dev-a");
    let mut b = Entry::penalty(dt("2026-12-09T09:00"), "dev-b");
    b.id = "x".into();
    append(&paths, "dev-a", &[a.clone()]).unwrap();
    append(&paths, "dev-b", &[b.clone()]).unwrap();
    let all = read_all(&paths).unwrap();
    assert_eq!(all, vec![b, a]);
}

#[test]
fn the_same_id_in_two_files_is_read_once() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::new(dir.path());
    let p = Entry::penalty(dt("2026-12-10T09:00"), "dev-a");
    append(&paths, "dev-a", &[p.clone()]).unwrap();
    append(&paths, "dev-b", &[Entry { device: "dev-b".into(), ..p.clone() }]).unwrap();
    assert_eq!(read_all(&paths).unwrap().len(), 1);
}

#[test]
fn unknown_and_broken_lines_are_skipped() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::new(dir.path());
    std::fs::create_dir_all(paths.activity_dir()).unwrap();
    std::fs::write(
        paths.activity_dir().join("dev-a.jsonl"),
        "not json\n{\"id\":\"1\",\"op\":\"later\",\"at\":\"2026-12-10T09:00:00\",\"device\":\"a\"}\n",
    )
    .unwrap();
    assert!(read_all(&paths).unwrap().is_empty());
}

#[test]
fn import_runs_once_with_ids_that_do_not_depend_on_the_device() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::new(dir.path());
    let mut book = ProjectBook::default();
    let mut t = Task::new(3, "資料");
    t.progress = 100;
    t.completed_at = Some(dt("2026-12-01T10:00"));
    book.tasks.push(t);
    assert!(import_once(&paths, "dev-a", &[("仕事".into(), &book)]).unwrap());
    assert!(!import_once(&paths, "dev-b", &[("仕事".into(), &book)]).unwrap());
    let all = read_all(&paths).unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].id, "import-仕事-3-2026-12-01T10:00:00");
}

#[test]
fn a_missing_folder_reads_as_empty() {
    let dir = tempfile::tempdir().unwrap();
    assert!(read_all(&Paths::new(dir.path())).unwrap().is_empty());
}
```

Add to `paths.rs` tests:

```rust
#[test]
fn device_id_is_made_once_and_kept() {
    let mut s = AppSettings::default();
    assert!(s.ensure_device_id());
    let id = s.device_id.clone().unwrap();
    assert_eq!(id.len(), 16);
    assert!(!s.ensure_device_id());
    assert_eq!(s.device_id.as_deref(), Some(id.as_str()));
}
```

Use the existing test helpers of the store for `dt` and `Task::new` if they exist (`grep -n "fn dt(" src-tauri/core/src/store/*.rs`); otherwise add a local `fn dt(s: &str) -> NaiveDateTime { NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M").unwrap() }` and build the `Task` with the constructor the other store tests use.

- [ ] **Step 2: Run them to see them fail**

Run: `cd src-tauri && CARGO_INCREMENTAL=0 cargo test -p powertodo-core activity`
Expected: compile errors (`activity` module missing).

- [ ] **Step 3: Implement**

```rust
//! The completion log (spec 生産性 §1.1): `_activity/<device>.jsonl`, one JSON object per line.
//! Each device writes only its own file; `import.jsonl` holds the one-time import from the
//! workbooks. Lines are merged by `id` (the same rule as `_comments`), so a line written by two
//! devices with one id is read once.

use std::collections::BTreeMap;
use std::io::Write;

use chrono::{NaiveDate, NaiveDateTime};
use serde::{Deserialize, Serialize};

use crate::domain::model::Task;
use crate::error::AppResult;
use crate::store::paths::Paths;
use crate::store::project_book::ProjectBook;

pub const ACTIVITY_DIR: &str = "_activity";
pub const IMPORT_FILE: &str = "import.jsonl";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Op {
    Done,
    Undo,
    Penalty,
    Vacation,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub id: String,
    pub op: Op,
    #[serde(with = "at_format")]
    pub at: NaiveDateTime,
    pub device: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub no: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimate: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due: Option<NaiveDate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_time: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recurring: Option<bool>,
    /// The id of the `done` line an `undo` cancels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub of: Option<String>,
    /// Vacation mode turned on (`true`) or off (`false`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<bool>,
}

mod at_format {
    use chrono::NaiveDateTime;
    use serde::{Deserialize, Deserializer, Serializer};
    const F: &str = "%Y-%m-%dT%H:%M:%S";
    pub fn serialize<S: Serializer>(v: &NaiveDateTime, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&v.format(F).to_string())
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<NaiveDateTime, D::Error> {
        let s = String::deserialize(d)?;
        NaiveDateTime::parse_from_str(&s, F).map_err(serde::de::Error::custom)
    }
}

impl Entry {
    fn bare(id: String, op: Op, at: NaiveDateTime, device: &str) -> Self {
        Entry {
            id,
            op,
            at,
            device: device.to_string(),
            project: None,
            no: None,
            title: None,
            weight: None,
            estimate: None,
            due: None,
            on_time: None,
            recurring: None,
            of: None,
            on: None,
        }
    }

    /// One per date: the id is the date, so two devices' penalty lines for a day merge to one.
    pub fn penalty(at: NaiveDateTime, device: &str) -> Self {
        Entry::bare(format!("penalty-{}", at.date()), Op::Penalty, at, device)
    }

    pub fn vacation(id: String, at: NaiveDateTime, device: &str, on: bool) -> Self {
        Entry { on: Some(on), ..Entry::bare(id, Op::Vacation, at, device) }
    }

    pub fn undo(id: String, at: NaiveDateTime, device: &str, of: &Entry) -> Self {
        Entry {
            project: of.project.clone(),
            no: of.no,
            of: Some(of.id.clone()),
            ..Entry::bare(id, Op::Undo, at, device)
        }
    }
}

pub fn done_entry(id: String, at: NaiveDateTime, device: &str, project: &str, t: &Task, recurring: bool) -> Entry {
    Entry {
        project: Some(project.to_string()),
        no: Some(t.no),
        title: Some(t.title.clone()),
        weight: t.weight,
        estimate: t.estimate_minutes,
        due: t.due,
        on_time: Some(t.due.is_some_and(|d| at.date() <= d)),
        recurring: Some(recurring),
        ..Entry::bare(id, Op::Done, at, device)
    }
}

fn file_of(paths: &Paths, device: &str) -> std::path::PathBuf {
    paths.activity_dir().join(format!("{device}.jsonl"))
}

pub fn append(paths: &Paths, device: &str, entries: &[Entry]) -> AppResult<()> {
    if entries.is_empty() {
        return Ok(());
    }
    std::fs::create_dir_all(paths.activity_dir())?;
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(file_of(paths, device))?;
    let mut buf = String::new();
    for e in entries {
        buf.push_str(&serde_json::to_string(e).expect("an Entry always serializes"));
        buf.push('\n');
    }
    f.write_all(buf.as_bytes())?;
    Ok(())
}

pub fn read_all(paths: &Paths) -> AppResult<Vec<Entry>> {
    let dir = paths.activity_dir();
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut by_id: BTreeMap<String, Entry> = BTreeMap::new();
    for item in std::fs::read_dir(&dir)? {
        let path = item?.path();
        if path.extension().and_then(|e| e.to_str()) != Some("jsonl") {
            continue;
        }
        let text = std::fs::read_to_string(&path)?;
        for line in text.lines() {
            if let Ok(e) = serde_json::from_str::<Entry>(line) {
                by_id.entry(e.id.clone()).or_insert(e);
            }
        }
    }
    let mut all: Vec<Entry> = by_id.into_values().collect();
    all.sort_by(|a, b| a.at.cmp(&b.at).then_with(|| a.id.cmp(&b.id)));
    Ok(all)
}

pub fn import_once(paths: &Paths, device: &str, books: &[(String, &ProjectBook)]) -> AppResult<bool> {
    let dir = paths.activity_dir();
    let has_any = dir.is_dir()
        && std::fs::read_dir(&dir)?
            .filter_map(Result::ok)
            .any(|e| e.path().extension().and_then(|x| x.to_str()) == Some("jsonl"));
    if has_any {
        return Ok(false);
    }
    let mut entries = Vec::new();
    for (project, book) in books {
        for t in &book.tasks {
            if let (100, Some(at)) = (t.progress, t.completed_at) {
                let id = format!("import-{project}-{}-{}", t.no, at.format("%Y-%m-%dT%H:%M:%S"));
                entries.push(done_entry(id, at, device, project, t, false));
            }
        }
    }
    std::fs::create_dir_all(&dir)?;
    let mut text = String::new();
    for e in &entries {
        text.push_str(&serde_json::to_string(e).expect("an Entry always serializes"));
        text.push('\n');
    }
    std::fs::write(dir.join(IMPORT_FILE), text)?;
    Ok(true)
}
```

Adapt the `use` paths and the `?` on `std::io::Error` to the crate's real error type (`grep -n "impl From<std::io::Error>" src-tauri/core/src/error.rs`). Use the real field names of `Task` (`weight`, `estimate_minutes`, `due`, `progress`, `completed_at`, `no`, `title`) as defined in `core/src/domain/model.rs`.

In `paths.rs`:

```rust
pub fn activity_dir(&self) -> PathBuf {
    self.root.join(crate::store::activity::ACTIVITY_DIR)
}
```

(use the real root field name of `Paths`), and in `AppSettings`:

```rust
/// This device's name in the completion log (`_activity/<id>.jsonl`). Made once, per device.
#[serde(default, skip_serializing_if = "Option::is_none")]
pub device_id: Option<String>,
```

```rust
impl AppSettings {
    pub fn ensure_device_id(&mut self) -> bool {
        if self.device_id.is_some() {
            return false;
        }
        self.device_id = Some(format!("{:016x}", rand::random::<u64>()));
        true
    }
}
```

Add the field to the `Default` impl and to any struct literal of `AppSettings` the compiler points at.

- [ ] **Step 4: Run the tests**

Run: `cd src-tauri && CARGO_INCREMENTAL=0 cargo test -p powertodo-core activity paths`
Expected: PASS.

- [ ] **Step 5: Docs.** In `docs/internal/data-model.md`, after the `_comments/` section, add 「完了の記録 (`_activity/`)」: the file names (`<端末ID>.jsonl`, `import.jsonl`), a table of the keys with their meaning, the merge rule (one line per `id`), the `op` values (`done`, `undo`, `penalty`, `vacation`), and that old versions do not touch the folder. In 「アプリのデータの場所 (端末ごと)」 add `device_id`.

- [ ] **Step 6: Commit**

```bash
git add src-tauri/core/src/store/activity.rs src-tauri/core/src/store/mod.rs src-tauri/core/src/store/paths.rs docs/internal/data-model.md
git commit -m "feat(core): completion log in _activity with a per-device id"
```

---

### Task 2: Record completions in the store

**Files:**
- Modify: `src-tauri/core/src/store/project_store.rs` (`mutate`, `complete_task_with`, new fields and methods)
- Modify: `src-tauri/src/commands/mod.rs` (set the device on open, run the import, ensure the id in settings)
- Modify: `src-tauri/mcp/src/` (the place that opens `ProjectStore`): `store.set_activity_device(Some("mcp".into()))`

**Interfaces:**
- Consumes: Task 1 (`activity::{append, read_all, import_once, done_entry, Entry}`, `AppSettings::ensure_device_id`).
- Produces:
  - `ProjectStore::set_activity_device(&mut self, device: Option<String>)` (None = record nothing; tests and old callers)
  - `ProjectStore::import_activity_once(&self) -> AppResult<bool>`
  - `ProjectStore::record_penalty_if_due(&self, settings: &ProductivitySettings) -> AppResult<bool>` is added in Task 6, not here.

The recording rule: inside `mutate`, take a snapshot `BTreeMap<u32, bool>` (task No. to "completed", i.e. `progress == 100`) of the book before `f`. After `f` succeeds, for each task in the book after: `false -> true` makes a `done` line; `true -> false` makes an `undo` line for the latest open `done` of that task. A recurring completion keeps `progress == 0`, so `complete_task_with` sets a flag that `mutate` reads (`self.pending_recurring = Some(no)`) and makes a `done` line with `recurring: true`. Lines are appended right away with `activity::append`; a failure is logged with `eprintln!` (or the crate's log macro) and never fails the edit. Reloads from sync do not go through `mutate`, so another device's completions are never recorded twice.

The undo lookup: `self.last_done: BTreeMap<(String, u32), Entry>` filled when this run writes a `done`. On a miss, read `activity::read_all` and take the latest `done` of `(project, no)` that no `undo` cancels.

- [ ] **Step 1: Write the failing tests** (in `project_store.rs` tests; use the existing `fixed_now` / temp-folder helpers there)

```rust
#[test]
fn completing_writes_one_done_line() {
    let (dir, mut s) = store_with_task("仕事", "資料");
    s.set_activity_device(Some("dev-a".into()));
    s.complete_task("仕事", 1, true).unwrap();
    let all = activity::read_all(&Paths::new(dir.path())).unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].op, activity::Op::Done);
    assert_eq!(all[0].project.as_deref(), Some("仕事"));
    assert_eq!(all[0].no, Some(1));
}

#[test]
fn complete_reopen_complete_leaves_one_open_done() {
    let (dir, mut s) = store_with_task("仕事", "資料");
    s.set_activity_device(Some("dev-a".into()));
    s.complete_task("仕事", 1, true).unwrap();
    s.complete_task("仕事", 1, false).unwrap();
    s.complete_task("仕事", 1, true).unwrap();
    let all = activity::read_all(&Paths::new(dir.path())).unwrap();
    let ops: Vec<_> = all.iter().map(|e| e.op).collect();
    assert_eq!(ops, vec![activity::Op::Done, activity::Op::Undo, activity::Op::Done]);
    assert_eq!(all[1].of.as_deref(), Some(all[0].id.as_str()));
}

#[test]
fn a_patch_to_100_percent_is_a_completion_too() {
    let (dir, mut s) = store_with_task("仕事", "資料");
    s.set_activity_device(Some("dev-a".into()));
    s.update_task("仕事", 1, TaskPatch { progress: Some(100), ..Default::default() }).unwrap();
    assert_eq!(activity::read_all(&Paths::new(dir.path())).unwrap().len(), 1);
}

#[test]
fn completing_a_parent_records_its_open_subtasks() {
    let (dir, mut s) = store_with_parent_and_child("仕事");
    s.set_activity_device(Some("dev-a".into()));
    s.complete_task("仕事", 1, true).unwrap();
    assert_eq!(activity::read_all(&Paths::new(dir.path())).unwrap().len(), 2);
}

#[test]
fn a_recurring_completion_is_recorded_as_recurring() {
    let (dir, mut s) = store_with_recurring_task("仕事", "every day");
    s.set_activity_device(Some("dev-a".into()));
    s.complete_task("仕事", 1, true).unwrap();
    let all = activity::read_all(&Paths::new(dir.path())).unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].recurring, Some(true));
}

#[test]
fn without_a_device_nothing_is_recorded() {
    let (dir, mut s) = store_with_task("仕事", "資料");
    s.complete_task("仕事", 1, true).unwrap();
    assert!(activity::read_all(&Paths::new(dir.path())).unwrap().is_empty());
}
```

Write the small helpers (`store_with_task`, `store_with_parent_and_child`, `store_with_recurring_task`) on top of the store test helpers that already exist in the file (`grep -n "fn fixed_now\|fn new_store\|tempdir" src-tauri/core/src/store/project_store.rs | head`). Use the real `rrule` text format the recurrence tests use.

- [ ] **Step 2: Run them to see them fail**

Run: `cd src-tauri && CARGO_INCREMENTAL=0 cargo test -p powertodo-core project_store::tests::complet`
Expected: compile errors (`set_activity_device` missing).

- [ ] **Step 3: Implement** the fields (`activity_device: Option<String>`, `last_done`, `pending_recurring: Option<u32>`), `set_activity_device`, `import_activity_once` (collects `(name, &book)` of every loaded book and calls `activity::import_once`), the snapshot and diff in `mutate`, and the flag in the recurring branch of `complete_task_with`. Ids come from `crate::store::comments::new_id(now_ms)` with `now_ms` from `ctx.now` (`ctx.now.and_utc().timestamp_millis() as u64`).

- [ ] **Step 4: Wire the app.** Where the app loads `AppSettings` at start, call `ensure_device_id()` and save when it returns true. Where it opens the store (`commands/mod.rs` near the `ProjectStore::open` calls at lines ≈882 and ≈965), call `set_activity_device(settings.device_id.clone())` and then `import_activity_once()` (log a failure, do not stop). In the MCP server, after it opens the store, call `set_activity_device(Some("mcp".into()))`.

- [ ] **Step 5: Run the tests**

Run: `cd src-tauri && CARGO_INCREMENTAL=0 cargo test --workspace --no-fail-fast`
Expected: all pass except the known `store::watcher::tests::batches_are_delivered_after_quiet_period`.

- [ ] **Step 6: Commit**

```bash
git add src-tauri/core/src/store/project_store.rs src-tauri/src src-tauri/mcp/src
git commit -m "feat: record completions and reopenings in the activity log"
```

---

### Task 3: Sync `_activity/`

**Files:**
- Modify: `src-tauri/core/src/sync/backend.rs` (trait methods, `MemoryBackend`)
- Modify: `src-tauri/core/src/sync/webdav.rs`
- Modify: `src-tauri/src/sync/gdrive.rs`
- Modify: `src-tauri/core/src/sync/engine.rs` (`sync_activity` pass, record keys `_activity/<leaf>`)
- Modify: `docs/internal/architecture.md` (one line in the list of synced folders)

**Interfaces:**
- Consumes: `activity::ACTIVITY_DIR`, `crate::store::comments::merge`.
- Produces (mirroring the comment methods exactly):
  - `fn list_activity(&self) -> BoxFut<'_, Option<Vec<RemoteFile>>>` (default `Box::pin(async { Ok(None) })` like `list_comments`)
  - `fn upload_activity<'a>(&'a self, name: &'a str, existing: Option<&'a RemoteFile>, bytes: Vec<u8>) -> BoxFut<'a, RemoteFile>`
  - `SyncHost::activity_changed(&self, _files: &[String]) {}` (default no-op)
  - `SyncReport.activity: Vec<String>`

The pass is `sync_comments` without the project gate and without archiving: a file gone from one side is uploaded or downloaded again (the log never deletes); a change on both sides is merged with `comments::merge` and written to both. Copy `sync_comments` (engine.rs ≈1728-1890) as `sync_activity`, then:
- drop the `waiting` project check,
- map `Action::ArchiveRemote` and `Action::ArchiveLocal` to "upload the local file" and "download the remote file" (the log is never archived),
- use `ACTIVITY_KEY_PREFIX = "_activity/"`,
- call it from the same place that calls `sync_comments`, right after it.

WebDAV: `ACTIVITY_SUB = "_activity"`, `activity_url()`, `list_activity_files()`, `in_activity()` copied from the comment helpers. Google Drive: the same as its comment functions with the folder name `_activity`.

- [ ] **Step 1: Write the failing tests** in `engine.rs` tests, next to `comments_on_both_pcs_are_merged` (copy its setup):

```rust
#[tokio::test]
async fn activity_on_both_pcs_is_merged_without_duplicates() {
    // PC A and PC B each write their own file and both write import.jsonl with the same lines.
    // After A syncs, B syncs, A syncs again: both folders hold dev-a.jsonl, dev-b.jsonl and one
    // import.jsonl whose lines are the union (no line twice).
}

#[tokio::test]
async fn a_wiped_remote_activity_folder_is_filled_again() {
    // Like a_wiped_remote_comments_folder_is_filled_again, with MemoryBackend::wipe_activity().
}

#[tokio::test]
async fn an_activity_file_missing_on_one_side_is_never_archived() {
    // Delete dev-a.jsonl locally after a sync; the next sync downloads it again and the
    // backend's archived() list stays empty.
}
```

Fill each body from the comment test it names: same `MemoryBackend`, same two temp folders, `activity::append` instead of the comment writer, and assertions on `std::fs::read_to_string(dir.join("_activity/..."))` and `backend.archived()`.

Add the matching tests in `webdav.rs` (listing `_activity` with the fake server the comment listing tests use) and in `gdrive.rs` (its comment tests' pattern).

- [ ] **Step 2: Run them to see them fail**

Run: `cd src-tauri && CARGO_INCREMENTAL=0 cargo test --workspace activity`
Expected: compile errors.

- [ ] **Step 3: Implement** as described above.

- [ ] **Step 4: Run the whole suite**

Run: `cd src-tauri && CARGO_INCREMENTAL=0 cargo test --workspace --no-fail-fast`
Expected: all pass except the known watcher test.

- [ ] **Step 5: Commit**

```bash
git add src-tauri/core/src/sync src-tauri/src/sync/gdrive.rs docs/internal/architecture.md
git commit -m "feat(sync): sync the _activity log on NAS and Google Drive"
```

---

### Task 4: Shared productivity settings

**Files:**
- Modify: `src-tauri/core/src/store/common_book.rs`
- Modify: `src-tauri/core/src/store/project_store.rs` (getter and setter that write the common book and a vacation line)
- Modify: `docs/internal/data-model.md` (rows of 設定)

**Interfaces:**
- Produces:

```rust
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProductivitySettings {
    pub karma: bool,            // 「カルマを使用」, default true
    pub daily_goal: u32,        // default 5, 0 = off
    pub weekly_goal: u32,       // default 25, 0 = off
    pub celebrate: bool,        // 「目標達成のお祝い」, default true
    pub days_off: Vec<u8>,      // weekdays, 1 = Monday .. 7 = Sunday; default [6, 7]
    pub vacation: bool,         // default false
}
```

  - `CommonBook.productivity: ProductivitySettings`
  - rows (key → value): `カルマを使用` → `はい`/`いいえ`, `1日のゴール` → number, `1週間のゴール` → number, `目標達成のお祝い` → `はい`/`いいえ`, `休みの曜日` → e.g. `土,日` (empty = none), `バケーションモード` → `はい`/`いいえ`. Use the file's `YES`/`NO` constants.
  - `ProjectStore::productivity_settings(&self) -> ProductivitySettings`
  - `ProjectStore::set_productivity_settings(&mut self, s: ProductivitySettings) -> AppResult<()>`: sets `common_dirty`; when `vacation` changes and a device is set, appends `Entry::vacation(new_id, now, device, s.vacation)`.

- [ ] **Step 1: Write the failing tests** (in `common_book.rs` tests, next to `common_book_keeps_unknown_settings_and_columns`)

```rust
#[test]
fn productivity_settings_round_trip() {
    let mut book = sample_book();
    book.productivity = ProductivitySettings {
        karma: false, daily_goal: 3, weekly_goal: 0, celebrate: false, days_off: vec![3, 7], vacation: true,
    };
    let back = round_trip(&book);
    assert_eq!(back.productivity, book.productivity);
}

#[test]
fn productivity_settings_default_when_missing_or_unreadable() {
    let book = read_with_settings_rows(&[("1日のゴール", "たくさん"), ("休みの曜日", "土,x")]);
    assert_eq!(book.productivity.daily_goal, 5);
    assert_eq!(book.productivity.days_off, vec![6]);
    assert_eq!(book.productivity.weekly_goal, 25);
}

#[test]
fn an_old_version_keeps_the_productivity_rows() {
    // An old version reads the new rows as unknown pairs and writes them back as they were.
    let mut book = sample_book();
    book.productivity.daily_goal = 7;
    let bytes = write_to_bytes(&book);
    let as_old = read_rows_as_unknown(&bytes); // the 設定 rows as (key, value) pairs
    assert!(as_old.contains(&("1日のゴール".to_string(), "7".to_string())));
}
```

Use the helpers the existing common book tests use (`grep -n "fn sample\|fn round_trip\|tempdir" src-tauri/core/src/store/common_book.rs | head`). If no helper reads the raw rows, read them with `calamine` the way `sheet_rows` does.

- [ ] **Step 2: Run them to see them fail**

Run: `cd src-tauri && CARGO_INCREMENTAL=0 cargo test -p powertodo-core common_book`
Expected: compile errors.

- [ ] **Step 3: Implement.** Add the constants, the match arms in the read loop (unreadable values keep the default and are not added to `extra_settings`), the known-key arm that skips duplicates, and the rows in `known` when writing. Weekday names: `月火水木金土日` mapped to 1..7.

- [ ] **Step 4: Run the tests**

Run: `cd src-tauri && CARGO_INCREMENTAL=0 cargo test -p powertodo-core`
Expected: all pass except the known watcher test.

- [ ] **Step 5: Docs and commit.** Add the six rows to the 設定 table of `docs/internal/data-model.md`.

```bash
git add src-tauri/core/src/store docs/internal/data-model.md
git commit -m "feat(core): shared productivity settings in the common workbook"
```

---

### Task 5: Karma and productivity calculation (pure)

**Files:**
- Create: `src-tauri/core/src/domain/karma.rs`
- Modify: `src-tauri/core/src/domain/mod.rs`

**Interfaces:**
- Consumes: `activity::{Entry, Op}`, `ProductivitySettings`, `week_start: &str` (`"mon"`/`"sun"` from the common settings).
- Produces:

```rust
pub const LEVELS: [(u32, &str); 8] = [
    (0, "初心者"), (500, "新米"), (2500, "中級者"), (5000, "プロフェッショナル"),
    (7500, "エキスパート"), (10000, "マスター"), (20000, "グランド マスター"), (50000, "達人"),
];
pub const DAY_BONUS: i64 = 5;
pub const WEEK_BONUS: i64 = 20;
pub const PENALTY: i64 = 30;

pub fn points_for(e: &Entry) -> i64; // 1 + weight(1) + on_time + min(estimate/30, 4)

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Streak { pub current: u32, pub best: u32, pub best_from: Option<NaiveDate>, pub best_to: Option<NaiveDate> }

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Bar { pub start: NaiveDate, pub total: u32, pub by_project: Vec<(String, u32)> }

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Karma {
    pub points: i64, pub level: u8, pub level_name: String,
    pub next_name: Option<String>, pub to_next: Option<i64>,
    pub trend: Vec<(NaiveDate, i64)>,          // end-of-day points, last 7 days, oldest first
    pub updates: Vec<(NaiveDate, i64, i64)>,   // (date, points at end of day, change), newest first, last 14 days with a change
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub since: Option<NaiveDate>, pub total_done: u32,
    pub today: u32, pub week: u32,
    pub daily_streak: Streak, pub weekly_streak: Streak,
    pub last7: Vec<Bar>,      // newest first (Todoist order), one per day
    pub last4: Vec<Bar>,      // newest first, one per week
    pub karma: Option<Karma>, // None when karma is off
}

pub fn summarize(entries: &[Entry], s: &ProductivitySettings, week_start: &str, today: NaiveDate) -> Summary;
```

Rules inside `summarize` (all from the Global Constraints and the plan's decisions):
- Effective completions: `done` lines not cancelled by an `undo` whose `of` is their id.
- Vacation periods: sort `vacation` lines by `at`; a day is on vacation when the latest line at or before the end of that day has `on: true`.
- Day off: weekday (1 = Monday) in `s.days_off`.
- Daily goal met: `s.daily_goal == 0 || count >= s.daily_goal`. Weekly likewise.
- Daily streak, walking back from today: skip days off and vacation days; skip today when not met yet; skip missed days when karma is off; stop at the first other missed day. Best streak and its date range over all history with the same rule.
- Weekly streak: weeks start on Monday, or on Sunday when `week_start == "sun"`; the current week is skipped while not met; a week with any vacation day is skipped.
- Points per day (only when karma is on): sum of `points_for` for completions on non-day-off days, plus `DAY_BONUS` when the daily goal is on (`> 0`) and met on a non-day-off day, minus `PENALTY` for each `penalty` line on a day that is neither a day off nor on vacation. Week bonus `WEEK_BONUS` on the last day of a week whose goal is on and met. The running total never goes below 0.

- [ ] **Step 1: Write the failing tests** (in `karma.rs`)

```rust
fn done(at: &str, project: &str, weight: Option<u8>, est: Option<u32>, due: Option<&str>) -> Entry { /* builds a done Entry with a unique id */ }
fn s() -> ProductivitySettings { ProductivitySettings { karma: true, daily_goal: 2, weekly_goal: 5, celebrate: true, days_off: vec![6, 7], vacation: false } }

#[test]
fn points_follow_the_rule() {
    assert_eq!(points_for(&done("2026-12-14T10:00", "仕事", None, None, None)), 2);
    assert_eq!(points_for(&done("2026-12-14T10:00", "仕事", Some(3), Some(90), Some("2026-12-14"))), 8);
    assert_eq!(points_for(&done("2026-12-14T10:00", "仕事", Some(5), Some(600), Some("2026-12-13"))), 10);
}

#[test]
fn an_undone_completion_does_not_count() { /* done + undo(of) -> today == 0, total_done == 0 */ }

#[test]
fn a_day_off_does_not_break_the_daily_streak() {
    // 2026-12-11 (Fri) 2 done, 12-12 (Sat) none, 12-13 (Sun) none, 12-14 (Mon) 2 done -> current 2
}

#[test]
fn today_not_yet_met_does_not_break_the_streak() {
    // 12-10 (Thu) 2, 12-11 (Fri) 2, today 12-14 (Mon) 1 -> current 2
}

#[test]
fn a_missed_weekday_breaks_the_streak() {
    // 12-09 (Wed) 2, 12-10 (Thu) 0, 12-11 (Fri) 2, today 12-14 (Mon) 0 -> current 1, best 1
}

#[test]
fn weeks_start_on_sunday_when_the_setting_says_so() {
    // 2026-12-13 is a Sunday: a completion on 12-13 is in the week of today (12-14) with "sun",
    // and in the previous week with "mon".
}

#[test]
fn penalties_skip_days_off_and_vacation_and_never_go_below_zero() {
    // penalty lines on Fri, Sat (day off), and on a Tue inside a vacation period -> only Fri counts;
    // starting from 10 points the total ends at 0, not -20.
}

#[test]
fn bonuses_are_given_once_per_met_day_and_week() {
    // Mon..Fri 1 each with daily goal 1 and weekly goal 5 -> 5 * (2 + 5) + 20
}

#[test]
fn a_goal_of_zero_is_always_met_and_earns_no_bonus() {}

#[test]
fn karma_off_gives_no_points_and_missed_days_do_not_break_streaks() {}

#[test]
fn levels_and_points_to_the_next_level() {
    // 812 points -> level 2 新米, next 中級者, to_next 1688; 50000 -> level 8 達人, next None
}

#[test]
fn bars_are_newest_first_and_split_by_project() {}
```

Write every body with concrete dates and asserted numbers (the comments above give them). No test may assert less than the comment states.

- [ ] **Step 2: Run them to see them fail**

Run: `cd src-tauri && CARGO_INCREMENTAL=0 cargo test -p powertodo-core karma`
Expected: compile errors.

- [ ] **Step 3: Implement `summarize`** by walking dates from the first entry's date (or today when there are none) to today: count per day and project, the vacation flag per day, the points per day, the running total. Build streaks, bars, trend and updates from those per-day values. Keep each part a small private function (`effective_done`, `vacation_days`, `daily_streak`, `weekly_streak`, `day_points`, `level_of`).

- [ ] **Step 4: Run the tests**

Run: `cd src-tauri && CARGO_INCREMENTAL=0 cargo test -p powertodo-core karma`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src-tauri/core/src/domain/karma.rs src-tauri/core/src/domain/mod.rs
git commit -m "feat(core): karma points, goals, streaks and levels from the activity log"
```

---

### Task 6: Commands and the daily penalty check

**Files:**
- Create: `src-tauri/src/commands/productivity.rs`
- Modify: `src-tauri/src/commands/mod.rs` (`pub mod productivity;`), `src-tauri/src/lib.rs` (register the three commands)
- Modify: `src-tauri/core/src/store/project_store.rs` (`record_penalty_if_due`)
- Modify: `src-tauri/src/scheduler/mod.rs` (call it in `tick`)

**Interfaces:**
- Consumes: Tasks 1-5.
- Produces:
  - `#[tauri::command] productivity_summary(state) -> AppResult<karma::Summary>` (reads `activity::read_all`, the settings and `week_start`, today from the store clock)
  - `#[tauri::command] productivity_settings(state) -> AppResult<ProductivitySettings>`
  - `#[tauri::command] set_productivity_settings(app, state, settings: ProductivitySettings) -> AppResult<ProductivitySettings>` (goes through the same save path as `update_settings`, so the common book is saved and synced)
  - `ProjectStore::record_penalty_if_due(&self) -> AppResult<bool>`: when karma is on, today is not a day off, vacation is off, a device is set, there is an open task (`progress < 100`) whose `due` is 4 or more days before today, and no `penalty-<today>` line exists yet, append `Entry::penalty(now, device)`.

- [ ] **Step 1: Write the failing tests** for `record_penalty_if_due` in `project_store.rs` tests:

```rust
#[test]
fn a_task_four_days_late_records_one_penalty_a_day() {
    // today 2026-12-14 (Mon), a task due 2026-12-10 -> true, then false on the second call
}

#[test]
fn three_days_late_records_nothing() {}

#[test]
fn no_penalty_on_a_day_off_or_during_vacation() {}
```

- [ ] **Step 2: Run them to see them fail**, then implement, then run `cargo test --workspace --no-fail-fast` (known watcher failure only).

- [ ] **Step 3: Call it from the scheduler tick** (`src-tauri/src/scheduler/mod.rs` `tick`, ≈527), with the store lock taken the way the tick already reads tasks, and only every 10 minutes (keep a `last_penalty_check` in the scheduler state).

- [ ] **Step 4: Commit**

```bash
git add src-tauri/src src-tauri/core/src/store/project_store.rs
git commit -m "feat: productivity commands and the daily late-task penalty"
```

---

### Task 7: Desktop productivity dialog (D-19)

**Files:**
- Modify: `src/api/client.ts` and the DTO types file (`grep -rn "export type SettingsDto\|export type Task =" src/api`)
- Create: `src/app/productivity.ts`, `src/app/productivity.test.ts`
- Create: `src/views/Productivity.tsx`, `src/views/Productivity.stories.tsx`
- Modify: `src/views/Sidebar.tsx` (the 「生産性」 item above 「検索」), `src/app/Main.tsx` (open state)
- Modify: `docs/03-desktop.md`, `design/storyboard.md` (story names), docs images

**Interfaces:**
- Consumes: the three commands of Task 6.
- Produces (TS):

```ts
export type ProductivitySettings = { karma: boolean; dailyGoal: number; weeklyGoal: number; celebrate: boolean; daysOff: number[]; vacation: boolean };
export type Streak = { current: number; best: number; bestFrom: string | null; bestTo: string | null };
export type Bar = { start: string; total: number; byProject: [string, number][] };
export type Karma = { points: number; level: number; levelName: string; nextName: string | null; toNext: number | null; trend: [string, number][]; updates: [string, number, number][] };
export type ProductivitySummary = { since: string | null; totalDone: number; today: number; week: number; dailyStreak: Streak; weeklyStreak: Streak; last7: Bar[]; last4: Bar[]; karma: Karma | null };
```

`src/app/productivity.ts` (pure, tested):

```ts
export const WEEKDAYS = ["月", "火", "水", "木", "金", "土", "日"];
/** 「2026年11月2日」 */
export function jaDate(iso: string): string;
/** 「最長: 12 日間 (2026年11月2日 - 2026年11月13日)」 / 「最長: 3 週間 (...)」 */
export function bestLine(s: Streak, unit: "日間" | "週間"): string;
/** 「金・6」 for a day bar, 「12/7 の週・31」 for a week bar */
export function barLabel(b: Bar, kind: "day" | "week"): string;
/** 0..1 for the ring; 1 when the goal is 0 (off) */
export function ringFraction(count: number, goal: number): number;
/** 「中級者 まであと 1688 ポイント」, null at the top level */
export function nextLevelLine(k: Karma): string | null;
/** 「今日」「昨日」「n 日前」 */
export function agoLabel(iso: string, today: string): string;
/** Whether a completion moved today's or this week's count onto the goal: "day" | "week" | null */
export function celebration(before: ProductivitySummary, after: ProductivitySummary, s: ProductivitySettings): "day" | "week" | null;
```

The screen texts come from the approved design and the research note, verbatim: 「生産性」, 「設定」, 「1日」「1週間」「カルマ」, 「1日のゴール」, 「n/m 件のタスク」, 「まずは何に集中しますか？」, 「ゴールを編集」, 「デイリー ストリーク」, 「過去 7 日間に完了したタスク」, 「1週間のゴール」, 「一つずつ丁寧に取り組めば、大きな成果に繋がります。」, 「ウィークリー ストリーク」, 「過去 4 週間に完了したタスク」, 「カルマ ゴール」, 「カルマ レベルについて」, 「カルマの傾向」, 「カルマ レベル」, 「現在のレベル」, 「前回の更新」, 「カルマを使用」, 「ゴールを設定」, 「目標達成のお祝い」, 「1日と1週間のタスクの目標達成をお祝いする。」, 「休日」, 「休日の間はデイリー ストリークが停止します。」, 「バケーション モード」, 「バケーション モードがオンの間は、ゴールを達成しなくてもストリークやカルマに影響しません。」, 「この設定はほかの端末と共有します。」, header 「<日付> 以降に完了したタスク n 件」 with the level badge and 「<レベル名> (<点>)」 (without karma: no badge and no level line, only the completed-count line).

- [ ] **Step 1: Write the failing tests** in `src/app/productivity.test.ts` (one `test(...)` per function above, with concrete values: `bestLine({current: 4, best: 12, bestFrom: "2026-11-02", bestTo: "2026-11-13"}, "日間") === "最長: 12 日間 (2026年11月2日 - 2026年11月13日)"`, `ringFraction(3, 5) === 0.6`, `ringFraction(9, 0) === 1`, `nextLevelLine({...level 2, nextName: "中級者", toNext: 1688}) === "中級者 まであと 1688 ポイント"`, `agoLabel("2026-12-12", "2026-12-14") === "2 日前"`, `barLabel({start: "2026-12-07", total: 31, ...}, "week") === "12/7 の週・31"`, and `celebration` for crossing the daily goal, the weekly goal, and not crossing).

- [ ] **Step 2: Run them to see them fail**

Run: `npm run test:web`
Expected: FAIL (module missing).

- [ ] **Step 3: Implement `productivity.ts`, then `Productivity.tsx`** as a dialog with three panes: the summary (tabs), the settings (opened by 「設定」 and by 「ゴールを編集」), and the levels (opened by the header's 「›」 and by 「カルマ レベルについて」). Follow `D-19.html` for sizes and colours, using the app's CSS variables (`var(--color-accent)` etc.) rather than raw hex. Bars: one segment per project in the project's colour, and a grey vertical line at the goal (`#B5B5B5`), as in the design. Settings changes call `set_productivity_settings` at once (no save button), and goals are edited with number inputs (0-99 for the day, 0-999 for the week). Load the summary with `productivity_summary` when the dialog opens and after `set_productivity_settings`.

- [ ] **Step 4: Sidebar entry and celebration.** Add 「生産性」 (lucide `Trophy` icon) to the sidebar `nav`, before 「検索」. In `Main.tsx`, keep the last summary; after any task change that the app already reloads on, fetch the summary again and when `celebration()` returns `"day"` or `"week"` and `celebrate` is on, show the existing note toast with 「1日のゴールを達成しました」 or 「1週間のゴールを達成しました」.

- [ ] **Step 5: Stories.** `Productivity.stories.tsx` with the stories 「D-19 生産性」 (1日), 「1週間」, 「カルマ」, 「設定」, 「カルマ レベル」, 「カルマを使用しない」, using invented data only. Add them to `design/storyboard.md` and run `npm run build-storybook && npm run check:stories`.

- [ ] **Step 6: Docs.** `docs/03-desktop.md`: a 「生産性」 section (how to open it, the three tabs, the points rule as a table, the levels table, days off, vacation mode, the penalty, that the log is in `_activity/` and synced, that old versions do not record completions). Capture `docs/images/screen-productivity.png` with `npm run capture:docs` (add the story to the capture list the script reads).

- [ ] **Step 7: Run and commit**

Run: `npm run test:web && npx tsc --noEmit && npm run test:docs`
Expected: all pass.

```bash
git add src docs design/storyboard.md
git commit -m "feat: productivity dialog with goals, streaks and karma on the desktop"
```

---

### Task 8: iPhone productivity sheets (M-19 to M-21)

**Files:**
- Create: `src/views/mobile/MobileProductivity.tsx`, `src/views/mobile/MobileProductivity.stories.tsx`
- Modify: `src/views/mobile/MobileBrowse.tsx` (a 「生産性」 row right under the sync row), `src/app/MobileMain.tsx`
- Modify: `docs/04-iphone.md`, `design/storyboard.md`, docs images

**Interfaces:**
- Consumes: Task 7's `productivity.ts` helpers, API types and calls.
- Produces: `MobileProductivity` props `{ summary: ProductivitySummary | null; settings: ProductivitySettings; projects: Project[]; onSettingsChange(s): void; onClose(): void }`.

- [ ] **Step 1: Build the sheet** with the existing `BottomSheet`/`SheetFrame` (`src/views/mobile/SheetFrame.tsx`), following `M-19.html`, `M-19b.html`, `M-19c.html` (top bar: pill 「設定」 left, 「生産性」 centre, red round ✓ right), `M-20.html` (settings: 「×」 left; cards, switches, the seven weekday buttons) and `M-21.html` (「‹」 left, 「カルマ レベル」 centre, 「ⓘ」 right). The 「ⓘ」 opens a small sheet with PowerToDo's own points rule (the table from `docs/04-iphone.md`), not Todoist's help page, because the rules differ. Use the same helpers from `productivity.ts`.

- [ ] **Step 2: Entry.** In `MobileBrowse`, add `onOpenProductivity?: () => void` and a `SidebarItem mobile` row 「生産性」 (Trophy icon) right after the sync row. Wire it in `MobileMain.tsx`.

- [ ] **Step 3: Stories** 「M-19 生産性 (1日)」「M-19b 生産性 (1週間)」「M-19c 生産性 (カルマ)」「M-20 生産性の設定」「M-21 カルマ レベル」 with invented data; `npm run build-storybook && npm run check:stories`.

- [ ] **Step 4: Docs.** `docs/04-iphone.md`: the same section as the desktop, short, with a captured image `docs/images/screen-mobile-productivity.png`.

- [ ] **Step 5: Run and commit**

Run: `npm run test:web && npx tsc --noEmit && npm run test:docs`

```bash
git add src docs design/storyboard.md
git commit -m "feat(ios): productivity, karma levels and settings sheets"
```

---

### Task 9: Whole-branch checks and hand checks

- [ ] **Step 1:** `npm run test:web`, `npx tsc --noEmit`, `npm run test:docs`, `npm run build-storybook && npm run check:stories`, `cd src-tauri && CARGO_INCREMENTAL=0 cargo test --workspace --no-fail-fast` (known watcher failure only), `CARGO_INCREMENTAL=0 cargo check --target aarch64-apple-ios -p powertodo --lib`.
- [ ] **Step 2:** Add to `docs/internal/hand-checks.md` a section 「生産性とカルマ」:

| No | 端末 | すること | 期待 |
|---|---|---|---|
| P.1 | Mac | 初めて起動する | `_activity/import.jsonl` ができ、今までの完了が数に入る |
| P.2 | Mac | タスクを完了し、戻し、もう一度完了する | 今日の数が 1 だけ増える |
| P.3 | Mac と iPhone | 両方で完了して同期する | 両方で同じ数と点になる |
| P.4 | Mac | 1日のゴールを今日の数 + 1 にして 1 件完了する | 「1日のゴールを達成しました」が出る |
| P.5 | iPhone | 閲覧 → 生産性 → カルマ → カルマ レベルについて | M-21 が出て、今のレベルに「現在のレベル」 |
| P.6 | Mac | 休みの曜日に今日の曜日を入れる | ストリークが切れず、今日の点が増えない |
| P.7 | Mac | 期限を 4 日以上過ぎたタスクを残して 10 分待つ | 「前回の更新」に -30 が 1 回だけ出る |

- [ ] **Step 3: Commit**

```bash
git add docs/internal/hand-checks.md
git commit -m "docs: hand checks for productivity and karma"
```

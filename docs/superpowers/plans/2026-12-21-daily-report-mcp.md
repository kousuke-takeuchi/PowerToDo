# Daily Report MCP Tools Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Let Claude read and write the daily report (日報) through the `powertodo-mcp` server with four tools: `get_daily_report`, `list_daily_reports`, `update_daily_report` and `add_daily_report_items`.

**Architecture:** The automatic parts of a day are computed today inside the desktop command `journal_auto`. Task 1 moves that computation and the date check into `powertodo-core` (`store/journal_auto.rs`), so the desktop app and the MCP server share one copy. Task 2 adds four `Service` methods in `powertodo-mcp`. The server writes as its own device `mcp`, into `_journal/mcp.jsonl`, through the existing `journal::write_journal`; the existing sync engine carries the file to the Mac and the iPhone. Task 3 exposes the methods as MCP tools and updates the documents.

**Tech Stack:** Rust 2024, `powertodo-core`, `rmcp` 3.11.0 (`#[tool]` macros), `schemars` 1.2.3, `serde_json`, `tokio`.

**Spec:** `docs/superpowers/specs/2026-12-21-daily-report-design.md` (section 5 is this plan; sections 4 and 6 bind the storage and failure rules). Plan 1 (`docs/superpowers/plans/2026-12-21-daily-report.md`) is merged into local main 4f807f5.

## Global Constraints

- Tools: `get_daily_report` (`date`), `list_daily_reports` (`from`, `to`, `tag` optional), `update_daily_report` (`date` and only the fields to change; lists are replaced whole), `add_daily_report_items` (`date`, `list` one of `notes`, `consult`, `concerns`, `items`).
- `get_daily_report` returns the written fields and the automatic parts: done tasks, tasks due the next day, health, karma points. It does not return calendar events (the server has no Google token).
- No delete tool. A field is emptied with `update_daily_report`.
- `date` is `YYYY-MM-DD`. A future date is refused.
- The server writes only its own file `_journal/mcp.jsonl` (device id `mcp`, the same id the server already uses for `_activity`).
- Logs never contain report text. The existing `outcome()` in `tools.rs` logs only the tool name, the error kind and the time; keep it that way.
- User-facing text (tool titles, descriptions, errors) is Japanese. Identifiers, comments and commit messages are English.
- Commit messages: English Conventional Commits. No `Co-Authored-By` or any other AI attribution line.
- Do not run `cargo fmt --all` (it rewrites unrelated files). Format only the files you touch: `rustfmt --edition 2024 <file>`.
- Docs change in the same commit as the behaviour they describe. `docs/superpowers/` specs and plans are never rewritten.
- No real user data in tests or docs. Health values in tests are made up.
- Run Rust tests from `src-tauri/`. `cargo test` needs the sidecar placeholder file `src-tauri/binaries/powertodo-tailnet-<target>` (an empty file is enough; it already exists on this Mac).

## Review Focus

1. **Another device's list, then `add_daily_report_items`:** the Mac wrote 作業メモ `[x]`; Claude adds `y`. Expected `[x, y]`, not `[y]`. The append must read the value merged across all devices, not only `mcp.jsonl`. Test: `add_items_appends_to_the_list_merged_from_every_device` (Task 2).
2. **A field both set and cleared in one `update_daily_report`:** e.g. `learned: "a"` and `clear: ["learned"]`. Expected an error, and nothing written. Test: `a_field_both_set_and_cleared_is_refused` (Task 2).
3. **Items that are only spaces:** `add_daily_report_items` with `["  ", ""]`. Expected an error and nothing written; mixed input keeps only the non-blank items, trimmed. Test: `blank_items_are_dropped_and_all_blank_is_refused` (Task 2).
4. **A save that changes nothing:** calling `update_daily_report` twice with the same value. Expected one write and one sync request, not two. Test: `an_unchanged_update_does_not_request_sync` (Task 2).
5. **`list_daily_reports` with `from` after `to`, or with a day that has only cleared fields:** expected an error for the first; the second day is not listed (`JournalDay::is_written` is false). Test: `list_filters_by_range_and_tag_newest_first` (Task 2).

---

## File Structure

| File | Change | Responsibility |
|---|---|---|
| `src-tauri/core/src/store/journal_auto.rs` | Create | `parse_day` (date check) and `auto_of` (done, points, tomorrow) shared by the app and the server |
| `src-tauri/core/src/store/mod.rs` | Modify | `pub mod journal_auto;` |
| `src-tauri/src/commands/journal.rs` | Modify | Use `journal_auto::{parse_day, auto_of, JournalAuto}`; drop its own copies |
| `src-tauri/mcp/src/service.rs` | Modify | `MCP_DEVICE`, `DailyReport`, `ReportSummary`, `ReportChanges`, `ReportList`, four methods, tests |
| `src-tauri/mcp/src/server.rs` | Modify | `set_activity_device(Some(MCP_DEVICE.into()))` instead of the literal |
| `src-tauri/mcp/src/tools.rs` | Modify | Four param structs and four `#[tool]` methods; server instructions |
| `src-tauri/mcp/tests/http.rs` | Modify | Tool list (16 names, read-only hints) and one round trip over HTTP |
| `docs/internal/duet-mcp.md` | Modify | Tool table and counts |
| `docs/internal/data-model.md` | Modify | The server writes `_journal/mcp.jsonl` |
| `docs/internal/hand-checks.md` | Modify | P.27 and P.28 |

---

### Task 1: Share the daily report's automatic parts in core

**Files:**
- Create: `src-tauri/core/src/store/journal_auto.rs`
- Modify: `src-tauri/core/src/store/mod.rs` (add `pub mod journal_auto;` after `pub mod journal;`)
- Modify: `src-tauri/src/commands/journal.rs`

**Interfaces:**
- Consumes: `karma::done_on(&[Entry], NaiveDate) -> Vec<DoneItem>`, `karma::day_change(&[Entry], &ProductivitySettings, &str, NaiveDate) -> Option<i64>`, `views::upcoming(&[Task], NaiveDate, u32) -> Vec<DayGroup>`, `activity::read_all(&Paths) -> AppResult<Vec<Entry>>`, `ProjectStore::{paths, all_tasks, productivity_settings, settings}`.
- Produces:
  - `powertodo_core::store::journal_auto::parse_day(date: &str, today: NaiveDate) -> AppResult<NaiveDate>`
  - `powertodo_core::store::journal_auto::JournalAuto { done: Vec<DoneItem>, points: Option<i64>, tomorrow: Vec<Task> }` (`Serialize`, camelCase; same JSON as today's command)
  - `powertodo_core::store::journal_auto::auto_of(s: &ProjectStore, date: NaiveDate) -> AppResult<JournalAuto>`

- [ ] **Step 1: Write the failing tests**

Create `src-tauri/core/src/store/journal_auto.rs` with only the test module for now:

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{Priority, TaskInput};
    use crate::store::paths::Paths;
    use chrono::NaiveDateTime;

    fn clock() -> NaiveDateTime {
        NaiveDateTime::parse_from_str("2026-12-10T09:00", "%Y-%m-%dT%H:%M").unwrap()
    }

    fn input(title: &str, due: Option<NaiveDate>) -> TaskInput {
        TaskInput {
            title: title.into(),
            section: None,
            priority: Some(Priority(2)),
            due,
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

    #[test]
    fn a_future_or_unreadable_date_is_refused() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 21).unwrap();
        assert!(parse_day("2026-12-21", today).is_ok());
        assert!(parse_day("2026-12-20", today).is_ok());
        assert!(parse_day("2026-12-22", today).is_err());
        assert!(parse_day("2026-13-01", today).is_err());
        assert!(parse_day("12/20", today).is_err());
    }

    #[test]
    fn auto_lists_the_days_done_tasks_and_the_next_days_tasks() {
        let tmp = tempfile::tempdir().unwrap();
        let mut s = ProjectStore::open(Paths::new(tmp.path()), clock, true).unwrap();
        s.set_activity_device(Some("dev-a".into()));
        s.create_project("仕事", "#3b82f6").unwrap();
        let today = NaiveDate::from_ymd_opt(2026, 12, 10).unwrap();
        s.add_task("仕事", input("finished", Some(today))).unwrap();
        s.add_task("仕事", input("next", today.succ_opt())).unwrap();
        s.add_task("仕事", input("later", Some(today + chrono::Duration::days(5)))).unwrap();
        s.complete_task("仕事", 1, true).unwrap();

        let a = auto_of(&s, today).unwrap();
        let done: Vec<_> = a.done.iter().filter_map(|d| d.title.clone()).collect();
        assert_eq!(done, ["finished"]);
        let tomorrow: Vec<_> = a.tomorrow.iter().map(|t| t.title.clone()).collect();
        assert_eq!(tomorrow, ["next"]);

        let yesterday = today.pred_opt().unwrap();
        assert!(auto_of(&s, yesterday).unwrap().done.is_empty());
    }
}
```

- [ ] **Step 2: Run the tests to see them fail**

Add `pub mod journal_auto;` after `pub mod journal;` in `src-tauri/core/src/store/mod.rs`.

Run: `cd src-tauri && cargo test -p powertodo-core journal_auto`
Expected: FAIL to compile with "cannot find function `parse_day`" and "cannot find function `auto_of`".

- [ ] **Step 3: Write the code above the test module**

```rust
//! The automatic parts of a daily report (spec 日報 §1): the day's done tasks, its karma
//! change and the tasks due the next day. Computed on open and never stored; shared by the
//! app's `journal_auto` command and the MCP server.

use chrono::NaiveDate;
use serde::Serialize;

use crate::domain::karma::{self, DoneItem};
use crate::domain::model::Task;
use crate::domain::views;
use crate::error::{AppError, AppResult};
use crate::store::activity;
use crate::store::project_store::ProjectStore;

fn invalid(message: impl Into<String>) -> AppError {
    AppError::Invalid {
        message: message.into(),
    }
}

/// Reads a `YYYY-MM-DD` report date; a day after `today` is refused.
pub fn parse_day(date: &str, today: NaiveDate) -> AppResult<NaiveDate> {
    let d = NaiveDate::parse_from_str(date, "%Y-%m-%d")
        .map_err(|_| invalid(format!("日付が読めません: {date}")))?;
    if d > today {
        return Err(invalid("先の日の日報は書けません"));
    }
    Ok(d)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JournalAuto {
    pub done: Vec<DoneItem>,
    pub points: Option<i64>,
    pub tomorrow: Vec<Task>,
}

pub fn auto_of(s: &ProjectStore, date: NaiveDate) -> AppResult<JournalAuto> {
    let entries = activity::read_all(s.paths())?;
    let next = date.succ_opt().unwrap_or(date);
    let tomorrow = views::upcoming(&s.all_tasks(), next, 1)
        .into_iter()
        .next()
        .map(|g| g.tasks)
        .unwrap_or_default();
    Ok(JournalAuto {
        done: karma::done_on(&entries, date),
        points: karma::day_change(
            &entries,
            &s.productivity_settings(),
            &s.settings().week_start,
            date,
        ),
        tomorrow,
    })
}
```

If `crate::domain::model::Task` or `crate::domain::{Priority, TaskInput}` does not resolve, use the path `src-tauri/core/src/domain/mod.rs` exports (the MCP crate imports `powertodo_core::domain::{Priority, Task, TaskInput}`, so `crate::domain::Task` is the fallback).

- [ ] **Step 4: Run the tests to see them pass**

Run: `cd src-tauri && cargo test -p powertodo-core journal_auto`
Expected: PASS, 2 tests.

- [ ] **Step 5: Make the desktop command use the shared code**

In `src-tauri/src/commands/journal.rs`:
- Delete `fn check_date`, `struct JournalAuto` and the test module (its test now lives in core).
- Remove the imports that become unused (`karma`, `DoneItem`, `Task`, `views`, `activity`, `Serialize`); keep `invalid`, which `journal_save` still uses.
- Add `use crate::store::journal_auto::{self, JournalAuto};`.
- Replace `check_date(&date, s.today())` with `journal_auto::parse_day(&date, s.today())` in `journal_save`.
- Replace the body of `journal_auto` with:

```rust
#[tauri::command]
pub async fn journal_auto(date: String, state: State<'_, AppState>) -> AppResult<JournalAuto> {
    with_store(state.inner(), |s| {
        let d = journal_auto::parse_day(&date, s.today())?;
        journal_auto::auto_of(s, d)
    })
}
```

The module `journal_auto` and the command `journal_auto` share a name. If the compiler complains, import the module as `use crate::store::journal_auto as auto;` and call `auto::parse_day` and `auto::auto_of`.

- [ ] **Step 6: Run the whole workspace**

Run: `cd src-tauri && rustfmt --edition 2024 core/src/store/journal_auto.rs src/commands/journal.rs && cargo test --workspace > /tmp/t1.log 2>&1; grep -E "FAILED|panicked|^error" /tmp/t1.log; grep -c "test result: ok" /tmp/t1.log`
Expected: no FAILED, panicked or error lines; 12 "test result: ok" lines.

- [ ] **Step 7: Commit**

```bash
git add src-tauri/core/src/store/journal_auto.rs src-tauri/core/src/store/mod.rs src-tauri/src/commands/journal.rs
git commit -m "refactor(core): share the daily report's automatic parts"
```

---

### Task 2: Daily report methods on the MCP service

**Files:**
- Modify: `src-tauri/mcp/src/service.rs`
- Modify: `src-tauri/mcp/src/server.rs:168`

**Interfaces:**
- Consumes (Task 1): `journal_auto::{parse_day, auto_of, JournalAuto}`. From core: `journal::{read_journal, write_journal, JournalDay, JournalPatch}`, `metrics::{read_health, HealthDay}`, `Paths::journal_dir()`.
- Produces (used by Task 3):
  - `pub const MCP_DEVICE: &str = "mcp";`
  - `pub struct DailyReport { pub report: JournalDay, pub auto: JournalAuto, pub health: Option<HealthDay> }` (`Serialize`, camelCase)
  - `pub struct ReportSummary { pub date: NaiveDate, pub rating: Option<u8>, pub tags: Vec<String>, pub notes: usize, pub consult: usize, pub concerns: usize, pub learned_first_line: String }` (`Serialize`, camelCase)
  - `pub struct ReportChanges { pub rating: Option<u8>, pub tags: Option<Vec<String>>, pub notes: Option<Vec<String>>, pub consult: Option<Vec<String>>, pub concerns: Option<Vec<String>>, pub learned: Option<String>, pub tomorrow_note: Option<String>, pub clear: Vec<String> }` (`Debug, Clone, Default`)
  - `pub enum ReportList { Notes, Consult, Concerns }` (`Clone, Copy, Debug, Deserialize, JsonSchema, PartialEq`, snake_case)
  - `Service::get_daily_report(&self, date: &str) -> AppResult<DailyReport>`
  - `Service::list_daily_reports(&self, from: &str, to: &str, tag: Option<&str>) -> AppResult<Vec<ReportSummary>>`
  - `Service::update_daily_report(&self, date: &str, changes: ReportChanges) -> AppResult<JournalDay>`
  - `Service::add_daily_report_items(&self, date: &str, list: ReportList, items: &[String]) -> AppResult<JournalDay>`

Decisions this task fixes:
- `list_daily_reports` does not refuse a future `to` (nothing is written there; asking for "this month" is normal). It refuses an unreadable date and `from` after `to`. Results are newest first. `tag` matches a tag exactly.
- `clear` takes the parameter names `rating`, `tags`, `notes`, `consult`, `concerns`, `learned`, `tomorrow_note`. An empty update (no field, no clear) is refused.
- `add_daily_report_items` reads, appends and writes under one store lock, so two calls cannot lose an item.

- [ ] **Step 1: Write the failing tests**

Add to the `tests` module at the end of `src-tauri/mcp/src/service.rs` (the fixture's today is 2026-12-10):

```rust
    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }
    fn ago(n: i64) -> String {
        (today() - chrono::Duration::days(n)).format("%Y-%m-%d").to_string()
    }
    fn syncs(f: &Fixture) -> usize {
        f.rec.0.load(Ordering::SeqCst)
    }

    #[test]
    fn get_daily_report_returns_written_fields_and_the_next_days_tasks() {
        let f = fixture();
        let changes = ReportChanges {
            notes: Some(s(&["資料を見た"])),
            ..ReportChanges::default()
        };
        f.svc.update_daily_report(&ago(1), changes).unwrap();
        let r = f.svc.get_daily_report(&ago(1)).unwrap();
        assert_eq!(r.report.notes, ["資料を見た"]);
        let tomorrow = sorted(titles(&r.auto.tomorrow));
        assert!(tomorrow.contains(&"today".to_string()), "{tomorrow:?}");
        assert!(tomorrow.contains(&"laundry".to_string()), "{tomorrow:?}");
        assert!(r.health.is_none());
        assert!(f.paths.journal_dir().join("mcp.jsonl").is_file());
    }

    #[test]
    fn a_future_date_is_refused_by_every_date_tool() {
        let f = fixture();
        let future = (today() + chrono::Duration::days(1)).format("%Y-%m-%d").to_string();
        assert!(f.svc.get_daily_report(&future).is_err());
        let changes = ReportChanges {
            rating: Some(3),
            ..ReportChanges::default()
        };
        assert!(f.svc.update_daily_report(&future, changes).is_err());
        assert!(f
            .svc
            .add_daily_report_items(&future, ReportList::Notes, &s(&["a"]))
            .is_err());
        assert!(!f.paths.journal_dir().join("mcp.jsonl").exists());
        assert_eq!(syncs(&f), 0);
    }

    #[test]
    fn update_changes_only_the_given_fields_and_replaces_lists() {
        let f = fixture();
        let first = ReportChanges {
            notes: Some(s(&["a", "b"])),
            learned: Some("わかった".into()),
            ..ReportChanges::default()
        };
        f.svc.update_daily_report(&ago(0), first).unwrap();
        let second = ReportChanges {
            rating: Some(4),
            notes: Some(s(&["c"])),
            ..ReportChanges::default()
        };
        let day = f.svc.update_daily_report(&ago(0), second).unwrap();
        assert_eq!(day.rating, Some(4));
        assert_eq!(day.notes, ["c"]);
        assert_eq!(day.learned, "わかった");
    }

    #[test]
    fn clear_empties_a_field_and_bad_updates_are_refused() {
        let f = fixture();
        let first = ReportChanges {
            rating: Some(2),
            learned: Some("x".into()),
            ..ReportChanges::default()
        };
        f.svc.update_daily_report(&ago(0), first).unwrap();
        let clear = ReportChanges {
            clear: s(&["learned", "rating"]),
            ..ReportChanges::default()
        };
        let day = f.svc.update_daily_report(&ago(0), clear).unwrap();
        assert_eq!((day.rating, day.learned.as_str()), (None, ""));

        let unknown = ReportChanges {
            clear: s(&["mood"]),
            ..ReportChanges::default()
        };
        assert!(f.svc.update_daily_report(&ago(0), unknown).is_err());
        assert!(f
            .svc
            .update_daily_report(&ago(0), ReportChanges::default())
            .is_err());
        let out_of_range = ReportChanges {
            rating: Some(6),
            ..ReportChanges::default()
        };
        assert!(f.svc.update_daily_report(&ago(0), out_of_range).is_err());
    }

    #[test]
    fn a_field_both_set_and_cleared_is_refused() {
        let f = fixture();
        let both = ReportChanges {
            learned: Some("a".into()),
            clear: s(&["learned"]),
            ..ReportChanges::default()
        };
        assert!(f.svc.update_daily_report(&ago(0), both).is_err());
        assert!(!f.paths.journal_dir().join("mcp.jsonl").exists());
    }

    #[test]
    fn an_unchanged_update_does_not_request_sync() {
        let f = fixture();
        let changes = || ReportChanges {
            consult: Some(s(&["見積もりの相談"])),
            ..ReportChanges::default()
        };
        f.svc.update_daily_report(&ago(0), changes()).unwrap();
        f.svc.update_daily_report(&ago(0), changes()).unwrap();
        assert_eq!(syncs(&f), 1);
    }

    #[test]
    fn add_items_appends_to_the_list_merged_from_every_device() {
        let f = fixture();
        let mut patch = serde_json::Map::new();
        patch.insert("notes".into(), serde_json::json!(["x"]));
        let patch = JournalPatch::from_json(&patch).unwrap();
        let d = today();
        journal::write_journal(&f.paths, "dev-a", d, &patch, now()).unwrap();

        let day = f
            .svc
            .add_daily_report_items(&ago(0), ReportList::Notes, &s(&["y"]))
            .unwrap();
        assert_eq!(day.notes, ["x", "y"]);
        assert_eq!(syncs(&f), 1);
    }

    #[test]
    fn blank_items_are_dropped_and_all_blank_is_refused() {
        let f = fixture();
        let day = f
            .svc
            .add_daily_report_items(&ago(0), ReportList::Concerns, &s(&[" a ", "  ", "b"]))
            .unwrap();
        assert_eq!(day.concerns, ["a", "b"]);
        assert!(f
            .svc
            .add_daily_report_items(&ago(0), ReportList::Concerns, &s(&["  ", ""]))
            .is_err());
        assert_eq!(syncs(&f), 1);
    }

    #[test]
    fn list_filters_by_range_and_tag_newest_first() {
        let f = fixture();
        let up = |n: i64, c: ReportChanges| f.svc.update_daily_report(&ago(n), c).unwrap();
        up(5, ReportChanges {
            tags: Some(s(&["会議"])),
            learned: Some("一行目\n二行目".into()),
            ..ReportChanges::default()
        });
        up(3, ReportChanges {
            notes: Some(s(&["a", "b"])),
            ..ReportChanges::default()
        });
        up(1, ReportChanges {
            rating: Some(5),
            ..ReportChanges::default()
        });
        // Written, then emptied: not a written day.
        up(2, ReportChanges {
            rating: Some(1),
            ..ReportChanges::default()
        });
        up(2, ReportChanges {
            clear: s(&["rating"]),
            ..ReportChanges::default()
        });

        let all = f.svc.list_daily_reports(&ago(6), &ago(0), None).unwrap();
        let dates: Vec<String> = all.iter().map(|r| r.date.to_string()).collect();
        assert_eq!(dates, [ago(1), ago(3), ago(5)]);
        assert_eq!(all[1].notes, 2);
        assert_eq!(all[2].learned_first_line, "一行目");

        let tagged = f.svc.list_daily_reports(&ago(6), &ago(0), Some("会議")).unwrap();
        assert_eq!(tagged.len(), 1);
        let narrow = f.svc.list_daily_reports(&ago(4), &ago(2), None).unwrap();
        assert_eq!(narrow.len(), 1);
        let future_to = (today() + chrono::Duration::days(30)).format("%Y-%m-%d").to_string();
        assert_eq!(f.svc.list_daily_reports(&ago(6), &future_to, None).unwrap().len(), 3);
        assert!(f.svc.list_daily_reports(&ago(0), &ago(6), None).is_err());
        assert!(f.svc.list_daily_reports("bad", &ago(0), None).is_err());
    }
```

- [ ] **Step 2: Run the tests to see them fail**

Run: `cd src-tauri && cargo test -p powertodo-mcp --lib service::tests 2>&1 | tail -5`
Expected: FAIL to compile, "cannot find struct `ReportChanges`" and "no method named `update_daily_report`".

- [ ] **Step 3: Write the code**

Add to the imports at the top of `service.rs`:

```rust
use powertodo_core::domain::karma::DoneItem;
use powertodo_core::store::journal::{self, JournalDay, JournalPatch};
use powertodo_core::store::journal_auto::{self, JournalAuto};
use powertodo_core::store::metrics::{self, HealthDay};
use powertodo_core::store::paths::Paths;
use serde_json::{Map, Value};
```

(`DoneItem` is only needed if the compiler asks for it; drop it if unused. The test module already imports `Paths`; remove its duplicate import if the compiler warns.)

Add after `const COMMON`:

```rust
/// The server's device id: its own `_activity/mcp.jsonl` and `_journal/mcp.jsonl`.
pub const MCP_DEVICE: &str = "mcp";

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DailyReport {
    /// The written fields, merged across every device.
    pub report: JournalDay,
    /// Done tasks, karma points and the tasks due the next day.
    pub auto: JournalAuto,
    /// The day's health reading, when a phone sent one.
    pub health: Option<HealthDay>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportSummary {
    pub date: NaiveDate,
    pub rating: Option<u8>,
    pub tags: Vec<String>,
    pub notes: usize,
    pub consult: usize,
    pub concerns: usize,
    pub learned_first_line: String,
}

impl ReportSummary {
    fn of(d: JournalDay) -> ReportSummary {
        ReportSummary {
            date: d.date,
            rating: d.rating,
            notes: d.notes.len(),
            consult: d.consult.len(),
            concerns: d.concerns.len(),
            learned_first_line: d.learned.lines().next().unwrap_or("").to_string(),
            tags: d.tags,
        }
    }
}

/// Fields to set; `clear` names fields to empty. A field left out stays as it is.
#[derive(Debug, Clone, Default)]
pub struct ReportChanges {
    pub rating: Option<u8>,
    pub tags: Option<Vec<String>>,
    pub notes: Option<Vec<String>>,
    pub consult: Option<Vec<String>>,
    pub concerns: Option<Vec<String>>,
    pub learned: Option<String>,
    pub tomorrow_note: Option<String>,
    /// Any of "rating", "tags", "notes", "consult", "concerns", "learned", "tomorrow_note".
    pub clear: Vec<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, JsonSchema, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum ReportList {
    Notes,
    Consult,
    Concerns,
}

impl ReportList {
    fn key(self) -> &'static str {
        match self {
            ReportList::Notes => "notes",
            ReportList::Consult => "consult",
            ReportList::Concerns => "concerns",
        }
    }
    fn of(self, d: &JournalDay) -> &Vec<String> {
        match self {
            ReportList::Notes => &d.notes,
            ReportList::Consult => &d.consult,
            ReportList::Concerns => &d.concerns,
        }
    }
}

/// Parameter name, stored key and the stored empty value of every field.
const REPORT_FIELDS: [(&str, &str, fn() -> Value); 7] = [
    ("rating", "rating", || Value::Null),
    ("tags", "tags", || Value::Array(vec![])),
    ("notes", "notes", || Value::Array(vec![])),
    ("consult", "consult", || Value::Array(vec![])),
    ("concerns", "concerns", || Value::Array(vec![])),
    ("learned", "learned", || Value::from("")),
    ("tomorrow_note", "tomorrowNote", || Value::from("")),
];

impl ReportChanges {
    /// The stored-key map `JournalPatch::from_json` checks and tidies.
    fn into_map(self) -> AppResult<Map<String, Value>> {
        let mut map = Map::new();
        let mut put = |key: &str, v: Value| {
            map.insert(key.to_string(), v);
        };
        if let Some(r) = self.rating {
            put("rating", Value::from(r));
        }
        if let Some(v) = self.tags {
            put("tags", Value::from(v));
        }
        if let Some(v) = self.notes {
            put("notes", Value::from(v));
        }
        if let Some(v) = self.consult {
            put("consult", Value::from(v));
        }
        if let Some(v) = self.concerns {
            put("concerns", Value::from(v));
        }
        if let Some(v) = self.learned {
            put("learned", Value::from(v));
        }
        if let Some(v) = self.tomorrow_note {
            put("tomorrowNote", Value::from(v));
        }
        for name in &self.clear {
            let (_, key, empty) = REPORT_FIELDS
                .iter()
                .find(|(n, _, _)| n == name)
                .ok_or_else(|| invalid(format!("空にできない欄です: {name}")))?;
            if map.contains_key(*key) {
                return Err(invalid(format!("{name} を書き換えと空にするの両方に指定しています")));
            }
            map.insert(key.to_string(), empty());
        }
        if map.is_empty() {
            return Err(invalid("変える欄がありません"));
        }
        Ok(map)
    }
}

fn day_of(paths: &Paths, d: NaiveDate) -> AppResult<JournalDay> {
    Ok(journal::read_journal(paths)?
        .into_iter()
        .find(|x| x.date == d)
        .unwrap_or(JournalDay {
            date: d,
            ..JournalDay::default()
        }))
}

fn read_date(v: &str) -> AppResult<NaiveDate> {
    NaiveDate::parse_from_str(v, "%Y-%m-%d").map_err(|_| invalid(format!("日付が読めません: {v}")))
}
```

Note on `into_map`: the closure `put` borrows `map` mutably; the `for name in &self.clear` loop uses `map` directly after the last `put` call, which is fine because the closure's borrow ends at its last use. If the borrow checker still complains, replace `put(...)` calls with `map.insert(...)`.

Add to `impl Service`:

```rust
    /// Writes one day's patch as the server's device, under one store lock, and asks for a
    /// sync when the file changed. `build` sees the day merged across every device.
    fn write_report(
        &self,
        date: &str,
        build: impl FnOnce(&JournalDay) -> AppResult<JournalPatch>,
    ) -> AppResult<JournalDay> {
        let d = journal_auto::parse_day(date, (self.today)())?;
        let now = (self.now)();
        let (changed, day) = self.with_store(|s| {
            let patch = build(&day_of(s.paths(), d)?)?;
            let changed = journal::write_journal(s.paths(), MCP_DEVICE, d, &patch, now)?;
            Ok((changed, day_of(s.paths(), d)?))
        })?;
        if changed {
            self.sync.after_save();
        }
        Ok(day)
    }

    pub fn get_daily_report(&self, date: &str) -> AppResult<DailyReport> {
        let d = journal_auto::parse_day(date, (self.today)())?;
        self.with_store(|s| {
            let health = metrics::read_health(s.paths())?
                .into_iter()
                .find(|h| h.date == d);
            Ok(DailyReport {
                report: day_of(s.paths(), d)?,
                auto: journal_auto::auto_of(s, d)?,
                health,
            })
        })
    }

    pub fn list_daily_reports(
        &self,
        from: &str,
        to: &str,
        tag: Option<&str>,
    ) -> AppResult<Vec<ReportSummary>> {
        let (from, to) = (read_date(from)?, read_date(to)?);
        if from > to {
            return Err(invalid("from が to より後の日付です"));
        }
        self.with_store(|s| {
            let mut out: Vec<ReportSummary> = journal::read_journal(s.paths())?
                .into_iter()
                .filter(|d| d.date >= from && d.date <= to && d.is_written())
                .filter(|d| tag.is_none_or(|t| d.tags.iter().any(|x| x == t)))
                .map(ReportSummary::of)
                .collect();
            out.sort_by(|a, b| b.date.cmp(&a.date));
            Ok(out)
        })
    }

    pub fn update_daily_report(&self, date: &str, changes: ReportChanges) -> AppResult<JournalDay> {
        let patch = JournalPatch::from_json(&changes.into_map()?)?;
        self.write_report(date, |_| Ok(patch))
    }

    pub fn add_daily_report_items(
        &self,
        date: &str,
        list: ReportList,
        items: &[String],
    ) -> AppResult<JournalDay> {
        let items: Vec<String> = items
            .iter()
            .map(|i| i.trim().to_string())
            .filter(|i| !i.is_empty())
            .collect();
        if items.is_empty() {
            return Err(invalid("足す項目がありません"));
        }
        self.write_report(date, |day| {
            let mut next = list.of(day).clone();
            next.extend(items);
            let mut map = Map::new();
            map.insert(list.key().to_string(), Value::from(next));
            JournalPatch::from_json(&map)
        })
    }
```

Note the order in `a_future_date_is_refused_by_every_date_tool`: `update_daily_report` builds the patch before the date check. Both fail before any write, so the test holds either way.

In `src-tauri/mcp/src/server.rs:168` replace `project_store.set_activity_device(Some("mcp".into()));` with `project_store.set_activity_device(Some(crate::service::MCP_DEVICE.into()));`.

- [ ] **Step 4: Run the tests to see them pass**

Run: `cd src-tauri && cargo test -p powertodo-mcp --lib service::tests 2>&1 | tail -5`
Expected: PASS; the existing service tests and the 9 new tests.

- [ ] **Step 5: Run the whole workspace and commit**

Run: `cd src-tauri && rustfmt --edition 2024 mcp/src/service.rs mcp/src/server.rs && cargo test --workspace > /tmp/t2.log 2>&1; grep -E "FAILED|panicked|^error" /tmp/t2.log; grep -c "test result: ok" /tmp/t2.log`
Expected: no FAILED, panicked or error lines; 12 "test result: ok" lines.

```bash
git add src-tauri/mcp/src/service.rs src-tauri/mcp/src/server.rs
git commit -m "feat(mcp): daily report reads and writes on the service"
```

---

### Task 3: Daily report MCP tools and docs

**Files:**
- Modify: `src-tauri/mcp/src/tools.rs`
- Modify: `src-tauri/mcp/tests/http.rs`
- Modify: `docs/internal/duet-mcp.md` (section 「ツール」)
- Modify: `docs/internal/data-model.md` (section 「日報 (`_journal/`)」)
- Modify: `docs/internal/hand-checks.md` (after P.26)

**Interfaces:**
- Consumes (Task 2): `Service::{get_daily_report, list_daily_reports, update_daily_report, add_daily_report_items}`, `ReportChanges`, `ReportList`.
- Produces: MCP tools `get_daily_report`, `list_daily_reports` (read-only), `update_daily_report`, `add_daily_report_items` (destructive, not read-only).

- [ ] **Step 1: Write the failing HTTP tests**

In `src-tauri/mcp/tests/http.rs`, test `initialize_and_list_tools`: add the four names to `want`:

```rust
        "get_daily_report",
        "list_daily_reports",
        "update_daily_report",
        "add_daily_report_items",
```

and add the two read tools to the read-only arm of the `match`:

```rust
            "list_projects" | "list_tasks" | "search_tasks" | "get_task" | "list_docs"
            | "read_doc" | "get_daily_report" | "list_daily_reports" => {
                assert_eq!(a["readOnlyHint"], true, "{name}")
            }
```

After the existing checks in that test, add:

```rust
    let ar = tools
        .iter()
        .find(|t| t["name"] == "add_daily_report_items")
        .unwrap();
    let mut lists = collect_enum(&ar["inputSchema"], &ar["inputSchema"]["properties"]["list"]);
    lists.sort();
    assert_eq!(lists, ["concerns", "consult", "notes"]);
    let ur = tools
        .iter()
        .find(|t| t["name"] == "update_daily_report")
        .unwrap();
    assert!(ur["inputSchema"]["properties"]["clear"].is_object());
```

Add a round-trip test at the end of the file (the harness's today is 2026-12-10):

```rust
#[tokio::test]
async fn a_daily_report_written_by_a_tool_reads_back() {
    let s = start().await;
    let r = s
        .call(
            "update_daily_report",
            json!({"date": "2026-12-10", "rating": 4, "learned": "わかった"}),
        )
        .await;
    assert_ne!(r["isError"], true, "{r}");
    let r = s
        .call(
            "add_daily_report_items",
            json!({"date": "2026-12-10", "list": "notes", "items": ["a", "b"]}),
        )
        .await;
    assert_ne!(r["isError"], true, "{r}");

    let r = s.call("get_daily_report", json!({"date": "2026-12-10"})).await;
    let v: Value = serde_json::from_str(text(&r)).unwrap();
    assert_eq!(v["report"]["rating"], 4);
    assert_eq!(v["report"]["notes"], json!(["a", "b"]));
    assert_eq!(v["report"]["learned"], "わかった");
    assert!(v["auto"]["tomorrow"].is_array());

    let r = s
        .call(
            "list_daily_reports",
            json!({"from": "2026-12-01", "to": "2026-12-31"}),
        )
        .await;
    let v: Value = serde_json::from_str(text(&r)).unwrap();
    assert_eq!(v[0]["date"], "2026-12-10");
    assert_eq!(v[0]["notes"], 2);
    assert_eq!(v[0]["learnedFirstLine"], "わかった");

    let r = s.call("get_daily_report", json!({"date": "2026-12-11"})).await;
    assert_eq!(r["isError"], true);
    assert!(text(&r).contains("先の日"));
    assert_eq!(s.rec.0.load(Ordering::SeqCst), 2);
}
```

- [ ] **Step 2: Run the tests to see them fail**

Run: `cd src-tauri && cargo test -p powertodo-mcp --test http 2>&1 | tail -8`
Expected: FAIL; `initialize_and_list_tools` shows the four names missing, and the round trip returns tool errors (unknown tool).

- [ ] **Step 3: Write the tools**

In `tools.rs`, extend the service import:

```rust
use crate::service::{
    AddTask, ReportChanges, ReportList, Service, TaskChanges, TaskQuery, TaskViewKind,
};
```

Add the parameter structs after `UpdateDocParams`:

```rust
#[derive(Debug, Deserialize, JsonSchema)]
pub struct DailyReportRef {
    /// 日付 (YYYY-MM-DD)。今日より後の日は使えない。
    pub date: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListDailyReportsParams {
    /// 期間の最初の日 (YYYY-MM-DD)。
    pub from: String,
    /// 期間の最後の日 (YYYY-MM-DD)。
    pub to: String,
    /// このタグが付いた日だけを返す。
    #[serde(default)]
    pub tag: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct UpdateDailyReportParams {
    /// 日付 (YYYY-MM-DD)。今日より後の日は使えない。
    pub date: String,
    /// 評価 (1〜5)。
    #[serde(default)]
    pub rating: Option<u8>,
    /// タグ (いまのタグをこの一覧で置き換える)。
    #[serde(default)]
    pub tags: Option<Vec<String>>,
    /// 作業メモ (いまの一覧を置き換える)。
    #[serde(default)]
    pub notes: Option<Vec<String>>,
    /// 相談したいこと (いまの一覧を置き換える)。
    #[serde(default)]
    pub consult: Option<Vec<String>>,
    /// 懸念点 (いまの一覧を置き換える)。
    #[serde(default)]
    pub concerns: Option<Vec<String>>,
    /// わかったこと。
    #[serde(default)]
    pub learned: Option<String>,
    /// 明日へのメモ。
    #[serde(default)]
    pub tomorrow_note: Option<String>,
    /// 空にする欄。rating、tags、notes、consult、concerns、learned、tomorrow_note のどれか。
    #[serde(default)]
    pub clear: Vec<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AddDailyReportItemsParams {
    /// 日付 (YYYY-MM-DD)。今日より後の日は使えない。
    pub date: String,
    /// 足す先の一覧。notes (作業メモ)、consult (相談したいこと)、concerns (懸念点)。
    pub list: ReportList,
    /// 足す項目。一覧の最後に、この順で入る。
    pub items: Vec<String>,
}
```

Add the four tools at the end of the `#[tool_router] impl PowerToDoTools` block, after `update_doc`:

```rust
    #[tool(
        name = "get_daily_report",
        title = "日報を読む",
        description = "その日の日報を返します。report は手で書いた欄 (rating 評価、tags タグ、notes 作業メモ、consult 相談したいこと、concerns 懸念点、learned わかったこと、tomorrowNote 明日へのメモ) で、すべての端末の分を合わせた値です。auto は自動の部分 (done その日に完了したタスク、points カルマの点、tomorrow 次の日が期限のタスク)、health はその日のヘルスケアです。カレンダーの予定は含みません。",
        annotations(title = "日報を読む", read_only_hint = true)
    )]
    async fn get_daily_report(
        &self,
        Parameters(p): Parameters<DailyReportRef>,
    ) -> Result<CallToolResult, ErrorData> {
        self.run("get_daily_report", move |s| s.get_daily_report(&p.date))
            .await
    }

    #[tool(
        name = "list_daily_reports",
        title = "日報の一覧",
        description = "期間 (from から to まで) に書いた日報を、新しい日から返します。日付、評価、タグ、各一覧の件数 (notes、consult、concerns)、わかったことの最初の行が入ります。tag で絞れます。",
        annotations(title = "日報の一覧", read_only_hint = true)
    )]
    async fn list_daily_reports(
        &self,
        Parameters(p): Parameters<ListDailyReportsParams>,
    ) -> Result<CallToolResult, ErrorData> {
        self.run("list_daily_reports", move |s| {
            s.list_daily_reports(&p.from, &p.to, p.tag.as_deref())
        })
        .await
    }

    #[tool(
        name = "update_daily_report",
        title = "日報を直す",
        description = "日報の欄を書き換えます。渡した欄だけが変わります。一覧の欄 (tags、notes、consult、concerns) は丸ごと置き換わるので、項目を足すだけなら add_daily_report_items を使ってください。欄を空にするときは clear に名前を入れます。rating は 1〜5。",
        annotations(
            title = "日報を直す",
            read_only_hint = false,
            destructive_hint = true
        )
    )]
    async fn update_daily_report(
        &self,
        Parameters(p): Parameters<UpdateDailyReportParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let changes = ReportChanges {
            rating: p.rating,
            tags: p.tags,
            notes: p.notes,
            consult: p.consult,
            concerns: p.concerns,
            learned: p.learned,
            tomorrow_note: p.tomorrow_note,
            clear: p.clear,
        };
        self.run("update_daily_report", move |s| {
            s.update_daily_report(&p.date, changes)
        })
        .await
    }

    #[tool(
        name = "add_daily_report_items",
        title = "日報に項目を足す",
        description = "日報の一覧 (notes 作業メモ、consult 相談したいこと、concerns 懸念点) の最後に項目を足します。ほかの端末で書いた項目は残ります。空の項目は無視します。",
        annotations(
            title = "日報に項目を足す",
            read_only_hint = false,
            destructive_hint = true
        )
    )]
    async fn add_daily_report_items(
        &self,
        Parameters(p): Parameters<AddDailyReportItemsParams>,
    ) -> Result<CallToolResult, ErrorData> {
        self.run("add_daily_report_items", move |s| {
            s.add_daily_report_items(&p.date, p.list, &p.items)
        })
        .await
    }
```

Change the `#[tool_handler]` instructions to:

```rust
    instructions = "PowerToDo のタスク、ドキュメント、日報を読み書きします。日付は YYYY-MM-DD、時刻は HH:MM。タスクは project と no で指します。日報は date で指し、今日より後の日は使えません。"
```

- [ ] **Step 4: Run the tests to see them pass**

Run: `cd src-tauri && rustfmt --edition 2024 mcp/src/tools.rs mcp/tests/http.rs && cargo test -p powertodo-mcp 2>&1 | grep -E "test result|FAILED|panicked"`
Expected: every "test result: ok", no FAILED.

- [ ] **Step 5: Update the docs**

`docs/internal/duet-mcp.md`, section 「ツール」:
- Change the first line to: `16 個ある。書き込みの 8 つはすべて destructive として印が付くので、Claude は書き込みのたびに確認を取る。削除のツールは無い。`
- Add these rows at the end of the table:

```markdown
| `get_daily_report` | 読む | その日の日報。`report` は手で書いた欄 (すべての端末の分を合わせた値)、`auto` は自動の部分 (その日に完了したタスク、カルマの点、次の日が期限のタスク)、`health` はその日のヘルスケア。カレンダーの予定は返さない (サーバーは Google のトークンを持たない) |
| `list_daily_reports` | 読む | `from` から `to` までの書いた日を、新しい日から返す。日付、評価、タグ、各一覧の件数、わかったことの最初の行。`tag` で絞れる。`from` が `to` より後だとエラー。`to` は先の日でもよい |
| `update_daily_report` | 書く | 渡した欄だけを書き換える。一覧の欄は丸ごと置き換わる。空にするときは `clear` (同じ欄を書き換えと `clear` の両方に入れるとエラー)。先の日はエラー |
| `add_daily_report_items` | 書く | `notes`、`consult`、`concerns` のどれかの最後に項目を足す。ほかの端末で書いた項目は残る。空の項目は無視し、すべて空ならエラー |
```

- In section 「何をどこに書くか」, add after the データフォルダ line: `- 日報: サーバーは端末 ID \`mcp\` として \`_journal/mcp.jsonl\` だけに書く (完了の記録 \`_activity/mcp.jsonl\` と同じ ID)。ログに日報の文は出さない。`

`docs/internal/data-model.md`, section 「日報 (`_journal/`)」: add a bullet after the sentence 「書くのはその端末だけである。」's paragraph, in the bullet list: `- MCP サーバーも 1 台の端末として \`_journal/mcp.jsonl\` に書く。`

`docs/internal/hand-checks.md`: add two rows after P.26:

```markdown
| P.27 | Claude と Mac | Claude で「今日の日報の作業メモに〇〇を足して」と頼む。同期のあと Mac で日報を開く | 作業メモの最後に〇〇がある。Mac で書いていた項目も残っている |
| P.28 | Claude | 「先週の日報をまとめて」と頼む | 書いた日の評価、タグ、わかったことの最初の行をもとに答える。カレンダーの予定は出てこない |
```

Run: `npm run test:docs 2>&1 | grep -E "^ℹ (pass|fail)"`
Expected: fail 0.

- [ ] **Step 6: Run everything and commit**

Run: `cd src-tauri && cargo test --workspace > /tmp/t3.log 2>&1; grep -E "FAILED|panicked|^error" /tmp/t3.log; grep -c "test result: ok" /tmp/t3.log`
Expected: no FAILED, panicked or error lines; 12 "test result: ok" lines.

```bash
git add src-tauri/mcp/src/tools.rs src-tauri/mcp/tests/http.rs docs/internal/duet-mcp.md docs/internal/data-model.md docs/internal/hand-checks.md
git commit -m "feat(mcp): daily report tools"
```

---

## Not in this plan

- Deploying the new server to the raspi. Nothing runs against the raspi without the owner's go-ahead; `deploy/ansible/` needs no change because the binary is the only thing that changes.
- Calendar events in `get_daily_report` (spec §5: the server has no Google token).

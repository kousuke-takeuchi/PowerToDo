# Daily Report (plan 1) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A 日報 page per day on Mac and iPhone: seven hand-written fields saved to `_journal/<device>.jsonl` and merged field by field across devices, the automatic parts (done tasks, events, tomorrow, health, karma) computed on open, and a list with 日付ごと / 項目ごと views.

**Architecture:** Rust `core::store::journal` owns the file (one line per day per device, a timestamp per field, newest field wins on read). The sync engine's log pass gets a third folder `_journal`. Three Tauri commands (`journal_days`, `journal_save`, `journal_auto`) feed the screens. Pure helpers in `src/app/journal.ts` do date stepping, list building and patch handling; a hook `useJournal` holds the state and the 1 s autosave. Shared field components serve the desktop page (D-21) and the iPhone page (M-25).

**Tech Stack:** Rust 2024 (tauri 2, serde, serde_json, chrono), React 19 + TypeScript, node --test, Storybook.

**Spec:** `docs/superpowers/specs/2026-12-21-daily-report-design.md` (§1 to §4, §6, §7; §5 MCP is plan 2). Designs (approved 2026-12-21): `design/opendesign/screens/D-21.html`, `D-21b.html`, `D-21c.html`, `M-25.html`, `M-25b.html`, `M-25c.html`, `M-06.html` on branch `design/daily-report` (401eba1). Research: `docs/internal/research/2026-12-21-daily-report-survey.md`.

## Global Constraints

- Location `_journal/<端末ID>.jsonl`; one line per day per device; only the device writes its file (spec §4.1).
- Field keys exactly: `rating` (1-5 or `null`), `tags`, `notes`, `consult`, `concerns` (string arrays), `learned`, `tomorrowNote` (strings). Timestamps in `at`, RFC 3339 with offset, per field.
- Reading: per date and per field, the value with the newest `at` (compared as instants); equal instants go to the greater device id (spec §4.2).
- An emptied field is saved with its empty value and a new `at`; it beats older values.
- Unreadable lines and unknown keys survive a rewrite. A save that changes no value writes nothing.
- No write without a device id (same as health).
- Tags offered: 集中できた, 割り込みが多い, 疲れた, 体調が悪い, 外出・移動, 会議が多い. Stored as text; unknown tags still show as selected and can be removed.
- Future dates cannot be opened or saved.
- Autosave: 1 s after typing stops, on leaving a field, on changing the date and on closing the page. No save button.
- Older app versions ignore `_journal/` and keep working; `_journal/` is never archived.
- User-facing text Japanese; identifiers, comments, commit messages English. No `Co-Authored-By` or any AI attribution trailer.
- Values in tests, stories, docs and screenshots are invented.
- Docs change in the same commit as behaviour (`docs/03-desktop.md`, `docs/04-iphone.md`, `docs/internal/data-model.md`, `docs/internal/architecture.md`, `docs/internal/hand-checks.md`).

## Scope decisions

- Health on the page shows 睡眠, 歩数, アクティブエネルギー from `healthDays()` (already synced); the section is hidden when the day has none.
- Karma points of a day are the change of the karma total on that day (`summarize` run with `today = date`), hidden when karma is off.
- 明日が期限のタスク is computed from the current tasks (`views::upcoming(date + 1, 1)`); for past dates it is today's view of that day, as the spec says.
- List items are reordered with the item's 「…」 menu (上へ / 下へ / 削除). Drag reordering is left out (no drag engine on this page).
- The page reads events with `useCalendarEventsBetween(date, date + 1)`; with no linked calendar the event blocks are hidden.

## Review Focus

1. Editing on Mac and iPhone the same day must keep both edits when they touch different fields. Test: `the_newest_field_wins_across_devices` (Task 1).
2. Times from a device in another time zone must compare as instants. Test: `times_are_compared_as_instants` (Task 1).
3. Clearing a field (all list items removed) must reach the other devices, not be overwritten by the older value. Test: `an_empty_value_beats_an_older_one` (Task 1).
4. A sync conflict leaves two lines of one day in a device's own file; the next save must merge them, not drop one. Test: `two_lines_of_one_day_in_the_own_file_merge_on_save` (Task 1).
5. Autosave must not lose the last keystrokes when the page closes or the date changes inside the 1 s wait. Test: `takePending returns and clears the queued patch` (Task 5), used by the hook on date change and unmount (Task 5 Step 6).

---

### Task 1: The journal file (`core::store::journal`)

**Files:**
- Create: `src-tauri/core/src/store/journal.rs`
- Modify: `src-tauri/core/src/store/mod.rs` (add `pub mod journal;`)
- Modify: `src-tauri/core/src/store/paths.rs` (add `journal_dir`)

**Interfaces:**
- Produces:
  - `pub const JOURNAL_DIR: &str = "_journal";`
  - `pub enum Field { Rating, Tags, Notes, Consult, Concerns, Learned, TomorrowNote }` with `pub fn key(self) -> &'static str` and `pub const ALL: [Field; 7]`
  - `pub struct JournalPatch(pub BTreeMap<Field, serde_json::Value>)` with `pub fn from_json(map: &serde_json::Map<String, serde_json::Value>) -> AppResult<JournalPatch>`
  - `pub struct JournalDay { date: NaiveDate, rating: Option<u8>, tags: Vec<String>, notes: Vec<String>, consult: Vec<String>, concerns: Vec<String>, learned: String, tomorrow_note: String }` (serde camelCase) with `pub fn is_written(&self) -> bool`
  - `pub fn write_journal(paths: &Paths, device: &str, date: NaiveDate, patch: &JournalPatch, now: DateTime<FixedOffset>) -> AppResult<bool>` (true when the file changed)
  - `pub fn read_journal(paths: &Paths) -> AppResult<Vec<JournalDay>>` (merged, sorted by date, only days with at least one field)

- [ ] **Step 1: Add the folder path**

In `src-tauri/core/src/store/paths.rs`, next to `metrics_dir`:

```rust
    pub fn journal_dir(&self) -> PathBuf {
        self.data_dir.join(crate::store::journal::JOURNAL_DIR)
    }
```

In `src-tauri/core/src/store/mod.rs` add `pub mod journal;` next to `pub mod metrics;`.

- [ ] **Step 2: Write the failing tests**

Create `src-tauri/core/src/store/journal.rs` with the module doc, the public items as `todo!()` stubs (so the tests compile) and this test module:

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn paths() -> (tempfile::TempDir, Paths) {
        let dir = tempfile::tempdir().unwrap();
        let p = Paths { data_dir: dir.path().to_path_buf() };
        (dir, p)
    }
    fn d(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }
    fn t(s: &str) -> DateTime<FixedOffset> {
        DateTime::parse_from_rfc3339(s).unwrap()
    }
    fn patch(v: serde_json::Value) -> JournalPatch {
        JournalPatch::from_json(v.as_object().unwrap()).unwrap()
    }
    fn day(p: &Paths, date: &str) -> JournalDay {
        read_journal(p).unwrap().into_iter().find(|x| x.date == d(date)).unwrap()
    }

    #[test]
    fn a_saved_field_is_read_back() {
        let (_g, p) = paths();
        let changed = write_journal(&p, "mac-1", d("2026-12-21"), &patch(json!({"rating": 4, "learned": "早く寝る"})), t("2026-12-21T22:00:00+09:00")).unwrap();
        assert!(changed);
        let x = day(&p, "2026-12-21");
        assert_eq!(x.rating, Some(4));
        assert_eq!(x.learned, "早く寝る");
        assert!(x.tags.is_empty());
        assert!(x.is_written());
    }

    #[test]
    fn the_newest_field_wins_across_devices() {
        let (_g, p) = paths();
        write_journal(&p, "mac-1", d("2026-12-21"), &patch(json!({"rating": 3, "learned": "古い"})), t("2026-12-21T21:00:00+09:00")).unwrap();
        write_journal(&p, "iphone-1", d("2026-12-21"), &patch(json!({"learned": "新しい"})), t("2026-12-21T23:00:00+09:00")).unwrap();
        let x = day(&p, "2026-12-21");
        assert_eq!(x.learned, "新しい");
        assert_eq!(x.rating, Some(3), "a field only one device wrote is kept");
    }

    #[test]
    fn times_are_compared_as_instants() {
        let (_g, p) = paths();
        // 09:00 in Tokyo is 00:00 UTC; 01:30 UTC is later although its clock reads earlier.
        write_journal(&p, "mac-1", d("2026-12-21"), &patch(json!({"learned": "東京"})), t("2026-12-21T09:00:00+09:00")).unwrap();
        write_journal(&p, "iphone-1", d("2026-12-21"), &patch(json!({"learned": "ロンドン"})), t("2026-12-21T01:30:00+00:00")).unwrap();
        assert_eq!(day(&p, "2026-12-21").learned, "ロンドン");
    }

    #[test]
    fn the_same_instant_goes_to_the_greater_device_id() {
        let (_g, p) = paths();
        let at = t("2026-12-21T22:00:00+09:00");
        write_journal(&p, "b-dev", d("2026-12-21"), &patch(json!({"learned": "b"})), at).unwrap();
        write_journal(&p, "a-dev", d("2026-12-21"), &patch(json!({"learned": "a"})), at).unwrap();
        assert_eq!(day(&p, "2026-12-21").learned, "b");
    }

    #[test]
    fn an_empty_value_beats_an_older_one() {
        let (_g, p) = paths();
        write_journal(&p, "mac-1", d("2026-12-21"), &patch(json!({"concerns": ["納期"], "rating": 2})), t("2026-12-21T21:00:00+09:00")).unwrap();
        write_journal(&p, "iphone-1", d("2026-12-21"), &patch(json!({"concerns": [], "rating": null})), t("2026-12-21T22:00:00+09:00")).unwrap();
        let all = read_journal(&p).unwrap();
        assert!(all.iter().all(|x| x.date != d("2026-12-21")), "a day with every field empty is not listed");
    }

    #[test]
    fn saving_the_same_value_does_not_write() {
        let (_g, p) = paths();
        write_journal(&p, "mac-1", d("2026-12-21"), &patch(json!({"tags": ["疲れた"]})), t("2026-12-21T21:00:00+09:00")).unwrap();
        let file = p.journal_dir().join("mac-1.jsonl");
        let before = std::fs::read(&file).unwrap();
        let changed = write_journal(&p, "mac-1", d("2026-12-21"), &patch(json!({"tags": ["疲れた"]})), t("2026-12-21T22:00:00+09:00")).unwrap();
        assert!(!changed);
        assert_eq!(std::fs::read(&file).unwrap(), before);
    }

    #[test]
    fn the_own_file_keeps_one_line_per_day_unreadable_lines_and_unknown_keys() {
        let (_g, p) = paths();
        std::fs::create_dir_all(p.journal_dir()).unwrap();
        let file = p.journal_dir().join("mac-1.jsonl");
        std::fs::write(&file, "not json\n{\"date\":\"2026-12-20\",\"device\":\"mac-1\",\"learned\":\"x\",\"zzz\":1,\"at\":{\"learned\":\"2026-12-20T20:00:00+09:00\"}}\n").unwrap();
        write_journal(&p, "mac-1", d("2026-12-20"), &patch(json!({"rating": 5})), t("2026-12-20T21:00:00+09:00")).unwrap();
        write_journal(&p, "mac-1", d("2026-12-21"), &patch(json!({"rating": 4})), t("2026-12-21T21:00:00+09:00")).unwrap();
        write_journal(&p, "mac-1", d("2026-12-21"), &patch(json!({"rating": 3})), t("2026-12-21T22:00:00+09:00")).unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("not json\n"));
        assert!(text.contains("\"zzz\":1"));
        assert_eq!(text.lines().filter(|l| l.contains("\"2026-12-21\"")).count(), 1);
        let x = day(&p, "2026-12-20");
        assert_eq!((x.rating, x.learned.as_str()), (Some(5), "x"));
        assert_eq!(day(&p, "2026-12-21").rating, Some(3));
    }

    #[test]
    fn two_lines_of_one_day_in_the_own_file_merge_on_save() {
        let (_g, p) = paths();
        std::fs::create_dir_all(p.journal_dir()).unwrap();
        let file = p.journal_dir().join("mac-1.jsonl");
        // What a sync conflict leaves: both copies' lines, merged by id.
        std::fs::write(&file, concat!(
            "{\"id\":\"2026-12-21@a\",\"date\":\"2026-12-21\",\"device\":\"mac-1\",\"learned\":\"A\",\"at\":{\"learned\":\"2026-12-21T20:00:00+09:00\"}}\n",
            "{\"id\":\"2026-12-21@b\",\"date\":\"2026-12-21\",\"device\":\"mac-1\",\"notes\":[\"B\"],\"at\":{\"notes\":\"2026-12-21T20:30:00+09:00\"}}\n",
        )).unwrap();
        write_journal(&p, "mac-1", d("2026-12-21"), &patch(json!({"rating": 4})), t("2026-12-21T21:00:00+09:00")).unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert_eq!(text.lines().count(), 1);
        let x = day(&p, "2026-12-21");
        assert_eq!((x.learned.as_str(), x.notes.clone(), x.rating), ("A", vec!["B".to_string()], Some(4)));
    }

    #[test]
    fn a_patch_is_checked_and_tidied() {
        assert!(JournalPatch::from_json(json!({"rating": 6}).as_object().unwrap()).is_err());
        assert!(JournalPatch::from_json(json!({"mood": 1}).as_object().unwrap()).is_err());
        assert!(JournalPatch::from_json(json!({"notes": "x"}).as_object().unwrap()).is_err());
        let p = patch(json!({"notes": ["  a  ", "", " "], "learned": "  b \n"}));
        assert_eq!(p.0[&Field::Notes], json!(["a"]));
        assert_eq!(p.0[&Field::Learned], json!("b"));
    }
}
```

- [ ] **Step 3: Run the tests to see them fail**

Run: `cd src-tauri && cargo test -p powertodo-core store::journal`
Expected: FAIL (panics at `todo!()`).

- [ ] **Step 4: Implement the module**

Replace the stubs with:

```rust
//! The daily report's hand-written fields (spec 日報 §4): `_journal/<device>.jsonl`, one JSON
//! object per line and per day. Only the device writes its file. Every field carries its own
//! time in `at`; reading takes, per date and field, the newest value over all devices. A sync
//! conflict merges two copies by `id`, so a day can appear twice in one file; the next save
//! folds them into one line. Unreadable lines and unknown keys are kept.

use std::collections::BTreeMap;

use chrono::{DateTime, FixedOffset, NaiveDate};
use serde::Serialize;
use serde_json::{Map, Value};

use crate::error::{AppError, AppResult};
use crate::store::paths::Paths;

fn invalid(message: impl Into<String>) -> AppError {
    AppError::Invalid { message: message.into() }
}

pub const JOURNAL_DIR: &str = "_journal";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Field {
    Rating,
    Tags,
    Notes,
    Consult,
    Concerns,
    Learned,
    TomorrowNote,
}

impl Field {
    pub const ALL: [Field; 7] = [
        Field::Rating,
        Field::Tags,
        Field::Notes,
        Field::Consult,
        Field::Concerns,
        Field::Learned,
        Field::TomorrowNote,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Field::Rating => "rating",
            Field::Tags => "tags",
            Field::Notes => "notes",
            Field::Consult => "consult",
            Field::Concerns => "concerns",
            Field::Learned => "learned",
            Field::TomorrowNote => "tomorrowNote",
        }
    }

    fn from_key(k: &str) -> Option<Field> {
        Field::ALL.into_iter().find(|f| f.key() == k)
    }

    /// The value in its stored shape, or `None` when it has the wrong shape.
    fn tidy(self, v: &Value) -> Option<Value> {
        match self {
            Field::Rating => match v {
                Value::Null => Some(Value::Null),
                Value::Number(n) => n.as_u64().filter(|r| (1..=5).contains(r)).map(Value::from),
                _ => None,
            },
            Field::Tags | Field::Notes | Field::Consult | Field::Concerns => {
                let items = v.as_array()?;
                let mut out = Vec::new();
                for i in items {
                    let s = i.as_str()?.trim();
                    if !s.is_empty() {
                        out.push(Value::from(s));
                    }
                }
                Some(Value::Array(out))
            }
            Field::Learned | Field::TomorrowNote => Some(Value::from(v.as_str()?.trim())),
        }
    }

    fn is_empty(v: &Value) -> bool {
        match v {
            Value::Null => true,
            Value::Array(a) => a.is_empty(),
            Value::String(s) => s.is_empty(),
            _ => false,
        }
    }
}

/// The fields one save changes, already in their stored shape.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct JournalPatch(pub BTreeMap<Field, Value>);

impl JournalPatch {
    pub fn from_json(map: &Map<String, Value>) -> AppResult<JournalPatch> {
        let mut out = BTreeMap::new();
        for (k, v) in map {
            let field = Field::from_key(k)
                .ok_or_else(|| invalid(format!("日報に「{k}」という欄はありません")))?;
            let v = field
                .tidy(v)
                .ok_or_else(|| invalid(format!("日報の「{k}」の値が読めません")))?;
            out.insert(field, v);
        }
        Ok(JournalPatch(out))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JournalDay {
    pub date: NaiveDate,
    pub rating: Option<u8>,
    pub tags: Vec<String>,
    pub notes: Vec<String>,
    pub consult: Vec<String>,
    pub concerns: Vec<String>,
    pub learned: String,
    pub tomorrow_note: String,
}

impl JournalDay {
    pub fn is_written(&self) -> bool {
        self.rating.is_some()
            || !self.tags.is_empty()
            || !self.notes.is_empty()
            || !self.consult.is_empty()
            || !self.concerns.is_empty()
            || !self.learned.is_empty()
            || !self.tomorrow_note.is_empty()
    }

    fn set(&mut self, f: Field, v: &Value) {
        let list = |v: &Value| -> Vec<String> {
            v.as_array()
                .map(|a| a.iter().filter_map(|i| i.as_str().map(str::to_string)).collect())
                .unwrap_or_default()
        };
        match f {
            Field::Rating => self.rating = v.as_u64().and_then(|r| u8::try_from(r).ok()),
            Field::Tags => self.tags = list(v),
            Field::Notes => self.notes = list(v),
            Field::Consult => self.consult = list(v),
            Field::Concerns => self.concerns = list(v),
            Field::Learned => self.learned = v.as_str().unwrap_or_default().to_string(),
            Field::TomorrowNote => self.tomorrow_note = v.as_str().unwrap_or_default().to_string(),
        }
    }
}

/// One field's value with the time and device that wrote it.
#[derive(Debug, Clone)]
struct Stamped {
    at: DateTime<FixedOffset>,
    device: String,
    value: Value,
}

impl Stamped {
    fn newer_than(&self, other: &Stamped) -> bool {
        (self.at, &self.device) > (other.at, &other.device)
    }
}

type Fields = BTreeMap<Field, Stamped>;

/// The date and the stamped fields of one line; `None` for a line that is not a journal day.
fn parse_line(line: &[u8], fallback_device: &str) -> Option<(NaiveDate, Map<String, Value>, Fields)> {
    let obj: Map<String, Value> = serde_json::from_slice(line).ok()?;
    let date = NaiveDate::parse_from_str(obj.get("date")?.as_str()?, "%Y-%m-%d").ok()?;
    let device = obj
        .get("device")
        .and_then(Value::as_str)
        .unwrap_or(fallback_device)
        .to_string();
    let mut fields = Fields::new();
    if let Some(at) = obj.get("at").and_then(Value::as_object) {
        for f in Field::ALL {
            let (Some(t), Some(v)) = (at.get(f.key()).and_then(Value::as_str), obj.get(f.key())) else {
                continue;
            };
            let (Ok(t), Some(v)) = (DateTime::parse_from_rfc3339(t), f.tidy(v)) else {
                continue;
            };
            fields.insert(f, Stamped { at: t, device: device.clone(), value: v });
        }
    }
    Some((date, obj, fields))
}

fn fold(into: &mut Fields, from: Fields) {
    for (f, s) in from {
        match into.get(&f) {
            Some(cur) if !s.newer_than(cur) => {}
            _ => {
                into.insert(f, s);
            }
        }
    }
}

fn file_of(paths: &Paths, device: &str) -> std::path::PathBuf {
    paths.journal_dir().join(format!("{device}.jsonl"))
}

/// The line written for one day of this device: unknown keys of the newest old line, then the fields.
fn to_line(date: NaiveDate, device: &str, base: Map<String, Value>, fields: &Fields) -> String {
    let mut obj = base;
    let mut at = Map::new();
    for f in Field::ALL {
        obj.remove(f.key());
        if let Some(s) = fields.get(&f) {
            obj.insert(f.key().to_string(), s.value.clone());
            at.insert(f.key().to_string(), Value::from(s.at.to_rfc3339()));
        }
    }
    let newest = fields.values().map(|s| s.at).max();
    obj.insert(
        "id".into(),
        Value::from(format!("{date}@{}", newest.map(|t| t.to_rfc3339()).unwrap_or_default())),
    );
    obj.insert("date".into(), Value::from(date.to_string()));
    obj.insert("device".into(), Value::from(device));
    obj.insert("at".into(), Value::Object(at));
    serde_json::to_string(&obj).expect("a JSON object always serializes") + "\n"
}

/// Applies `patch` to `date` in this device's file. Returns whether the file changed.
pub fn write_journal(
    paths: &Paths,
    device: &str,
    date: NaiveDate,
    patch: &JournalPatch,
    now: DateTime<FixedOffset>,
) -> AppResult<bool> {
    let path = file_of(paths, device);
    let old_bytes = std::fs::read(&path).unwrap_or_default();
    let mut unreadable: Vec<String> = Vec::new();
    let mut days: BTreeMap<NaiveDate, (Map<String, Value>, Fields)> = BTreeMap::new();
    for line in old_bytes.split(|b| *b == b'\n') {
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        match parse_line(line, device) {
            Some((d, obj, fields)) => {
                let entry = days.entry(d).or_insert_with(|| (Map::new(), Fields::new()));
                entry.0 = obj; // unknown keys: the later line of a pair wins
                fold(&mut entry.1, fields);
            }
            None => unreadable.push(String::from_utf8_lossy(line).into_owned()),
        }
    }
    let had_duplicate = old_bytes
        .split(|b| *b == b'\n')
        .filter_map(|l| parse_line(l, device).map(|x| x.0))
        .filter(|d| *d == date)
        .count()
        > 1;
    let entry = days.entry(date).or_insert_with(|| (Map::new(), Fields::new()));
    let mut changed = had_duplicate;
    for (f, v) in &patch.0 {
        if entry.1.get(f).is_some_and(|s| &s.value == v) {
            continue;
        }
        entry.1.insert(*f, Stamped { at: now, device: device.to_string(), value: v.clone() });
        changed = true;
    }
    if !changed {
        return Ok(false);
    }
    let mut text: String = unreadable.iter().map(|l| format!("{l}\n")).collect();
    for (d, (obj, fields)) in days {
        if fields.is_empty() {
            continue;
        }
        text.push_str(&to_line(d, device, obj, &fields));
    }
    if text.as_bytes() == old_bytes.as_slice() {
        return Ok(false);
    }
    std::fs::create_dir_all(paths.journal_dir())?;
    let tmp = path.with_extension("jsonl.tmp");
    std::fs::write(&tmp, text.as_bytes())?;
    std::fs::rename(&tmp, &path)?;
    Ok(true)
}

/// Every device's days, merged field by field, sorted by date. Days with no field are left out.
pub fn read_journal(paths: &Paths) -> AppResult<Vec<JournalDay>> {
    let dir = paths.journal_dir();
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut by_date: BTreeMap<NaiveDate, Fields> = BTreeMap::new();
    for item in std::fs::read_dir(&dir)? {
        let path = item?.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let Some(stem) = name.strip_suffix(".jsonl") else {
            continue;
        };
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        for line in bytes.split(|b| *b == b'\n') {
            if let Some((d, _, fields)) = parse_line(line, stem) {
                fold(by_date.entry(d).or_default(), fields);
            }
        }
    }
    Ok(by_date
        .into_iter()
        .map(|(date, fields)| {
            let mut day = JournalDay { date, ..JournalDay::default() };
            for (f, s) in &fields {
                if !Field::is_empty(&s.value) {
                    day.set(*f, &s.value);
                }
            }
            day
        })
        .filter(JournalDay::is_written)
        .collect())
}
```

Notes for the implementer:
- `AppError::Invalid { message }` is the crate's validation error (`core/src/error.rs`); the local `invalid` helper builds it. Keep the Japanese messages.
- Keep `Field` ordering as declared: `JournalPatch` and `Fields` are `BTreeMap`s keyed by it, so output is stable.

- [ ] **Step 5: Run the tests to see them pass**

Run: `cd src-tauri && cargo test -p powertodo-core store::journal`
Expected: 9 passed.

- [ ] **Step 6: Commit**

```bash
git add src-tauri/core/src/store/journal.rs src-tauri/core/src/store/mod.rs src-tauri/core/src/store/paths.rs
git commit -m "feat(core): daily report fields in _journal, merged field by field"
```

---

### Task 2: A day's completions and karma change (`domain::karma`)

**Files:**
- Modify: `src-tauri/core/src/domain/karma.rs`

**Interfaces:**
- Consumes: `store::activity::Entry`, existing private `effective_done`, existing `summarize`.
- Produces:
  - `pub struct DoneItem { title: Option<String>, project: Option<String>, at: NaiveDateTime }` (serde camelCase, `at` as `%Y-%m-%dT%H:%M:%S`)
  - `pub fn done_on(entries: &[Entry], date: NaiveDate) -> Vec<DoneItem>` (oldest first)
  - `pub fn day_change(entries: &[Entry], s: &ProductivitySettings, week_start: &str, date: NaiveDate) -> Option<i64>` (`None` when karma is off)

- [ ] **Step 1: Write the failing tests** (in the existing `#[cfg(test)] mod tests` of `karma.rs`; reuse its helpers that build `done` / `undo` entries — they are the ones the existing tests call; if their names differ from `done_at` / `undo_of` below, use the existing names)

```rust
    #[test]
    fn done_on_lists_the_days_completions_without_undone_ones() {
        let a = done_at("2026-12-21T09:00:00", "仕事", 1, "見積書を送る");
        let b = done_at("2026-12-21T10:00:00", "仕事", 2, "週報を書く");
        let c = done_at("2026-12-20T23:59:00", "仕事", 3, "前の日");
        let u = undo_of(&b, "2026-12-21T10:05:00");
        let items = done_on(&[a, b, c, u], NaiveDate::from_ymd_opt(2026, 12, 21).unwrap());
        let titles: Vec<_> = items.iter().map(|i| i.title.clone().unwrap()).collect();
        assert_eq!(titles, vec!["見積書を送る".to_string()]);
    }

    #[test]
    fn day_change_is_the_karma_gained_that_day() {
        let s = ProductivitySettings { karma: true, daily_goal: 0, weekly_goal: 0, days_off: vec![], ..ProductivitySettings::default() };
        let e = vec![
            done_at("2026-12-20T09:00:00", "仕事", 1, "a"),
            done_at("2026-12-21T09:00:00", "仕事", 2, "b"),
            done_at("2026-12-21T10:00:00", "仕事", 3, "c"),
        ];
        let d = NaiveDate::from_ymd_opt(2026, 12, 21).unwrap();
        let expected: i64 = e[1..].iter().map(points_for).sum();
        assert_eq!(day_change(&e, &s, "mon", d), Some(expected));
        let off = ProductivitySettings { karma: false, ..s };
        assert_eq!(day_change(&e, &off, "mon", d), None);
    }
```

If `ProductivitySettings` has no `Default`, build it the way the existing karma tests do.

- [ ] **Step 2: Run to see them fail**

Run: `cd src-tauri && cargo test -p powertodo-core domain::karma`
Expected: FAIL to compile (`done_on`, `day_change` not found).

- [ ] **Step 3: Implement**

Add to `karma.rs`:

```rust
/// One completion on the daily report (spec 日報 §1.2): the name it had when it was completed.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DoneItem {
    pub title: Option<String>,
    pub project: Option<String>,
    #[serde(serialize_with = "ser_at")]
    pub at: NaiveDateTime,
}

fn ser_at<S: serde::Serializer>(v: &NaiveDateTime, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&v.format("%Y-%m-%dT%H:%M:%S").to_string())
}

/// Completions of `date` that were not undone, oldest first.
pub fn done_on(entries: &[Entry], date: NaiveDate) -> Vec<DoneItem> {
    let mut out: Vec<DoneItem> = effective_done(entries)
        .into_iter()
        .filter(|e| e.at.date() == date)
        .map(|e| DoneItem { title: e.title.clone(), project: e.project.clone(), at: e.at })
        .collect();
    out.sort_by_key(|i| i.at);
    out
}

/// The change of the karma total on `date` (the summary as it stood at the end of that day).
pub fn day_change(entries: &[Entry], s: &ProductivitySettings, week_start: &str, date: NaiveDate) -> Option<i64> {
    let k = summarize(entries, s, week_start, date).karma?;
    let n = k.trend.len();
    let today = k.trend.get(n.checked_sub(1)?)?.1;
    let before = n.checked_sub(2).and_then(|i| k.trend.get(i)).map_or(0, |x| x.1);
    Some(today - before)
}
```

- [ ] **Step 4: Run to see them pass**

Run: `cd src-tauri && cargo test -p powertodo-core domain::karma`
Expected: all pass.

- [ ] **Step 5: Commit**

```bash
git add src-tauri/core/src/domain/karma.rs
git commit -m "feat(core): a day's completions and karma change for the daily report"
```

---

### Task 3: Sync `_journal` with the log pass

**Files:**
- Modify: `src-tauri/core/src/sync/mod.rs` (`LogFolder::Journal`, `JOURNAL_KEY_PREFIX`)
- Modify: `src-tauri/core/src/sync/engine.rs` (`SyncReport.journal`, `SyncHost::journal_changed`, the arms and the post-run listing)
- Modify: `src-tauri/core/src/sync/backend.rs` (test doubles: wipe/empty for the new folder)
- Modify: `src-tauri/core/src/sync/webdav.rs` (folder listing arm and tests)
- Modify: `src-tauri/src/sync/gdrive.rs` (`log_prop` arm and tests)
- Modify: `src-tauri/src/commands/mod.rs` (`journal_changed` emits `journal-changed`)
- Modify: `src/api/events.ts` (`onJournalChanged`)
- Modify: `docs/internal/architecture.md`, `docs/internal/data-model.md`

**Interfaces:**
- Consumes: `LogFolder` (`dir()`, `key_prefix()`, `ALL`), `is_log_key`, `with_log`, `write_merged_lines` (existing).
- Produces: `LogFolder::Journal` (`dir() == "_journal"`, `key_prefix() == "_journal/"`), `SyncReport.journal: Vec<String>`, `SyncHost::journal_changed(&self, files: &[String])` (default no-op), event `journal-changed` `{ files: string[] }`, TS `onJournalChanged(cb: (files: string[]) => void): () => void`.

- [ ] **Step 1: Write the failing tests**

Copy the two metrics tests added in commit `119ef58` and switch them to the new folder:
- in `engine.rs`: `a_metrics_file_is_synced_like_the_log_and_never_archived` becomes `a_journal_file_is_synced_like_the_log_and_never_archived`, and `a_wiped_remote_metrics_folder_is_filled_again` becomes `a_wiped_remote_journal_folder_is_filled_again`. Replace `LogFolder::Metrics` with `LogFolder::Journal`, `_metrics/health.dev-a.jsonl` with `_journal/dev-a.jsonl`, `report.metrics` with `report.journal`, and the written line with `{"id":"2026-12-21@x","date":"2026-12-21","device":"dev-a","learned":"a","at":{"learned":"2026-12-21T21:00:00+09:00"}}`.
- in `webdav.rs` and `gdrive.rs`: copy the metrics variants of the list/upload tests (`list_log(LogFolder::Metrics)` ones) to `LogFolder::Journal`.

Find them with: `git show 119ef58 -- src-tauri/core/src/sync/engine.rs src-tauri/core/src/sync/webdav.rs src-tauri/src/sync/gdrive.rs | grep -n "fn .*metrics"`.

- [ ] **Step 2: Run to see them fail**

Run: `cd src-tauri && cargo test -p powertodo-core sync:: 2>&1 | tail -5`
Expected: FAIL to compile (`LogFolder::Journal` not found).

- [ ] **Step 3: Add the folder**

In `sync/mod.rs`:

```rust
/// The same as [`ACTIVITY_KEY_PREFIX`] for the daily report's fields (spec 日報 §4.3).
pub const JOURNAL_KEY_PREFIX: &str = "_journal/";
```

Add `Journal` to `LogFolder` (doc comment `/// \`_journal/\`: the daily report's hand-written fields.`), `ALL: [LogFolder; 3] = [Activity, Metrics, Journal]`, `dir()` arm `"_journal"`, `key_prefix()` arm `JOURNAL_KEY_PREFIX`, and update the doc of `is_log_key` to name `_journal/<leaf>.jsonl`.

Then fix every non-exhaustive `match folder` the compiler reports. The known places:
- `engine.rs` around the log pass (`match folder { LogFolder::Activity => report.activity.push(..), LogFolder::Metrics => report.metrics.push(..) }`): add `LogFolder::Journal => report.journal.push(name.clone())`.
- `engine.rs` after the pass (`host.activity_changed` / `host.metrics_changed`): add `LogFolder::Journal => host.journal_changed(&changed)`.
- `SyncHost`: add
  ```rust
      /// Journal files (leaf names) a run wrote here: the daily report reads again.
      fn journal_changed(&self, _files: &[String]) {}
  ```
- `SyncReport`: add `/// Daily report files (`_journal/`, leaf names) this run uploaded, downloaded or merged.` `pub journal: Vec<String>,`
- The post-run listing (the `if ... && let Ok(metrics_files) = target.backend.list_log(LogFolder::Metrics).await` block): add `|| !report.journal.is_empty()` to the condition, list `LogFolder::Journal` the same way, wrap `files` with `with_log(LogFolder::Journal, files, journal_files...)`, and chain `report.journal` keys (`format!("{}{n}", LogFolder::Journal.key_prefix())`) into `activity_keys`.
- `webdav.rs` (around line 661, `else if let Some(folder) = LogFolder::ALL ...`): iterating `ALL` picks the new folder up; check the code compiles and the copied test passes.
- `backend.rs` test double: next to `self.wipe_log(LogFolder::Metrics)` / `self.empty_log(LogFolder::Metrics)` add the `Journal` lines.
- `gdrive.rs` `log_prop`: add `LogFolder::Journal => "journal"`.

In `src-tauri/src/commands/mod.rs`, next to `metrics_changed`:

```rust
    fn journal_changed(&self, files: &[String]) {
        let _ = self
            .app
            .emit("journal-changed", serde_json::json!({ "files": files }));
    }
```

In `src/api/events.ts`, after `onMetricsChanged`:

```ts
/** `journal-changed`: daily report files (`<device>.jsonl`) written here or by a sync. */
export function onJournalChanged(cb: (files: string[]) => void): () => void {
  return subscribe<{ files: string[] }>("journal-changed", (p) => cb(p.files));
}
```

- [ ] **Step 4: Run the sync tests**

Run: `cd src-tauri && cargo test -p powertodo-core sync:: 2>&1 | grep -E "test result|FAILED"` and `cargo test -p powertodo gdrive 2>&1 | grep -E "test result|FAILED"`.
Expected: `test result: ok` lines, no `FAILED`.

- [ ] **Step 5: Docs**

- `docs/internal/data-model.md`: add a section after 「ヘルスケアのまとめ (`_metrics/`)」:

  ```markdown
  ## 日報 (`_journal/`)

  日報の手で書いた欄である。端末ごとに 1 ファイル (`_journal/<端末ID>.jsonl`) で、1 行が 1 日である。書くのはその端末だけである。

  ```json
  {"id":"2026-12-21@2026-12-21T22:12:40+09:00","date":"2026-12-21","device":"mac-1",
   "rating":4,"tags":["集中できた"],"notes":["電話で見積もりの相談"],"consult":[],"concerns":["納期が近い"],
   "learned":"…","tomorrowNote":"…",
   "at":{"rating":"2026-12-21T22:10:05+09:00","tags":"2026-12-21T22:10:05+09:00","notes":"2026-12-21T22:12:40+09:00","consult":"2026-12-21T22:12:40+09:00","concerns":"2026-12-21T22:12:40+09:00"}}
  ```

  - 欄は `rating` (1 から 5、無しは `null`)、`tags`、`notes` (作業メモ)、`consult` (相談したいこと)、`concerns` (懸念点)、`learned` (わかったこと)、`tomorrowNote` (明日へのメモ)。
  - `at` は欄ごとの、最後に直した日時 (オフセット付きの RFC 3339)。
  - 読むときは、全端末のファイルから、日付ごと、欄ごとに `at` がいちばん新しい値を使う。時刻は瞬間として比べ、同じなら端末 ID の文字順で後の端末を使う。空にした欄も、空の値と `at` を持つので、消したことが他の端末に届く。
  - 書くときは、自分のファイルの、その日の行の欄を差し替える。1 日 1 行に保ち、読めない行と知らないキーは残す。値が変わらない保存は書かない。
  - 同期は `_activity/`、`_metrics/` と同じ (行の `id` で合わせ、アーカイブしない)。同期先の `_journal/` が消えたら、手元のファイルを上げ直す。
  - 古い版は `_journal/` を知らない。無視するだけで壊れない。
  ```

- `docs/internal/architecture.md`: where `_metrics` is named next to `_activity` in the sync description, add `_journal`.

- [ ] **Step 6: Run the doc check and commit**

Run: `npm run test:docs`
Expected: `fail 0`.

```bash
git add src-tauri/core/src/sync src-tauri/src/sync/gdrive.rs src-tauri/src/commands/mod.rs src/api/events.ts docs/internal/architecture.md docs/internal/data-model.md
git commit -m "feat(sync): sync _journal like the completion log"
```

---

### Task 4: Journal commands

**Files:**
- Create: `src-tauri/src/commands/journal.rs`
- Modify: `src-tauri/src/commands/mod.rs` (`pub mod journal;`)
- Modify: `src-tauri/src/lib.rs` (register the three commands next to `commands::health::health_days`)
- Modify: `src/types/model.ts`, `src/api/client.ts`

**Interfaces:**
- Consumes: Task 1 (`write_journal`, `read_journal`, `JournalPatch`, `JournalDay`), Task 2 (`done_on`, `day_change`, `DoneItem`), `views::upcoming`, `with_store`, `AppState`, `SyncReason::AfterSave`.
- Produces:
  - `journal_days() -> Vec<JournalDay>`
  - `journal_save(date: String, patch: serde_json::Map<String, Value>) -> JournalDay` (the merged day after saving)
  - `journal_auto(date: String) -> JournalAuto { done: Vec<DoneItem>, points: Option<i64>, tomorrow: Vec<Task> }`
  - TS types `JournalDay`, `JournalPatch`, `JournalDoneItem`, `JournalAuto`; client `journalDays()`, `journalSave(date, patch)`, `journalAuto(date)`.

- [ ] **Step 1: Write the failing test** (pure part: the date check)

In `journal.rs`:

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_future_date_is_refused() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 21).unwrap();
        assert!(check_date("2026-12-21", today).is_ok());
        assert!(check_date("2026-12-20", today).is_ok());
        assert!(check_date("2026-12-22", today).is_err());
        assert!(check_date("2026-13-01", today).is_err());
    }
}
```

- [ ] **Step 2: Run to see it fail**

Run: `cd src-tauri && cargo test -p powertodo commands::journal` (the app package is `powertodo`)
Expected: FAIL to compile.

- [ ] **Step 3: Implement**

```rust
//! The daily report (spec 日報): the hand-written fields in `_journal/`, and the automatic parts
//! computed on open (done tasks, karma change, tasks due the next day).

use chrono::NaiveDate;
use serde::Serialize;
use serde_json::{Map, Value};
use tauri::{AppHandle, Emitter, State};

use super::{AppState, with_store};
use crate::domain::karma::{self, DoneItem};
use crate::domain::model::Task;
use crate::domain::views;
use crate::error::{AppError, AppResult};
use crate::store::activity;
use crate::store::journal::{self, JournalDay, JournalPatch};
use crate::sync::SyncReason;

fn invalid(message: impl Into<String>) -> AppError {
    AppError::Invalid { message: message.into() }
}

fn check_date(date: &str, today: NaiveDate) -> AppResult<NaiveDate> {
    let d = NaiveDate::parse_from_str(date, "%Y-%m-%d")
        .map_err(|_| invalid(format!("日付が読めません: {date}")))?;
    if d > today {
        return Err(invalid("先の日の日報は書けません"));
    }
    Ok(d)
}

#[tauri::command]
pub async fn journal_days(state: State<'_, AppState>) -> AppResult<Vec<JournalDay>> {
    with_store(state.inner(), |s| journal::read_journal(s.paths()))
}

#[tauri::command]
pub async fn journal_save(
    date: String,
    patch: Map<String, Value>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> AppResult<JournalDay> {
    let patch = JournalPatch::from_json(&patch)?;
    let Some(device) = state.lock_settings().device_id.clone() else {
        return Err(invalid("この端末の ID がまだ無いため、日報を保存できません"));
    };
    let now = chrono::Local::now().fixed_offset();
    let (changed, day) = with_store(state.inner(), |s| {
        let d = check_date(&date, s.today())?;
        let changed = journal::write_journal(s.paths(), &device, d, &patch, now)?;
        let day = journal::read_journal(s.paths())?
            .into_iter()
            .find(|x| x.date == d)
            .unwrap_or(JournalDay { date: d, ..JournalDay::default() });
        Ok((changed, day))
    })?;
    if changed {
        state.sync.request(SyncReason::AfterSave);
        let _ = app.emit("journal-changed", serde_json::json!({ "files": [format!("{device}.jsonl")] }));
    }
    Ok(day)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JournalAuto {
    pub done: Vec<DoneItem>,
    pub points: Option<i64>,
    pub tomorrow: Vec<Task>,
}

#[tauri::command]
pub async fn journal_auto(date: String, state: State<'_, AppState>) -> AppResult<JournalAuto> {
    with_store(state.inner(), |s| {
        let d = check_date(&date, s.today())?;
        let entries = activity::read_all(s.paths())?;
        let next = d.succ_opt().unwrap_or(d);
        let tomorrow = views::upcoming(&s.all_tasks(), next, 1)
            .into_iter()
            .next()
            .map(|g| g.tasks)
            .unwrap_or_default();
        Ok(JournalAuto {
            done: karma::done_on(&entries, d),
            points: karma::day_change(&entries, &s.productivity_settings(), &s.settings().week_start, d),
            tomorrow,
        })
    })
}
```

Adjust the `use` paths to the crate's real ones (the app crate re-exports core modules; copy the `use` lines of `commands/productivity.rs` and `commands/health.rs`, e.g. `crate::store::activity`, `crate::domain::karma`). `SyncReason` is imported in `commands/health.rs`; use the same path.

Register in `src-tauri/src/lib.rs` after `commands::health::health_days,`:

```rust
            commands::journal::journal_days,
            commands::journal::journal_save,
            commands::journal::journal_auto,
```

In `src/types/model.ts`:

```ts
/** Daily report fields (spec 日報 §1.1). */
export interface JournalDay { date: string; rating: number | null; tags: string[]; notes: string[]; consult: string[]; concerns: string[]; learned: string; tomorrowNote: string; }
export type JournalField = "rating" | "tags" | "notes" | "consult" | "concerns" | "learned" | "tomorrowNote";
export type JournalPatch = Partial<Pick<JournalDay, JournalField>>;
export interface JournalDoneItem { title: string | null; project: string | null; at: string; }
export interface JournalAuto { done: JournalDoneItem[]; points: number | null; tomorrow: Task[]; }
```

In `src/api/client.ts` (import the types like the others):

```ts
  journalDays: () => invoke<JournalDay[]>("journal_days"),
  journalSave: (date: string, patch: JournalPatch) => invoke<JournalDay>("journal_save", { date, patch }),
  journalAuto: (date: string) => invoke<JournalAuto>("journal_auto", { date }),
```

- [ ] **Step 4: Run the tests and the type check**

Run: `cd src-tauri && cargo test -p powertodo commands::journal && cd .. && npx tsc --noEmit`
Expected: 1 passed; no type errors.

- [ ] **Step 5: Commit**

```bash
git add src-tauri/src/commands/journal.rs src-tauri/src/commands/mod.rs src-tauri/src/lib.rs src/types/model.ts src/api/client.ts
git commit -m "feat: daily report commands"
```

---

### Task 5: Pure helpers and the hook (`src/app/journal.ts`, `src/app/useJournal.ts`)

**Files:**
- Create: `src/app/journal.ts`, `src/app/journal.test.ts`, `src/app/useJournal.ts`

**Interfaces:**
- Consumes: Task 4 types and client; `useCalendarEventsBetween`, `eventsOn` (existing); `api.healthDays()` (existing); `onJournalChanged` (Task 3), `onActivityChanged`, `onMetricsChanged` (existing).
- Produces:
  - `JOURNAL_TAGS: readonly string[]`
  - `emptyDay(date: string): JournalDay`
  - `isWritten(d: JournalDay): boolean`
  - `stepDate(date: string, delta: number, today: string): string | null`
  - `applyPatch(d: JournalDay, p: JournalPatch): JournalDay`
  - `tidyList(items: string[]): string[]`
  - `moveItem(items: string[], index: number, delta: -1 | 1): string[]`
  - `firstLine(text: string): string`
  - `writtenDays(days: JournalDay[], tag: string | null): JournalDay[]` (newest first)
  - `itemsAcross(days: JournalDay[], tag: string | null): { consult: { text: string; date: string }[]; concerns: { text: string; date: string }[] }`
  - `ratings(days: JournalDay[]): Record<string, number>`
  - `class PatchQueue { add(p: JournalPatch): void; takePending(): JournalPatch | null }`
  - `useJournal(today: string)` returning `{ date, setDate, day, days, auto, events, tomorrowEvents, health, save, flush, error }`

- [ ] **Step 1: Write the failing tests** (`src/app/journal.test.ts`)

```ts
import { test } from "node:test";
import assert from "node:assert/strict";
import { applyPatch, emptyDay, firstLine, isWritten, itemsAcross, moveItem, PatchQueue, ratings, stepDate, tidyList, writtenDays } from "./journal.ts";

const day = (date: string, over: Partial<ReturnType<typeof emptyDay>> = {}) => ({ ...emptyDay(date), ...over });

test("stepDate never goes past today", () => {
  assert.equal(stepDate("2026-12-20", 1, "2026-12-21"), "2026-12-21");
  assert.equal(stepDate("2026-12-21", 1, "2026-12-21"), null);
  assert.equal(stepDate("2026-12-01", -1, "2026-12-21"), "2026-11-30");
});

test("isWritten is false for an empty day", () => {
  assert.equal(isWritten(emptyDay("2026-12-21")), false);
  assert.equal(isWritten(day("2026-12-21", { rating: 3 })), true);
  assert.equal(isWritten(day("2026-12-21", { learned: "x" })), true);
});

test("applyPatch replaces only the given fields", () => {
  const d = applyPatch(day("2026-12-21", { rating: 2, learned: "a" }), { learned: "b" });
  assert.equal(d.rating, 2);
  assert.equal(d.learned, "b");
});

test("tidyList trims and drops empty items", () => {
  assert.deepEqual(tidyList(["  a ", "", "  "]), ["a"]);
});

test("moveItem moves within bounds", () => {
  assert.deepEqual(moveItem(["a", "b", "c"], 1, -1), ["b", "a", "c"]);
  assert.deepEqual(moveItem(["a", "b"], 0, -1), ["a", "b"]);
  assert.deepEqual(moveItem(["a", "b"], 1, 1), ["a", "b"]);
});

test("firstLine takes the first non-empty line", () => {
  assert.equal(firstLine("\n  一行目\n二行目"), "一行目");
  assert.equal(firstLine(""), "");
});

test("writtenDays lists written days newest first and filters by tag", () => {
  const ds = [day("2026-12-19", { tags: ["疲れた"] }), emptyDay("2026-12-20"), day("2026-12-21", { rating: 4 })];
  assert.deepEqual(writtenDays(ds, null).map((d) => d.date), ["2026-12-21", "2026-12-19"]);
  assert.deepEqual(writtenDays(ds, "疲れた").map((d) => d.date), ["2026-12-19"]);
});

test("itemsAcross lists consult and concerns newest first", () => {
  const ds = [day("2026-12-19", { concerns: ["古い"] }), day("2026-12-21", { consult: ["相談"], concerns: ["新しい"], tags: ["疲れた"] })];
  const all = itemsAcross(ds, null);
  assert.deepEqual(all.concerns.map((x) => x.text), ["新しい", "古い"]);
  assert.deepEqual(all.consult, [{ text: "相談", date: "2026-12-21" }]);
  assert.deepEqual(itemsAcross(ds, "疲れた").concerns.map((x) => x.text), ["新しい"]);
});

test("ratings maps written dates to their rating", () => {
  assert.deepEqual(ratings([day("2026-12-21", { rating: 4 }), day("2026-12-20", { learned: "x" })]), { "2026-12-21": 4 });
});

test("takePending returns and clears the queued patch", () => {
  const q = new PatchQueue();
  q.add({ learned: "a" });
  q.add({ rating: 3 });
  q.add({ learned: "ab" });
  assert.deepEqual(q.takePending(), { learned: "ab", rating: 3 });
  assert.equal(q.takePending(), null);
});
```

- [ ] **Step 2: Run to see them fail**

Run: `node --test src/app/journal.test.ts`
Expected: FAIL (`Cannot find module './journal.ts'`).

- [ ] **Step 3: Implement `src/app/journal.ts`**

```ts
import type { JournalDay, JournalPatch } from "../types/model";

/** The fixed tag choices (spec 日報 §1.1). */
export const JOURNAL_TAGS = ["集中できた", "割り込みが多い", "疲れた", "体調が悪い", "外出・移動", "会議が多い"] as const;

export function emptyDay(date: string): JournalDay {
  return { date, rating: null, tags: [], notes: [], consult: [], concerns: [], learned: "", tomorrowNote: "" };
}

export function isWritten(d: JournalDay): boolean {
  return d.rating !== null || d.tags.length > 0 || d.notes.length > 0 || d.consult.length > 0 || d.concerns.length > 0 || d.learned !== "" || d.tomorrowNote !== "";
}

function addDays(ymd: string, n: number): string {
  const [y, m, d] = ymd.split("-").map(Number);
  const t = new Date(Date.UTC(y, m - 1, d + n));
  return t.toISOString().slice(0, 10);
}

/** The date `delta` days away, or null when it would be after `today`. */
export function stepDate(date: string, delta: number, today: string): string | null {
  const next = addDays(date, delta);
  return next > today ? null : next;
}

export function applyPatch(d: JournalDay, p: JournalPatch): JournalDay {
  return { ...d, ...p };
}

export function tidyList(items: string[]): string[] {
  return items.map((s) => s.trim()).filter((s) => s !== "");
}

export function moveItem(items: string[], index: number, delta: -1 | 1): string[] {
  const to = index + delta;
  if (to < 0 || to >= items.length) return items;
  const out = [...items];
  [out[index], out[to]] = [out[to], out[index]];
  return out;
}

export function firstLine(text: string): string {
  return text.split("\n").map((s) => s.trim()).find((s) => s !== "") ?? "";
}

const hasTag = (tag: string | null) => (d: JournalDay) => tag === null || d.tags.includes(tag);

export function writtenDays(days: JournalDay[], tag: string | null): JournalDay[] {
  return days.filter(isWritten).filter(hasTag(tag)).sort((a, b) => (a.date < b.date ? 1 : -1));
}

export function itemsAcross(days: JournalDay[], tag: string | null) {
  const ds = writtenDays(days, tag);
  return {
    consult: ds.flatMap((d) => d.consult.map((text) => ({ text, date: d.date }))),
    concerns: ds.flatMap((d) => d.concerns.map((text) => ({ text, date: d.date }))),
  };
}

export function ratings(days: JournalDay[]): Record<string, number> {
  const out: Record<string, number> = {};
  for (const d of days) if (d.rating !== null) out[d.date] = d.rating;
  return out;
}

/** Edits waiting for the 1 s autosave; later edits of a field replace earlier ones. */
export class PatchQueue {
  private pending: JournalPatch = {};
  add(p: JournalPatch): void {
    this.pending = { ...this.pending, ...p };
  }
  takePending(): JournalPatch | null {
    if (Object.keys(this.pending).length === 0) return null;
    const p = this.pending;
    this.pending = {};
    return p;
  }
}
```

- [ ] **Step 4: Run to see them pass**

Run: `node --test src/app/journal.test.ts`
Expected: 10 pass.

- [ ] **Step 5: Implement the hook `src/app/useJournal.ts`**

```ts
import { useCallback, useEffect, useRef, useState } from "react";
import { api } from "../api/client";
import { onActivityChanged, onJournalChanged, onMetricsChanged } from "../api/events";
import type { HealthDay, JournalAuto, JournalDay, JournalPatch } from "../types/model";
import { eventsOn } from "./calendarEvents";
import { applyPatch, emptyDay, PatchQueue } from "./journal";
import { useCalendarEventsBetween } from "./useCalendarEvents";

const SAVE_MS = 1000;

function nextDay(ymd: string): string {
  const [y, m, d] = ymd.split("-").map(Number);
  return new Date(Date.UTC(y, m - 1, d + 1)).toISOString().slice(0, 10);
}

/** The daily report's state: the open date, every written day, the automatic parts and the autosave. */
export function useJournal(today: string, onError: (e: unknown) => void) {
  const [date, setDateRaw] = useState(today);
  const [days, setDays] = useState<JournalDay[]>([]);
  const [day, setDay] = useState<JournalDay>(() => emptyDay(today));
  const [auto, setAuto] = useState<JournalAuto | null>(null);
  const [autoFailed, setAutoFailed] = useState(false);
  const [health, setHealth] = useState<HealthDay | null>(null);
  const queue = useRef(new PatchQueue());
  const timer = useRef<number | undefined>(undefined);
  const dateRef = useRef(date);
  dateRef.current = date;
  const cal = useCalendarEventsBetween(date, nextDay(date));

  const loadDays = useCallback(async () => {
    try {
      const all = await api.journalDays();
      setDays(all);
      setDay(all.find((d) => d.date === dateRef.current) ?? emptyDay(dateRef.current));
    } catch (e) {
      onError(e);
    }
  }, [onError]);

  const loadAuto = useCallback(async (d: string) => {
    try {
      setAuto(await api.journalAuto(d));
      setAutoFailed(false);
    } catch {
      setAutoFailed(true);
    }
    try {
      setHealth((await api.healthDays()).find((h) => h.date === d) ?? null);
    } catch {
      setHealth(null);
    }
  }, []);

  /** Saves the queued edits now (date change, leaving a field, closing). */
  const flush = useCallback(async () => {
    window.clearTimeout(timer.current);
    const p = queue.current.takePending();
    if (!p) return;
    const d = dateRef.current;
    try {
      const saved = await api.journalSave(d, p);
      setDays((all) => [...all.filter((x) => x.date !== d), saved]);
    } catch (e) {
      queue.current.add(p); // keep the edit; the next save tries again
      onError(e);
    }
  }, [onError]);

  const save = useCallback(
    (p: JournalPatch) => {
      setDay((d) => applyPatch(d, p));
      queue.current.add(p);
      window.clearTimeout(timer.current);
      timer.current = window.setTimeout(() => void flush(), SAVE_MS);
    },
    [flush],
  );

  const setDate = useCallback(
    (d: string) => {
      void flush().then(() => {
        setDateRaw(d);
      });
    },
    [flush],
  );

  useEffect(() => {
    setDay(days.find((d) => d.date === date) ?? emptyDay(date));
    void loadAuto(date);
    // days is read only to seed the page when the date changes
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [date, loadAuto]);
  useEffect(() => void loadDays(), [loadDays]);
  useEffect(() => onJournalChanged(() => void loadDays()), [loadDays]);
  useEffect(() => onActivityChanged(() => void loadAuto(dateRef.current)), [loadAuto]);
  useEffect(() => onMetricsChanged(() => void loadAuto(dateRef.current)), [loadAuto]);
  useEffect(() => () => void flush(), [flush]); // closing the page saves what is waiting

  return {
    date,
    setDate,
    day,
    days,
    auto,
    autoFailed,
    health,
    events: eventsOn(cal.events, date),
    tomorrowEvents: eventsOn(cal.events, nextDay(date)),
    save,
    flush,
  };
}
```

`onActivityChanged` is in `src/api/events.ts`; `HealthDay` (a `type` in `src/types/model.ts`) has `date: string`.

- [ ] **Step 6: Run the web tests and the type check**

Run: `npm run test:web && npx tsc --noEmit`
Expected: all pass; no type errors.

- [ ] **Step 7: Commit**

```bash
git add src/app/journal.ts src/app/journal.test.ts src/app/useJournal.ts
git commit -m "feat: daily report helpers and autosave hook"
```

---

### Task 6: Shared fields and the desktop page (D-21, D-21b, D-21c)

**Files:**
- Create: `src/views/journal/JournalFields.tsx` (shared parts)
- Create: `src/views/DailyReport.tsx`, `src/views/DailyReport.stories.tsx`
- Create: `src/mock/journal.ts` (invented days and automatic parts for stories)
- Modify: `src/views/Sidebar.tsx` (`active.kind` adds `"journal"`; `onJournal` prop; item 「日報」 with `NotebookPen` icon after 「生産性」)
- Modify: `src/app/Main.tsx` (nav kind `"journal"` renders `DailyReport` with `useJournal`)
- Modify: `src/app/useCrossViews.ts` and any `Nav` switch the compiler reports (the new kind shows no task list)

**Interfaces:**
- Consumes: Task 5 (`useJournal`, helpers), Task 4 types, `ShownEvent`, `eventTimeLabel` (existing).
- Produces:
  - `JournalFields.tsx` exports `RatingPicker({ value, onChange })`, `TagPicker({ value, onChange })`, `ListField({ label, items, addLabel, onChange })`, `NoteField({ label, value, placeholder, onChange, onBlur })`, `AutoLabel({ children })`, `DoneList({ items })`, `EventList({ events })`, `HealthBlock({ health, points })`, `RatingCalendar({ month, date, today, ratings, onPick })`
  - `DailyReport(props: DailyReportProps)` with `DailyReportProps = { today: string; date: string; day: JournalDay; days: JournalDay[]; auto: JournalAuto | null; autoFailed: boolean; health: HealthDay | null; events: ShownEvent[]; tomorrowEvents: ShownEvent[]; onDate: (d: string) => void; onSave: (p: JournalPatch) => void; onBlur: () => void; initialMode?: "day" | "byDate" | "byItem" }`

- [ ] **Step 1: Shared fields**

Build `src/views/journal/JournalFields.tsx` to match `design/opendesign/screens/D-21.html` and `M-25.html` (open them in a browser while building). Rules:
- `RatingPicker`: five round buttons 1 to 5 (`aria-label="評価 N"`, `aria-pressed`); pressing the selected one calls `onChange(null)`.
- `TagPicker`: one chip per `JOURNAL_TAGS`, then any tag in `value` that is not in the list (shown selected); pressing toggles; `onChange` gets the new array in the order of the list, unknown tags last.
- `ListField`: rows of text inputs (one per item, `aria-label` = label). Enter on a row adds an empty row after it and focuses it. Blur calls `onChange(tidyList(next))`. Each row has a 「…」 button opening a small menu 上へ / 下へ / 削除 (`moveItem`, removal). The last row is 「＋ <addLabel>」 that adds an empty row.
- `NoteField`: a textarea that grows with content, 16 px on iPhone (no zoom); `onChange` on every input, `onBlur` on leaving.
- `AutoLabel`: the small 「自動」 mark next to a section label (design `.lbl .auto`).
- `DoneList`: filled check, title (`title ?? "(名前なし)"`), project on the right.
- `EventList`: time (`eventTimeLabel`) and title with the calendar color bar; nothing rendered when empty.
- `HealthBlock`: rows カルマの点 (`+N`, hidden when `points === null`), 睡眠 (`formatItem("sleep", v)` and the window from `formatWindow` when the day has both), 歩数, アクティブエネルギー (use `dayValue` and `formatItem` from `src/app/analysis.ts`); rows without a value are left out; nothing when all are missing.
- `RatingCalendar`: month grid (week starts Sunday as in the design), dot under each date with a rating, darker for higher ratings, future dates grey and disabled, ‹ › to change month (› disabled for the current month).

- [ ] **Step 2: The desktop page `src/views/DailyReport.tsx`**

Modes: `"day"` (D-21), `"byDate"` (D-21b), `"byItem"` (D-21c), kept in component state (initial from `initialMode`).
- Header in day mode: ‹ (`aria-label="前の日"`), the date `M月D日 (曜)`, › (`aria-label="次の日"`, disabled when `stepDate(date, 1, today) === null`), and on the right the calendar toggle and the list button (`aria-label="一覧"`).
- Two columns as in D-21: left 評価, やったこと (AutoLabel; `DoneList`, plus 「読めませんでした」 when `autoFailed`), 今日の予定 (hidden when no events), わかったこと; right タグ, 作業メモ, 相談したいこと, 懸念点, 明日 (tomorrow tasks with an open circle, `tomorrowEvents`, then 明日へのメモ). Far right: `RatingCalendar` and `HealthBlock` cards.
- Every edit calls `onSave({ field: value })`; text fields call `onSave` on each input and `onBlur` on leaving.
- List mode: header ‹ back to day mode and 「日報の一覧」; a segmented control 日付ごと / 項目ごと; tag filter (a menu with すべてのタグ and the tags present in `days`). 日付ごと rows from `writtenDays(days, tag)`: date and weekday, the rating circle (lighter for 1-3), tags as small chips, `firstLine(learned)` or 「わかったことは無し」 in grey, and on the right counts 「作業メモ N・相談 N・懸念 N」 (only non-zero parts). 項目ごと from `itemsAcross(days, tag)` under 相談したいこと and 懸念点 headings. Pressing a row calls `onDate(row.date)` and returns to day mode.

- [ ] **Step 3: Stories**

`src/mock/journal.ts`: invented days (the six in `D-21b.html`), an `auto` with three done items and one tomorrow task, two events, a health day. `src/views/DailyReport.stories.tsx` with `title: "Views/DailyReport"` and stories named exactly:
- `D-21 日報` (`initialMode` day, date 2026-12-21, today 2026-12-21)
- `D-21b 日報の一覧 (日付ごと)` (`initialMode: "byDate"`)
- `D-21c 日報の一覧 (項目ごと)` (`initialMode: "byItem"`)
- `D-21 日報 (書いていない日)` (empty day, no events, no health)

- [ ] **Step 4: Sidebar and Main**

- `Sidebar.tsx`: extend `active.kind` with `"journal"`; add prop `onJournal?: () => void`; render `{onJournal && <SidebarItem icon={NotebookPen} label="日報" active={isActive("journal")} onClick={onJournal} />}` right after the 生産性 item (import `NotebookPen` from `lucide-react`). Add a Sidebar story variant only if `Sidebar.stories.tsx` lists every item explicitly.
- `Main.tsx`: pass `onJournal={() => navigate({ kind: "journal" })}`; in the body chain add `else if (nav.kind === "journal") { body = <JournalScreen today={today} onError={showError} /> }` where `JournalScreen` is a small component in `Main.tsx` (or `src/app/JournalScreen.tsx`) that calls `useJournal(today, onError)` and renders `DailyReport` with its values (`onDate={j.setDate}`, `onSave={j.save}`, `onBlur={() => void j.flush()}`). Use the same error function the other screens use for failed saves (`showErrorRef.current` or `showError`).
- Fix every `switch`/comparison on `nav.kind` the compiler or tests flag (keyboard shortcuts, `useCrossViews`, header titles): the journal screen has no task rows, no quick-add section and no view menu.

- [ ] **Step 5: Check**

Run: `npx tsc --noEmit && npm run test:web && npm run build-storybook && npm run check:stories`
Expected: no type errors; tests pass; Storybook builds; `missing: none`.
Open the three stories in Storybook and compare with `D-21.html`, `D-21b.html`, `D-21c.html`.

- [ ] **Step 6: Commit**

```bash
git add src/views/journal src/views/DailyReport.tsx src/views/DailyReport.stories.tsx src/mock/journal.ts src/views/Sidebar.tsx src/app/Main.tsx src/app/useCrossViews.ts
git commit -m "feat(desktop): daily report page and list"
```

(Add any other file the compiler made you touch.)

---

### Task 7: The iPhone page (M-25, M-25b, M-25c) and the 閲覧 row

**Files:**
- Create: `src/views/mobile/MobileDailyReport.tsx`, `src/views/mobile/MobileDailyReport.stories.tsx`
- Modify: `src/app/mobileNav.ts` (+ `mobileNav.test.ts`): `BrowseScreen` adds `{ kind: "journal" }`
- Modify: `src/views/mobile/MobileBrowse.tsx`: `onOpenJournal` prop and row 「日報」 (icon `NotebookPen`) after 「分析」
- Modify: `src/app/MobileMain.tsx`: push `{ kind: "journal" }` from the row; render the page for that screen

**Interfaces:**
- Consumes: Task 5 hook, Task 6 `JournalFields` parts.
- Produces: `MobileDailyReport(props)` with the same data props as `DailyReportProps` plus `onBack: () => void`, `banner?: React.ReactNode`, `onTabChange` (as `MobileDocsList` takes them).

- [ ] **Step 1: Write the failing nav test** (`src/app/mobileNav.test.ts`)

```ts
test("the journal screen is pushed on the browse stack and popped by back", () => {
  let s = reduceNav(INITIAL_NAV, { type: "open", screen: { kind: "journal" } });
  assert.deepEqual(screenOf(s), { kind: "journal" });
  s = reduceNav(s, { type: "back" });
  assert.deepEqual(screenOf(s), { kind: "browse" });
});
```

- [ ] **Step 2: Run to see it fail**

Run: `node --test src/app/mobileNav.test.ts`
Expected: FAIL (type error or assertion: `journal` is not a `BrowseScreen`). If node strips types and the test passes at runtime, run `npx tsc --noEmit` and expect the type error instead.

- [ ] **Step 3: Implement**

- `mobileNav.ts`: add `| { kind: "journal" }` to `BrowseScreen` (with a doc comment `/** The daily report (spec 日報). */`). Check `crossNavOf` and `projectOf` still compile (journal is not a project screen).
- `MobileDailyReport.tsx`: full-screen page as in `M-25.html`: top bar with ‹ (`onBack`), title 日報, and two round buttons (calendar: opens a bottom sheet with `RatingCalendar`; list: switches to list mode). Under it the date row ‹ date ›. Then one column in this order: 今日の評価, タグ, やったこと, 作業メモ, 今日の予定, 相談したいこと, 懸念点, わかったこと, 明日 (tomorrow tasks, events, 明日へのメモ), ヘルスケアと点数. List mode as in `M-25b.html` / `M-25c.html`: ‹ back to the day, title 日報の一覧, segmented 日付ごと / 項目ごと, tag filter, rows. Inputs use 16 px text.
- `MobileBrowse.tsx`: `onOpenJournal?: () => void;` and `<SidebarItem mobile icon={NotebookPen} label="日報" onClick={p.onOpenJournal} />` after 分析.
- `MobileMain.tsx`: pass `onOpenJournal={() => push({ kind: "journal" })}` (use the same push helper the 閲覧 rows use, e.g. for docs); add a branch before `if (screen.kind === "docs")`:

  ```tsx
  if (screen.kind === "journal") {
    return <MobileJournalScreen today={today} banner={banner} onBack={back} onTabChange={goTab} onError={(e) => setFlash({ text: errorMessage(e), tone: "error" })} />;
  }
  ```

  where `MobileJournalScreen` calls `useJournal` and renders `MobileDailyReport`. Use the flash/error helper `MobileMain` already uses for failed saves.

- [ ] **Step 4: Stories**

`src/views/mobile/MobileDailyReport.stories.tsx`, `title: "Views/Mobile/DailyReport"`, stories named exactly `M-25 日報`, `M-25b 日報の一覧 (日付ごと)`, `M-25c 日報の一覧 (項目ごと)`, using `src/mock/journal.ts`. Update the M-06 browse story only if it lists rows explicitly (it renders `MobileBrowse`; pass `onOpenJournal={() => {}}` so the row shows).

- [ ] **Step 5: Check**

Run: `npx tsc --noEmit && npm run test:web && npm run build-storybook && npm run check:stories`
Expected: no type errors; all pass; `missing: none`.
Compare the stories with `M-25.html`, `M-25b.html`, `M-25c.html`, `M-06.html` at 390 x 844.

- [ ] **Step 6: Build for the iPhone**

Run: `scripts/ios-build.sh device > /tmp/ios-journal.log 2>&1; echo exit=$?`
Expected: `exit=0`.

- [ ] **Step 7: Commit**

```bash
git add src/app/mobileNav.ts src/app/mobileNav.test.ts src/views/mobile/MobileDailyReport.tsx src/views/mobile/MobileDailyReport.stories.tsx src/views/mobile/MobileBrowse.tsx src/app/MobileMain.tsx
git commit -m "feat(ios): daily report page and the 日報 row"
```

---

### Task 8: Docs, screenshots and hand checks

**Files:**
- Modify: `scripts/capture-docs-screens.mjs` (new shots)
- Create: `docs/images/screen-daily-report.png`, `docs/images/screen-mobile-daily-report.png`
- Re-take: `docs/images/screen-mobile-browse.png`
- Modify: `docs/03-desktop.md`, `docs/04-iphone.md`, `docs/internal/hand-checks.md`, `design/storyboard.md` (only if a story name changed)

- [ ] **Step 1: Screenshot entries**

In `scripts/capture-docs-screens.mjs`, next to the analysis entries, add:

```js
  ["views-dailyreport--day", "screen-daily-report", 1440, 900],
  ["views-mobile-dailyreport--day", "screen-mobile-daily-report", 390, 844],
```

The story ids come from the export names of the stories (e.g. `export const Day`); use the ids Storybook prints in `storybook-static/index.json`.

- [ ] **Step 2: Take them**

Run: `npm run build-storybook && npm run capture:docs`
Keep only `screen-daily-report.png`, `screen-mobile-daily-report.png` and `screen-mobile-browse.png`; revert any other image the run changed (`git checkout -- docs/images/<name>`). View the three images and compare with the designs.

- [ ] **Step 3: User docs**

- `docs/03-desktop.md`: add a `## 日報` section after 生産性, with the image, and short lines: where it opens (左の一覧の「日報」), the fields (評価、タグ、作業メモ、相談したいこと、懸念点、わかったこと、明日へのメモ), what is automatic (やったこと、今日と明日の予定、明日が期限のタスク、ヘルスケアと点数), autosave (保存のボタンは無い), ‹ › and the calendar (先の日は開けない), the list (日付ごと / 項目ごと, タグで絞る), and that Mac and iPhone merge field by field (同じ日を両方で書いても、欄ごとに新しい方が残る).
- `docs/04-iphone.md`: the same as a `## 日報` section with the iPhone image, opened from 閲覧 › 日報.

- [ ] **Step 4: Hand checks**

Append to `docs/internal/hand-checks.md` (continue its numbering after the last P.* item; the analysis checks end at P.17):

```markdown
### 日報 (計画 1、2026-12-21)

- P.18 Mac: 左の一覧の「日報」で今日のページが開く。評価、タグ、作業メモ (Enter で次の行、「…」で上へ / 下へ / 削除)、相談したいこと、懸念点、わかったこと、明日へのメモを書き、1 秒待ってから別の日へ移り、戻ると残っている。
- P.19 Mac: 「›」は今日で止まる。カレンダーで書いた日に色の点が出て、先の日は選べない。
- P.20 iPhone: 閲覧の「日報」で同じ日を開くと、Mac で書いた内容が同期のあとに出る。
- P.21 Mac と iPhone で同じ日の別の欄 (Mac はわかったこと、iPhone は評価) を書き、両方で同期すると、両方の欄が残る。
- P.22 一覧: 日付ごとに書いた日が新しい順に並び、タグで絞れる。項目ごとに相談したいこと と 懸念点 が日付つきで並び、押すとその日が開く。
- P.23 やったこと: その日に完了したタスクが出る。完了を戻したタスクは消える。
```

- [ ] **Step 5: Check and commit**

Run: `npm run test:docs && npm run test:web && npx tsc --noEmit`
Expected: `fail 0` for docs; all web tests pass; no type errors.

```bash
git add scripts/capture-docs-screens.mjs docs/images/screen-daily-report.png docs/images/screen-mobile-daily-report.png docs/images/screen-mobile-browse.png docs/03-desktop.md docs/04-iphone.md docs/internal/hand-checks.md
git commit -m "docs: daily report on Mac and iPhone"
```

- [ ] **Step 6: Full suite**

Run: `cd src-tauri && cargo test --workspace > /tmp/journal-ws.log 2>&1; grep -E "FAILED|panicked" /tmp/journal-ws.log; grep -c "test result: ok" /tmp/journal-ws.log`
Expected: no `FAILED`; every crate `ok`.

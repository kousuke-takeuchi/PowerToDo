# Health Import (plan 2a) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The iPhone reads every readable HealthKit type into one summary line per day in `_metrics/health.<device>.jsonl`, the file syncs like the completion log, and the iPhone gets the 「分析」 row with the permission screen (M-23) and the per-item charts (M-22 header plus M-22b).

**Architecture:** Swift (`plugins/ios`) asks HealthKit and returns plain daily summaries; Rust (`core::store::metrics`) owns the file (one line per day, newest reading wins, unchanged days are not rewritten); the sync engine's completion-log pass is generalised to a second folder `_metrics`. The web side reads the days through one command and draws them with pure helpers in `src/app/analysis.ts`.

**Tech Stack:** Rust 2024 (tauri 2, serde, chrono), Swift 5.7 package (HealthKit), React 19 + TypeScript, node --test, Storybook.

**Spec:** `docs/superpowers/specs/2026-12-14-productivity-health-design.md` (§1.2, §3.2, §4, §5). Spike findings: `docs/internal/research/2026-12-16-health-screentime-spike.md` (branch `docs/health-screentime-spike`). Designs (approved 2026-12-16): `design/opendesign/screens/M-06.html`, `M-22.html`, `M-22b.html`, `M-23.html` on branch `design/analysis` (950ece4).

## Global Constraints

- Location: `_metrics/health.<端末ID>.jsonl`, one line per day; a later line for the same day wins (spec §1.2).
- Read "読める項目はすべて": every quantity and category type, workouts, State of Mind; only what the owner allowed. Never write to HealthKit.
- Quantity aggregation: cumulative types are summed; discrete types keep average, minimum, maximum (decided at run time from `HKQuantityType.aggregationStyle`, unit from `preferredUnits(for:)`).
- Sleep: minutes per stage (in bed, core, deep, REM, awake, unspecified asleep) plus bedtime and wake time; the day is the day the person woke.
- Re-read the last 14 days on open, on return to the front, and on HealthKit background delivery.
- Only daily summaries go into the data folder, never raw samples (§4).
- The data folder is shared with older app versions: they must ignore `_metrics/` and keep working.
- Text shown to the user is Japanese; identifiers, comments and commit messages are English. No `Co-Authored-By` or any AI attribution trailer in commits.
- Team ID only in `Signing.xcconfig`; never in `project.yml` / `project.pbxproj`.
- Health values in tests, docs and stories are invented.
- Docs are updated in the same commit as behaviour changes (`docs/04-iphone.md`, `docs/internal/hand-checks.md`).

## Scope decisions (2a vs 2b)

- 2a ships: the reader, the file, sync of `_metrics`, the 「分析」 row on M-06, M-23, and the M-22 sheet with the period switch and the 項目ごと charts for the health items 睡眠, 規則正しさ, 歩数, 心拍数, アクティブエネルギー.
- 2b ships: 推移 (overlay), 影響, 1 日の詳細 (M-22c), the item picker (M-24, D-20c), the productivity charts in 項目ごと (点, 完了数, 見積もり), and the desktop screens (D-20, D-20b). Until then the 「項目」 button is not shown.
- The in-app permission sheet did not appear in the spike. M-23 therefore always shows the Settings path; after the request returns, and on every return to the front, the status is checked again.

## Review Focus

1. A day with no data for a type (no Watch: no heart rate) must not show as 0: the chart leaves the bar out and the average counts only days with data. Test: `average ignores missing days` (Task 5).
2. Re-reading 14 days must not rewrite unchanged days, or every return to the front uploads the file. Test: `an unchanged day keeps its line and the file is not written` (Task 1).
3. Two copies of one device's file meeting in a sync conflict must keep the newest reading per day. Test: `the newest reading of a day wins across lines` (Task 1).
4. Older app versions sync the data folder: `_metrics/` must not be listed as a workbook or archived. Test: `a metrics file is synced like the log and never archived` (Task 2).
5. A sleep that crosses midnight belongs to the wake day only, with the bedtime on the evening before. Test (Swift has no unit tests here, so the rule lives in Rust): `sleep is filed under the wake day` (Task 1, `assign_sleep`).

---

### Task 1: The health file (`core::store::metrics`)

**Files:**
- Create: `src-tauri/core/src/store/metrics.rs`
- Modify: `src-tauri/core/src/store/mod.rs` (add `pub mod metrics;`)
- Modify: `src-tauri/core/src/store/paths.rs` (add `metrics_dir`)

**Interfaces:**
- Produces:
  - `pub const METRICS_DIR: &str = "_metrics";`
  - `pub struct HealthDay { date: NaiveDate, read_at: NaiveDateTime, device: String, q: BTreeMap<String, Quantity>, c: BTreeMap<String, Category>, sleep: Option<Sleep>, workouts: BTreeMap<String, Workout>, mind: Option<Mind> }` (serde camelCase; `id` written as `"<date>@<readAt>"`).
  - `pub struct Quantity { unit: String, sum: Option<f64>, avg: Option<f64>, min: Option<f64>, max: Option<f64> }`
  - `pub struct Category { count: u32, minutes: Option<f64> }`
  - `pub struct Sleep { in_bed: f64, asleep: f64, core: f64, deep: f64, rem: f64, awake: f64, start: Option<NaiveDateTime>, end: Option<NaiveDateTime> }` (minutes)
  - `pub struct Workout { count: u32, minutes: f64 }`, `pub struct Mind { count: u32, valence: f64 }`
  - `pub fn write_health(paths: &Paths, device: &str, days: &[HealthDay]) -> AppResult<bool>` (true when the file changed)
  - `pub fn read_health(paths: &Paths) -> AppResult<Vec<HealthDay>>` (one per date, newest `read_at`, sorted by date)
  - `pub fn assign_sleep(samples: &[SleepSample]) -> BTreeMap<NaiveDate, Sleep>` with `pub struct SleepSample { stage: SleepStage, start: NaiveDateTime, end: NaiveDateTime }`, `pub enum SleepStage { InBed, Asleep, Core, Deep, Rem, Awake }` (serde lowercase: `inBed`, `asleep`, `core`, `deep`, `rem`, `awake`)
  - `Paths::metrics_dir(&self) -> PathBuf`

Sleep is assigned in Rust (testable) from raw stage intervals the Swift side sends; the raw intervals never reach the file.

- [ ] **Step 1: Write the failing tests** (bottom of `metrics.rs`)

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    fn d(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }
    fn t(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S").unwrap()
    }
    fn day(date: &str, read_at: &str, steps: f64) -> HealthDay {
        let mut q = BTreeMap::new();
        q.insert(
            "HKQuantityTypeIdentifierStepCount".to_string(),
            Quantity { unit: "count".into(), sum: Some(steps), avg: None, min: None, max: None },
        );
        HealthDay {
            date: d(date),
            read_at: t(read_at),
            device: "dev-a".into(),
            q,
            c: BTreeMap::new(),
            sleep: None,
            workouts: BTreeMap::new(),
            mind: None,
        }
    }
    fn paths() -> (tempfile::TempDir, Paths) {
        let dir = tempfile::tempdir().unwrap();
        let p = Paths { data_dir: dir.path().to_path_buf() };
        (dir, p)
    }
    fn file(p: &Paths) -> std::path::PathBuf {
        p.metrics_dir().join("health.dev-a.jsonl")
    }

    #[test]
    fn days_are_written_one_line_each_and_read_back() {
        let (_g, p) = paths();
        let days = [day("2026-12-14", "2026-12-16T08:00:00", 5000.0), day("2026-12-15", "2026-12-16T08:00:00", 7000.0)];
        assert!(write_health(&p, "dev-a", &days).unwrap());
        let text = std::fs::read_to_string(file(&p)).unwrap();
        assert_eq!(text.lines().count(), 2);
        assert!(text.lines().next().unwrap().starts_with(r#"{"id":"2026-12-14@2026-12-16T08:00:00","#));
        assert_eq!(read_health(&p).unwrap(), days.to_vec());
    }

    #[test]
    fn an_unchanged_day_keeps_its_line_and_the_file_is_not_written() {
        let (_g, p) = paths();
        write_health(&p, "dev-a", &[day("2026-12-15", "2026-12-16T08:00:00", 7000.0)]).unwrap();
        let before = std::fs::read_to_string(file(&p)).unwrap();
        // Same values read again later: nothing changes on disk.
        assert!(!write_health(&p, "dev-a", &[day("2026-12-15", "2026-12-16T09:00:00", 7000.0)]).unwrap());
        assert_eq!(std::fs::read_to_string(file(&p)).unwrap(), before);
        // A new value replaces the day's line.
        assert!(write_health(&p, "dev-a", &[day("2026-12-15", "2026-12-16T10:00:00", 7500.0)]).unwrap());
        let got = read_health(&p).unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].q["HKQuantityTypeIdentifierStepCount"].sum, Some(7500.0));
        assert_eq!(std::fs::read_to_string(file(&p)).unwrap().lines().count(), 1);
    }

    #[test]
    fn days_outside_the_reading_are_kept() {
        let (_g, p) = paths();
        write_health(&p, "dev-a", &[day("2026-11-01", "2026-11-02T08:00:00", 3000.0)]).unwrap();
        write_health(&p, "dev-a", &[day("2026-12-15", "2026-12-16T08:00:00", 7000.0)]).unwrap();
        let dates: Vec<_> = read_health(&p).unwrap().iter().map(|h| h.date).collect();
        assert_eq!(dates, [d("2026-11-01"), d("2026-12-15")]);
    }

    #[test]
    fn the_newest_reading_of_a_day_wins_across_lines() {
        // A sync conflict merges two copies by id: both lines of one day can be present.
        let (_g, p) = paths();
        std::fs::create_dir_all(p.metrics_dir()).unwrap();
        let old = to_line(&day("2026-12-15", "2026-12-16T08:00:00", 1.0));
        let new = to_line(&day("2026-12-15", "2026-12-16T09:00:00", 2.0));
        std::fs::write(file(&p), format!("{new}{old}")).unwrap();
        let got = read_health(&p).unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].q["HKQuantityTypeIdentifierStepCount"].sum, Some(2.0));
        // Writing compacts the file to one line per day.
        write_health(&p, "dev-a", &[day("2026-12-14", "2026-12-16T09:00:00", 3.0)]).unwrap();
        assert_eq!(std::fs::read_to_string(file(&p)).unwrap().lines().count(), 2);
    }

    #[test]
    fn unreadable_lines_and_other_files_are_skipped() {
        let (_g, p) = paths();
        std::fs::create_dir_all(p.metrics_dir()).unwrap();
        let good = to_line(&day("2026-12-15", "2026-12-16T08:00:00", 7.0));
        std::fs::write(file(&p), format!("not json\n{good}{{\"id\":\"x\"}}\n")).unwrap();
        std::fs::write(p.metrics_dir().join("screentime.dev-a.jsonl"), good.clone()).unwrap();
        assert_eq!(read_health(&p).unwrap().len(), 1);
    }

    #[test]
    fn sleep_is_filed_under_the_wake_day() {
        let s = |stage, a: &str, b: &str| SleepSample { stage, start: t(a), end: t(b) };
        let nights = assign_sleep(&[
            s(SleepStage::InBed, "2026-12-14T23:30:00", "2026-12-15T07:10:00"),
            s(SleepStage::Core, "2026-12-14T23:50:00", "2026-12-15T02:00:00"),
            s(SleepStage::Deep, "2026-12-15T02:00:00", "2026-12-15T03:00:00"),
            s(SleepStage::Awake, "2026-12-15T03:00:00", "2026-12-15T03:10:00"),
            s(SleepStage::Rem, "2026-12-15T03:10:00", "2026-12-15T07:00:00"),
            // An afternoon nap: counted on its day, but not as bedtime or wake time.
            s(SleepStage::Asleep, "2026-12-15T14:00:00", "2026-12-15T14:30:00"),
        ]);
        assert_eq!(nights.len(), 1);
        let n = &nights[&d("2026-12-15")];
        assert_eq!(n.in_bed, 460.0);
        assert_eq!(n.core, 130.0);
        assert_eq!(n.deep, 60.0);
        assert_eq!(n.rem, 230.0);
        assert_eq!(n.awake, 10.0);
        assert_eq!(n.asleep, 130.0 + 60.0 + 230.0 + 30.0);
        assert_eq!(n.start, Some(t("2026-12-14T23:50:00")));
        assert_eq!(n.end, Some(t("2026-12-15T07:00:00")));
    }
}
```

Add `tempfile` to `[dev-dependencies]` of `src-tauri/core/Cargo.toml` only if it is not there yet (check first: `grep -n tempfile src-tauri/core/Cargo.toml`).

- [ ] **Step 2: Run the tests to see them fail**

Run: `cd src-tauri && cargo test -p powertodo-core store::metrics`
Expected: FAIL to compile (`metrics` module missing).

- [ ] **Step 3: Implement**

`src-tauri/core/src/store/paths.rs`, next to `activity_dir`:

```rust
    pub fn metrics_dir(&self) -> PathBuf {
        self.data_dir.join(crate::store::metrics::METRICS_DIR)
    }
```

`src-tauri/core/src/store/mod.rs`: add `pub mod metrics;` in alphabetical place.

`src-tauri/core/src/store/metrics.rs`:

```rust
//! Daily health summaries (spec 生産性 §1.2): `_metrics/health.<device>.jsonl`, one JSON object per
//! line and per day. Only the device itself writes its file; a sync conflict merges two copies by
//! `id` (`<date>@<readAt>`), so a day can appear twice and the newest `readAt` wins on reading.
//! Writing compacts the file to one line per day and leaves it untouched when no day changed, so
//! re-reading 14 days on every return to the front does not upload anything.

use std::collections::BTreeMap;

use chrono::{NaiveDate, NaiveDateTime, NaiveTime};
use serde::{Deserialize, Serialize};

use crate::error::{AppError, AppResult};
use crate::store::paths::Paths;

pub const METRICS_DIR: &str = "_metrics";
const HEALTH_PREFIX: &str = "health.";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Quantity {
    pub unit: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sum: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avg: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Category {
    pub count: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minutes: Option<f64>,
}

/// Minutes per stage; `start` / `end` are the bedtime and wake time of the night (naps left out).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Sleep {
    pub in_bed: f64,
    pub asleep: f64,
    pub core: f64,
    pub deep: f64,
    pub rem: f64,
    pub awake: f64,
    #[serde(default, skip_serializing_if = "Option::is_none", with = "opt_at")]
    pub start: Option<NaiveDateTime>,
    #[serde(default, skip_serializing_if = "Option::is_none", with = "opt_at")]
    pub end: Option<NaiveDateTime>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Workout {
    pub count: u32,
    pub minutes: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Mind {
    pub count: u32,
    pub valence: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HealthDay {
    pub date: NaiveDate,
    #[serde(with = "at")]
    pub read_at: NaiveDateTime,
    pub device: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub q: BTreeMap<String, Quantity>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub c: BTreeMap<String, Category>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sleep: Option<Sleep>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub workouts: BTreeMap<String, Workout>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mind: Option<Mind>,
}

impl HealthDay {
    /// The same values, whenever they were read.
    fn same_values(&self, other: &HealthDay) -> bool {
        self.q == other.q
            && self.c == other.c
            && self.sleep == other.sleep
            && self.workouts == other.workouts
            && self.mind == other.mind
    }
}

mod at {
    use chrono::NaiveDateTime;
    use serde::{Deserialize, Deserializer, Serializer};
    pub const F: &str = "%Y-%m-%dT%H:%M:%S";
    pub fn serialize<S: Serializer>(v: &NaiveDateTime, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&v.format(F).to_string())
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<NaiveDateTime, D::Error> {
        let s = String::deserialize(d)?;
        NaiveDateTime::parse_from_str(&s, F).map_err(serde::de::Error::custom)
    }
}

mod opt_at {
    use chrono::NaiveDateTime;
    use serde::{Deserialize, Deserializer, Serializer};
    pub fn serialize<S: Serializer>(v: &Option<NaiveDateTime>, s: S) -> Result<S::Ok, S::Error> {
        match v {
            Some(v) => s.serialize_str(&v.format(super::at::F).to_string()),
            None => s.serialize_none(),
        }
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<NaiveDateTime>, D::Error> {
        let s = Option::<String>::deserialize(d)?;
        s.map(|s| NaiveDateTime::parse_from_str(&s, super::at::F).map_err(serde::de::Error::custom))
            .transpose()
    }
}

/// The line as written: `id` first, then the day.
#[derive(Serialize)]
struct Line<'a> {
    id: String,
    #[serde(flatten)]
    day: &'a HealthDay,
}

fn to_line(day: &HealthDay) -> String {
    let id = format!("{}@{}", day.date, day.read_at.format(at::F));
    serde_json::to_string(&Line { id, day }).expect("a HealthDay always serializes") + "\n"
}

fn file_of(paths: &Paths, device: &str) -> std::path::PathBuf {
    paths.metrics_dir().join(format!("{HEALTH_PREFIX}{device}.jsonl"))
}

/// The newest reading per date of one file's bytes.
fn newest_by_date(bytes: &[u8], into: &mut BTreeMap<NaiveDate, HealthDay>) {
    for line in bytes.split(|b| *b == b'\n') {
        let Ok(day) = serde_json::from_slice::<HealthDay>(line) else {
            continue;
        };
        match into.get(&day.date) {
            Some(cur) if cur.read_at >= day.read_at => {}
            _ => {
                into.insert(day.date, day);
            }
        }
    }
}

/// Merges `days` into this device's file. Returns whether the file changed.
pub fn write_health(paths: &Paths, device: &str, days: &[HealthDay]) -> AppResult<bool> {
    let path = file_of(paths, device);
    let old_bytes = std::fs::read(&path).unwrap_or_default();
    let mut by_date = BTreeMap::new();
    newest_by_date(&old_bytes, &mut by_date);
    for day in days {
        let keep_old = by_date.get(&day.date).is_some_and(|old| old.same_values(day));
        if !keep_old {
            by_date.insert(day.date, day.clone());
        }
    }
    let text: String = by_date.values().map(to_line).collect();
    if text.as_bytes() == old_bytes.as_slice() {
        return Ok(false);
    }
    std::fs::create_dir_all(paths.metrics_dir())?;
    let tmp = path.with_extension("jsonl.tmp");
    std::fs::write(&tmp, text.as_bytes())?;
    std::fs::rename(&tmp, &path).map_err(|e| AppError::Io { message: e.to_string() })?;
    Ok(true)
}

/// Every device's health days, one per date (the newest reading), sorted by date.
pub fn read_health(paths: &Paths) -> AppResult<Vec<HealthDay>> {
    let dir = paths.metrics_dir();
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut by_date = BTreeMap::new();
    for item in std::fs::read_dir(&dir)? {
        let path = item?.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !(name.starts_with(HEALTH_PREFIX) && name.ends_with(".jsonl")) {
            continue;
        }
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        newest_by_date(&bytes, &mut by_date);
    }
    Ok(by_date.into_values().collect())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SleepStage {
    InBed,
    Asleep,
    Core,
    Deep,
    Rem,
    Awake,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SleepSample {
    pub stage: SleepStage,
    #[serde(with = "at")]
    pub start: NaiveDateTime,
    #[serde(with = "at")]
    pub end: NaiveDateTime,
}

/// Sleep that ends before noon is the night's sleep (bedtime and wake time); later ones are naps.
const NIGHT_ENDS_BEFORE: u32 = 12;

/// Files every interval under the day it ends on (the wake day) and adds up the minutes per stage.
/// `asleep` is every asleep stage together (unspecified, core, deep, REM).
pub fn assign_sleep(samples: &[SleepSample]) -> BTreeMap<NaiveDate, Sleep> {
    let mut out: BTreeMap<NaiveDate, Sleep> = BTreeMap::new();
    for s in samples {
        let minutes = (s.end - s.start).num_seconds() as f64 / 60.0;
        if minutes <= 0.0 {
            continue;
        }
        let n = out.entry(s.end.date()).or_default();
        match s.stage {
            SleepStage::InBed => n.in_bed += minutes,
            SleepStage::Awake => n.awake += minutes,
            stage => {
                n.asleep += minutes;
                match stage {
                    SleepStage::Core => n.core += minutes,
                    SleepStage::Deep => n.deep += minutes,
                    SleepStage::Rem => n.rem += minutes,
                    _ => {}
                }
                if s.end.time() < NaiveTime::from_hms_opt(NIGHT_ENDS_BEFORE, 0, 0).unwrap() {
                    n.start = Some(n.start.map_or(s.start, |v| v.min(s.start)));
                    n.end = Some(n.end.map_or(s.end, |v| v.max(s.end)));
                }
            }
        }
    }
    out
}
```

Check the actual `AppError` variant for io errors (`grep -n "enum AppError" -A15 src-tauri/core/src/error.rs`) and whether `?` already converts `std::io::Error` (it does for `create_dir_all` in `activity::append`); use `?` for `rename` too if so.

- [ ] **Step 4: Run the tests**

Run: `cd src-tauri && cargo test -p powertodo-core store::metrics`
Expected: 6 passed.

- [ ] **Step 5: Commit**

```bash
git add src-tauri/core/src/store/metrics.rs src-tauri/core/src/store/mod.rs src-tauri/core/src/store/paths.rs src-tauri/core/Cargo.toml
git commit -m "feat(core): daily health summaries in _metrics"
```

---

### Task 2: Sync `_metrics` like the completion log

**Files:**
- Modify: `src-tauri/core/src/sync/mod.rs` (LogFolder)
- Modify: `src-tauri/core/src/sync/backend.rs` (trait + memory backend)
- Modify: `src-tauri/core/src/sync/webdav.rs`
- Modify: `src-tauri/src/sync/gdrive.rs`
- Modify: `src-tauri/core/src/sync/engine.rs`
- Modify: `src-tauri/src/commands/mod.rs` (host `metrics_changed`)
- Modify: `src/api/events.ts` (`onMetricsChanged`)

**Interfaces:**
- Consumes: `store::metrics::METRICS_DIR` (Task 1).
- Produces:
  - `pub enum LogFolder { Activity, Metrics }` in `sync/mod.rs` with `dir() -> &'static str` (`"_activity"` / `"_metrics"`), `key_prefix() -> &'static str` (`"_activity/"` / `"_metrics/"`), `const ALL: [LogFolder; 2]`.
  - `pub fn is_log_key(name: &str) -> bool` (either folder, leaf by `is_activity_leaf`); `is_activity_key` stays and is used for the activity-only places.
  - Trait methods renamed: `list_log(&self, folder: LogFolder)` and `upload_log(&self, folder, name, existing, bytes)`; `list_activity` / `upload_activity` are removed (every caller passes `LogFolder::Activity`).
  - `SyncReport.metrics: Vec<String>`; `SyncHost::metrics_changed(&self, files: &[String]) {}` (default no-op); the app host emits `metrics-changed` `{ files }`.
  - TS: `onMetricsChanged(cb: (files: string[]) => void): () => void`.

Every place that handles the activity folder today handles both folders after this task. The list of places (from `grep -n "activity" src-tauri/core/src/sync/engine.rs`):

| Place | Change |
|---|---|
| `versions`, `remote_fingerprint` filters | `is_activity_key` becomes `is_log_key` |
| `with_activity(files, log)` | becomes `with_log(folder, files, log)` (prefix from `folder.key_prefix()`) |
| `check_remote` listing (~line 991) | lists both folders, `with_log` each |
| run start (~line 1182) | `remote_logs: Vec<(LogFolder, Option<Option<Vec<RemoteFile>>>)>`, one listing per folder, failure label `format!("{}/", folder.dir())` |
| `seen` building | `with_log` per folder |
| `activity_dir` | `log_dir(folder) = data_dir.join(folder.dir())` |
| step (6b2) | loop over `LogFolder::ALL`, call `sync_log(folder, …)` |
| step (7) keep records | `is_activity_key` becomes `is_log_key` |
| after-run re-listing | list both folders; touched keys from `report.activity` (Activity prefix) and `report.metrics` (Metrics prefix) |
| `sync_activity` | becomes `sync_log(&self, folder, host, backend, dir, state, report, remote, is_retry)`; uses `folder.key_prefix()`, `backend.upload_log(folder, …)`, pushes to `report.activity` or `report.metrics`, calls `host.activity_changed` or `host.metrics_changed` |
| `list_activity_files(dir)` | `list_log_files(dir)` (same body) |
| `activity_dir_label()` | `log_dir_label(folder)` |
| line ~2478 comment | mention both folders |

Memory backend (`backend.rs`): keep one `log_folders: BTreeSet<&'static str>` instead of `activity_folder: bool`; prefix by `folder.key_prefix()`. Keep `wipe_activity` / `empty_activity` (tests use them) and add `wipe_metrics` / `empty_metrics` as one-liners over a shared `wipe_log(folder)` / `empty_log(folder)`.

WebDAV: `log_url(folder)` = base + `folder.dir()` + `/`; `list_log_files(folder)`; `in_log(folder, f)` sets `id = format!("{}{}", folder.key_prefix(), f.name)`; `upload_log` makes the folder then `upload_in(folder.key_prefix(), …)`. Check that `download` resolves an id starting with `_metrics/` the way it does for `_activity/` (`grep -n "fn download" -A20 src-tauri/core/src/sync/webdav.rs`); if it matches `ACTIVITY_SUB` explicitly, extend it to both prefixes.

Google Drive: `PROP_ACTIVITY` / `ACTIVITY_FOLDER_NAME` become per folder: `fn log_prop(folder) -> &'static str` (`"activity"` / `"metrics"`) and `folder.dir()` for the name; `log_folders(folder)`, `list_log_files(folder)`, `log_folder(folder)`. The existing tests keep their queries for activity; add the metrics equivalents.

- [ ] **Step 1: Write the failing engine tests** (next to the activity tests in `engine.rs`)

```rust
    fn put_metric(pc: &Pc, leaf: &str, lines: &[String]) {
        let dir = pc.data.join(crate::store::metrics::METRICS_DIR);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(leaf), lines.iter().map(|l| format!("{l}\n")).collect::<String>()).unwrap();
    }

    fn metric_of(pc: &Pc, leaf: &str) -> Vec<String> {
        let path = pc.data.join(crate::store::metrics::METRICS_DIR).join(leaf);
        fs::read_to_string(path).unwrap().lines().map(str::to_string).collect()
    }

    fn metric_line(date: &str) -> String {
        format!(r#"{{"id":"{date}@2026-12-16T08:00:00","date":"{date}","readAt":"2026-12-16T08:00:00","device":"dev-a"}}"#)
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
        assert_eq!(metric_of(&b, "health.dev-a.jsonl"), [metric_line("2026-12-15")]);
        assert!(b.events().iter().any(|e| matches!(e, Event::MetricsChanged(f) if f == &["health.dev-a.jsonl".to_string()])));
        // Gone on the target: copied up again, never archived.
        remote.empty_metrics();
        let r = a.sync().await;
        assert_eq!(r.metrics, ["health.dev-a.jsonl"], "{r:?}");
        assert!(remote.archived().is_empty(), "{:?}", remote.archived());
        // Gone locally: copied down again.
        fs::remove_file(a.data.join("_metrics/health.dev-a.jsonl")).unwrap();
        a.sync().await;
        assert_eq!(metric_of(&a, "health.dev-a.jsonl"), [metric_line("2026-12-15")]);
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
        assert_eq!(remote.list_log(LogFolder::Metrics).await.unwrap().unwrap().len(), 1);
    }
```

The test host's `Event` enum (find it with `grep -n "enum Event" -A20 src-tauri/core/src/sync/engine.rs`) gets `MetricsChanged(Vec<String>)`, recorded by the test host's `metrics_changed`. In the existing activity tests replace `remote.list_activity()` with `remote.list_log(LogFolder::Activity)`.

Add WebDAV and Drive listing tests mirroring `activity_listing_of_a_missing_folder_is_none` (webdav, path `/powertodo/_metrics/`) and `activity_listing_without_the_folder_is_none` / `activity_upload_creates_inside_the_activity_folder` (gdrive, `appProperties … value='metrics'`, folder name `_metrics`). Copy each existing activity test, rename `activity` to `metrics` in the test name, the path, the property value and the call (`list_log(LogFolder::Metrics)`, `upload_log(LogFolder::Metrics, "health.dev-a.jsonl", None, b"x\n".to_vec())`).

- [ ] **Step 2: Run them to see them fail**

Run: `cd src-tauri && cargo test -p powertodo-core sync:: 2>&1 | tail -5`
Expected: FAIL to compile (`LogFolder`, `list_log`, `metrics` missing).

- [ ] **Step 3: Implement** the table above. `sync/mod.rs`:

```rust
/// The folders of per-device JSON-lines files, synced by the log pass: merged by line id on a
/// conflict, never archived (spec 生産性 §1.1, §1.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LogFolder {
    Activity,
    Metrics,
}

impl LogFolder {
    pub const ALL: [LogFolder; 2] = [LogFolder::Activity, LogFolder::Metrics];

    pub fn dir(self) -> &'static str {
        match self {
            LogFolder::Activity => "_activity",
            LogFolder::Metrics => "_metrics",
        }
    }

    pub fn key_prefix(self) -> &'static str {
        match self {
            LogFolder::Activity => ACTIVITY_KEY_PREFIX,
            LogFolder::Metrics => METRICS_KEY_PREFIX,
        }
    }
}

pub const METRICS_KEY_PREFIX: &str = "_metrics/";

/// `true` for `_activity/<leaf>.jsonl` and `_metrics/<leaf>.jsonl`.
pub fn is_log_key(name: &str) -> bool {
    LogFolder::ALL
        .iter()
        .any(|f| name.strip_prefix(f.key_prefix()).is_some_and(is_activity_leaf))
}
```


Trait in `backend.rs`:

```rust
    /// The `*.jsonl` files directly in the folder, `None` when the target has no such folder (it
    /// is made on the first upload and stays). Complete or `Err`, like [`StorageBackend::list`].
    fn list_log(&self, _folder: LogFolder) -> BoxFut<'_, Option<Vec<RemoteFile>>> {
        Box::pin(async { Ok(None) })
    }
    /// [`StorageBackend::upload`] inside the folder (created when needed).
    fn upload_log<'a>(
        &'a self,
        _folder: LogFolder,
        _name: &'a str,
        _existing: Option<&'a RemoteFile>,
        _bytes: Vec<u8>,
    ) -> BoxFut<'a, RemoteFile> {
        Box::pin(async {
            Err(BackendError::Other("この同期先は記録のファイルを扱えません".into()))
        })
    }
```

App host (`src-tauri/src/commands/mod.rs`, next to `activity_changed`):

```rust
    fn metrics_changed(&self, files: &[String]) {
        let _ = self.app.emit("metrics-changed", serde_json::json!({ "files": files }));
    }
```

`src/api/events.ts`, after `onActivityChanged`:

```ts
/** `metrics-changed`: health and screen time summary files (`health.<device>.jsonl`) a sync wrote here; the analysis reads again. */
export function onMetricsChanged(cb: (files: string[]) => void): () => void {
  return subscribe<{ files: string[] }>("metrics-changed", (p) => cb(p.files));
}
```

- [ ] **Step 4: Run the sync tests and the whole workspace**

Run: `cd src-tauri && cargo test -p powertodo-core sync:: && cargo test -p powertodo --lib sync::gdrive && cargo test --workspace 2>&1 | grep -E "^test result|FAILED|panicked" | head`
Expected: all pass (the known flaky `store::watcher::tests::batches_are_delivered_after_quiet_period` may fail alone; re-run it once).

- [ ] **Step 5: Commit**

```bash
git add src-tauri src/api/events.ts
git commit -m "feat(sync): sync _metrics like the completion log"
```

---

### Task 3: The HealthKit reader (Swift plugin)

**Files:**
- Create: `scripts/healthkit-types.sh`
- Create: `src-tauri/plugins/ios/ios/Sources/HealthTypes.swift` (generated)
- Create: `src-tauri/plugins/ios/ios/Sources/HealthReader.swift`
- Modify: `src-tauri/plugins/ios/ios/Sources/PowerToDoIosPlugin.swift` (commands)
- Modify: `src-tauri/plugins/ios/src/lib.rs`, `src/mobile.rs`, `src/stub.rs`
- Modify: `src-tauri/gen/apple/project.yml`, `src-tauri/Info.ios.plist` (then `xcodegen generate`)

**Interfaces:**
- Produces (Rust, `tauri_plugin_powertodo_ios`):
  - `pub enum HealthStatus { Unavailable, ShouldRequest, Unnecessary }` (serde camelCase strings `"unavailable"`, `"shouldRequest"`, `"unnecessary"`)
  - `pub struct HealthReading { days: Vec<RawDay>, sleep: Vec<powertodo_core::store::metrics::SleepSample> }` and `pub struct RawDay { date: NaiveDate, q: BTreeMap<String, Quantity>, c: BTreeMap<String, Category>, workouts: BTreeMap<String, Workout>, mind: Option<Mind> }` (re-using the core types; the plugin crate gets `powertodo-core` as a dependency, check it is not already one: `grep -n core src-tauri/plugins/ios/Cargo.toml`)
  - `PowerToDoIos::health_status(&self) -> Result<HealthStatus>`
  - `PowerToDoIos::health_request(&self) -> Result<()>` (blocks until HealthKit answers; call off the main thread)
  - `PowerToDoIos::health_read(&self, days: u32) -> Result<HealthReading>`
  - `PowerToDoIos::on_health_change(&self, handler: impl Fn() + Send + Sync + 'static) -> Result<()>` (registers the `healthChanged` listener, then starts the observers)
  - The stub returns `Err(Error::Unsupported)` for all four.

If adding `powertodo-core` to the plugin crate makes a dependency cycle or pulls desktop-only code, instead define `RawDay` with `serde_json::Value` maps in the plugin and convert in the app crate (Task 4). Record the choice.

- [ ] **Step 1: The type list generator** `scripts/healthkit-types.sh`:

```sh
#!/bin/sh
# Writes HealthTypes.swift: every quantity and category type identifier of the iOS SDK that is not
# deprecated, with the iOS version it came in. Run again after an Xcode update and commit the result.
set -eu
sdk=$(xcrun --sdk iphoneos --show-sdk-path)
h=$sdk/System/Library/Frameworks/HealthKit.framework/Headers/HKTypeIdentifiers.h
out=$(cd "$(dirname "$0")/.." && pwd)/src-tauri/plugins/ios/ios/Sources/HealthTypes.swift
list() {
  grep -E "^HK_EXTERN $1 const" "$h" | grep -v DEPRECATED \
    | sed -E "s/.*const ($1[A-Za-z0-9]+).*ios\(([0-9]+)\.[0-9]+\).*/  (\"\1\", \2),/"
}
{
  echo "// Generated by scripts/healthkit-types.sh from $(basename "$sdk"). Do not edit."
  echo "// (identifier, first iOS major version). Types the running iOS does not know are skipped at run time."
  echo ""
  echo "let healthQuantityTypes: [(String, Int)] = ["
  list HKQuantityTypeIdentifier
  echo "]"
  echo ""
  echo "let healthCategoryTypes: [(String, Int)] = ["
  list HKCategoryTypeIdentifier
  echo "]"
} > "$out"
echo "wrote $out"
```

Run: `sh scripts/healthkit-types.sh && grep -c '",' src-tauri/plugins/ios/ios/Sources/HealthTypes.swift`
Expected: `wrote …`, then 192 (121 quantity + 71 category with the iOS 27.0 SDK). Check that no line still contains `HK_EXTERN` (`grep -c HK_EXTERN` prints 0).

- [ ] **Step 2: Entitlements and usage text.** In `project.yml`, target `powertodo_iOS`, add under `info.properties`:

```yaml
        NSHealthShareUsageDescription: 睡眠や歩数を読み、生産性の点と並べて見るために使います。読むだけで、書き込みはしません。
```

and an `entitlements.properties` block:

```yaml
      properties:
        com.apple.developer.healthkit: true
        com.apple.developer.healthkit.access: []
        com.apple.developer.healthkit.background-delivery: true
```

Add the same `NSHealthShareUsageDescription` key and string to `src-tauri/Info.ios.plist`. Then `cd src-tauri/gen/apple && xcodegen generate` and check `grep -c X8BG35W3NC powertodo.xcodeproj/project.pbxproj project.yml` prints 0 for both.

- [ ] **Step 3: `HealthReader.swift`**

```swift
import Foundation
import HealthKit

/// Reads HealthKit into daily summaries (spec 生産性 §1.2). Never writes to HealthKit.
final class HealthReader {
  let store = HKHealthStore()
  private var observers: [HKObserverQuery] = []

  /// Every type this iOS knows from the generated list, plus workouts and State of Mind.
  lazy var readTypes: Set<HKObjectType> = {
    var types = Set<HKObjectType>()
    for (id, _) in healthQuantityTypes {
      if let t = HKObjectType.quantityType(forIdentifier: HKQuantityTypeIdentifier(rawValue: id)) { types.insert(t) }
    }
    for (id, _) in healthCategoryTypes {
      if let t = HKObjectType.categoryType(forIdentifier: HKCategoryTypeIdentifier(rawValue: id)) { types.insert(t) }
    }
    types.insert(HKObjectType.workoutType())
    if #available(iOS 18.0, *) { types.insert(HKObjectType.stateOfMindType()) }
    return types
  }()

  /// The types the background delivery watches: the ones the analysis shows first.
  private var watched: [HKSampleType] {
    [HKQuantityType(.stepCount), HKQuantityType(.heartRate), HKQuantityType(.activeEnergyBurned), HKCategoryType(.sleepAnalysis)]
  }

  func status(_ done: @escaping (String) -> Void) {
    guard HKHealthStore.isHealthDataAvailable() else { return done("unavailable") }
    store.getRequestStatusForAuthorization(toShare: [], read: readTypes) { status, _ in
      done(status == .unnecessary ? "unnecessary" : "shouldRequest")
    }
  }

  func request(_ done: @escaping (Error?) -> Void) {
    store.requestAuthorization(toShare: [], read: readTypes) { _, error in done(error) }
  }

  /// Observer queries for `watched`, with background delivery. `changed` runs on every report
  /// (also once right after starting); the caller decides how often to read.
  func observe(_ changed: @escaping () -> Void) {
    guard observers.isEmpty, HKHealthStore.isHealthDataAvailable() else { return }
    for type in watched {
      let q = HKObserverQuery(sampleType: type, predicate: nil) { _, finish, error in
        if error == nil { changed() }
        finish()
      }
      store.execute(q)
      observers.append(q)
      store.enableBackgroundDelivery(for: type, frequency: .immediate) { _, _ in }
    }
  }

  // MARK: reading

  struct Reading: Encodable {
    var days: [Day]
    var sleep: [SleepSample]
  }
  struct Day: Encodable {
    var date: String
    var q: [String: Quantity] = [:]
    var c: [String: Category] = [:]
    var workouts: [String: Workout] = [:]
    var mind: Mind?
  }
  struct Quantity: Encodable { var unit: String; var sum: Double?; var avg: Double?; var min: Double?; var max: Double? }
  struct Category: Encodable { var count: Int; var minutes: Double? }
  struct Workout: Encodable { var count: Int; var minutes: Double }
  struct Mind: Encodable { var count: Int; var valence: Double }
  struct SleepSample: Encodable { var stage: String; var start: String; var end: String }

  private static let dayFormat: DateFormatter = {
    let f = DateFormatter()
    f.calendar = Calendar(identifier: .gregorian)
    f.locale = Locale(identifier: "en_US_POSIX")
    f.dateFormat = "yyyy-MM-dd"
    return f
  }()
  private static let timeFormat: DateFormatter = {
    let f = DateFormatter()
    f.calendar = Calendar(identifier: .gregorian)
    f.locale = Locale(identifier: "en_US_POSIX")
    f.dateFormat = "yyyy-MM-dd'T'HH:mm:ss"
    return f
  }()

  /// The last `days` days (today included), in the device's calendar and time zone.
  func read(days: Int) async -> Reading {
    let cal = Calendar.current
    let end = Date()
    let start = cal.date(byAdding: .day, value: -(days - 1), to: cal.startOfDay(for: end))!
    var byDay: [String: Day] = [:]
    func day(_ d: Date) -> String { HealthReader.dayFormat.string(from: d) }
    func touch(_ key: String, _ edit: (inout Day) -> Void) {
      var d = byDay[key] ?? Day(date: key)
      edit(&d)
      byDay[key] = d
    }

    let quantityTypes = readTypes.compactMap { $0 as? HKQuantityType }
    let units = (try? await store.preferredUnits(for: Set(quantityTypes))) ?? [:]
    for type in quantityTypes {
      guard let unit = units[type] else { continue }
      let cumulative = type.aggregationStyle == .cumulative
      let options: HKStatisticsOptions = cumulative ? .cumulativeSum : [.discreteAverage, .discreteMin, .discreteMax]
      for s in await statistics(type, options: options, from: start, to: end) {
        let key = day(s.startDate)
        let q: Quantity
        if cumulative {
          guard let sum = s.sumQuantity() else { continue }
          q = Quantity(unit: unit.unitString, sum: sum.doubleValue(for: unit))
        } else {
          guard let avg = s.averageQuantity() else { continue }
          q = Quantity(unit: unit.unitString, avg: avg.doubleValue(for: unit),
                       min: s.minimumQuantity()?.doubleValue(for: unit), max: s.maximumQuantity()?.doubleValue(for: unit))
        }
        touch(key) { $0.q[type.identifier] = q }
      }
    }

    var sleep: [SleepSample] = []
    for type in readTypes.compactMap({ $0 as? HKCategoryType }) {
      let found = await samples(type, from: cal.date(byAdding: .day, value: -1, to: start)!, to: end)
      if type == HKCategoryType(.sleepAnalysis) {
        for case let s as HKCategorySample in found {
          guard let stage = HealthReader.stage(s.value) else { continue }
          sleep.append(SleepSample(stage: stage, start: HealthReader.timeFormat.string(from: s.startDate), end: HealthReader.timeFormat.string(from: s.endDate)))
        }
        continue
      }
      for s in found where s.startDate >= start {
        let key = day(s.startDate)
        let minutes = type == HKCategoryType(.mindfulSession) ? s.endDate.timeIntervalSince(s.startDate) / 60 : nil
        touch(key) {
          var c = $0.c[type.identifier] ?? Category(count: 0, minutes: minutes == nil ? nil : 0)
          c.count += 1
          if let m = minutes { c.minutes = (c.minutes ?? 0) + m }
          $0.c[type.identifier] = c
        }
      }
    }

    for case let w as HKWorkout in await samples(HKObjectType.workoutType(), from: start, to: end) {
      let name = String(w.workoutActivityType.rawValue)
      touch(day(w.startDate)) {
        var x = $0.workouts[name] ?? Workout(count: 0, minutes: 0)
        x.count += 1
        x.minutes += w.duration / 60
        $0.workouts[name] = x
      }
    }

    if #available(iOS 18.0, *) {
      for case let m as HKStateOfMind in await samples(HKObjectType.stateOfMindType(), from: start, to: end) {
        touch(day(m.startDate)) {
          let cur = $0.mind ?? Mind(count: 0, valence: 0)
          let n = cur.count + 1
          $0.mind = Mind(count: n, valence: (cur.valence * Double(cur.count) + m.valence) / Double(n))
        }
      }
    }
    return Reading(days: byDay.values.sorted { $0.date < $1.date }, sleep: sleep)
  }

  /// HKCategoryValueSleepAnalysis to the stage names of `metrics::SleepStage`.
  static func stage(_ value: Int) -> String? {
    switch HKCategoryValueSleepAnalysis(rawValue: value) {
    case .inBed: return "inBed"
    case .asleepUnspecified: return "asleep"
    case .awake: return "awake"
    case .asleepCore: return "core"
    case .asleepDeep: return "deep"
    case .asleepREM: return "rem"
    default: return nil
    }
  }

  private func statistics(_ type: HKQuantityType, options: HKStatisticsOptions, from: Date, to: Date) async -> [HKStatistics] {
    await withCheckedContinuation { cont in
      let q = HKStatisticsCollectionQuery(
        quantityType: type, quantitySamplePredicate: HKQuery.predicateForSamples(withStart: from, end: to),
        options: options, anchorDate: from, intervalComponents: DateComponents(day: 1))
      q.initialResultsHandler = { _, result, _ in
        var out: [HKStatistics] = []
        result?.enumerateStatistics(from: from, to: to) { s, _ in out.append(s) }
        cont.resume(returning: out)
      }
      store.execute(q)
    }
  }

  private func samples(_ type: HKSampleType, from: Date, to: Date) async -> [HKSample] {
    await withCheckedContinuation { cont in
      let q = HKSampleQuery(
        sampleType: type, predicate: HKQuery.predicateForSamples(withStart: from, end: to),
        limit: HKObjectQueryNoLimit, sortDescriptors: nil
      ) { _, result, _ in cont.resume(returning: result ?? []) }
      store.execute(q)
    }
  }
}
```

Before writing it, check each API against the SDK (no guessing): `grep -n "preferredUnits\|aggregationStyle\|stateOfMindType\|allAsleepValues" $(xcrun --sdk iphoneos --show-sdk-path)/System/Library/Frameworks/HealthKit.framework/Headers/*.h` and the Swift overlay (`HealthKit.swiftmodule/arm64e-apple-ios.swiftinterface`) for the async `preferredUnits(for:)` and `HKStateOfMind.valence`. Adjust the call (completion-handler form) if the async form is not in the interface.

- [ ] **Step 4: Plugin commands** in `PowerToDoIosPlugin.swift` (inside the class):

```swift
  private let health = HealthReader()

  private struct HealthDaysArgs: Decodable { let days: Int }
  private struct StatusReply: Encodable { let status: String }

  @objc func healthStatus(_ invoke: Invoke) {
    health.status { invoke.resolve(StatusReply(status: $0)) }
  }

  /// Resolves when HealthKit answers. In the spike the sheet never appeared and the answer came
  /// about 3 minutes later; the screen tells the person how to allow it in Settings meanwhile.
  @objc func healthRequest(_ invoke: Invoke) {
    health.request { error in
      if let error { invoke.reject(error.localizedDescription) } else { invoke.resolve() }
    }
  }

  @objc func healthRead(_ invoke: Invoke) throws {
    let args = try invoke.parseArgs(HealthDaysArgs.self)
    Task {
      let reading = await health.read(days: args.days)
      invoke.resolve(reading)
    }
  }

  /// Starts the observers once the Rust side registered its `healthChanged` listener.
  @objc func startHealthObserver(_ invoke: Invoke) {
    health.observe { [weak self] in try? self?.trigger("healthChanged", data: [String: String]()) }
    invoke.resolve()
  }
```

Check that `trigger(_:data:)` accepts an empty `[String: String]` (it takes `Encodable`, see `Plugin.swift:51`) and that `invoke.resolve` accepts an `Encodable` (used by `authenticate` already).

- [ ] **Step 5: Rust bindings** (`plugins/ios/src/lib.rs`): add the types; `mobile.rs`:

```rust
    pub fn health_status(&self) -> Result<HealthStatus> {
        #[derive(Deserialize)]
        struct Reply {
            status: HealthStatus,
        }
        self.0
            .run_mobile_plugin::<Reply>("healthStatus", ())
            .map(|r| r.status)
            .map_err(|e| Error::Failed(e.to_string()))
    }

    pub fn health_request(&self) -> Result<()> {
        self.0
            .run_mobile_plugin::<()>("healthRequest", ())
            .map_err(|e| Error::Failed(e.to_string()))
    }

    pub fn health_read(&self, days: u32) -> Result<HealthReading> {
        #[derive(Serialize)]
        struct Args {
            days: u32,
        }
        self.0
            .run_mobile_plugin::<HealthReading>("healthRead", Args { days })
            .map_err(|e| Error::Failed(e.to_string()))
    }

    pub fn on_health_change(&self, handler: impl Fn() + Send + Sync + 'static) -> Result<()> {
        #[derive(Serialize)]
        struct RegisterListener {
            event: &'static str,
            handler: Channel,
        }
        let channel = Channel::new(move |_| {
            handler();
            Ok(())
        });
        let failed = |e: tauri::plugin::mobile::PluginInvokeError| Error::Failed(e.to_string());
        self.0
            .run_mobile_plugin::<()>("registerListener", RegisterListener { event: "healthChanged", handler: channel })
            .map_err(failed)?;
        self.0.run_mobile_plugin::<()>("startHealthObserver", ()).map_err(failed)
    }
```

`stub.rs`: the same four methods returning `Err(Error::Unsupported)`. Add a unit test in `lib.rs` tests that `HealthStatus` reads `"shouldRequest"` and that a `HealthReading` JSON with one day, one quantity and one sleep sample deserializes (fixed JSON string, invented values).

- [ ] **Step 6: Build checks**

Run: `cd src-tauri && cargo test -p tauri-plugin-powertodo-ios && cargo build -p powertodo` (desktop compiles the stub), then `scripts/ios-build.sh sim <a simulator UDID from xcrun simctl list devices available>`.
Expected: tests pass; desktop builds; the simulator build succeeds (Swift compiles).

- [ ] **Step 7: Commit**

```bash
git add scripts/healthkit-types.sh src-tauri/plugins/ios src-tauri/gen/apple src-tauri/Info.ios.plist
git commit -m "feat(ios): read HealthKit into daily summaries"
```

---

### Task 4: Health commands and when the iPhone reads

**Files:**
- Create: `src-tauri/src/commands/health.rs`
- Modify: `src-tauri/src/commands/mod.rs` (`pub mod health;`), `src-tauri/src/lib.rs` (handlers, observer at setup, resume)
- Modify: `src/api/client.ts`, `src/types/model.ts`

**Interfaces:**
- Consumes: `metrics::{write_health, read_health, assign_sleep, HealthDay}` (Task 1), plugin `health_*` (Task 3), `SyncReason::AfterSave`.
- Produces:
  - Commands: `health_status() -> String` (`"unavailable" | "shouldRequest" | "unnecessary"`; desktop always `"unavailable"`), `health_request() -> ()`, `health_refresh() -> bool` (read 14 days now; true when the file changed), `health_days() -> Vec<HealthDay>` (all devices, from the data folder; works on desktop too).
  - `pub fn refresh_in_background(app: &AppHandle, force: bool)`: reads at most once per `MIN_GAP` (10 min) unless `force`; never two at once.
  - Pure: `pub fn build_days(reading: HealthReading, device: &str, read_at: NaiveDateTime) -> Vec<HealthDay>` (joins `assign_sleep` into the days; a day with only sleep gets its own entry).
  - TS: `api.healthStatus(): Promise<HealthStatus>`, `api.healthRequest(): Promise<void>`, `api.healthRefresh(): Promise<boolean>`, `api.healthDays(): Promise<HealthDay[]>`; types `HealthStatus`, `HealthDay`, `HealthQuantity`, `HealthSleep` in `model.ts`.

- [ ] **Step 1: Failing tests** for `build_days` and the throttle (in `health.rs`):

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sleep_joins_its_wake_day_and_a_sleep_only_day_is_kept() {
        let json = r#"{"days":[{"date":"2026-12-15","q":{"HKQuantityTypeIdentifierStepCount":{"unit":"count","sum":7000}}}],
          "sleep":[{"stage":"core","start":"2026-12-14T23:00:00","end":"2026-12-15T06:00:00"},
                   {"stage":"core","start":"2026-12-15T23:30:00","end":"2026-12-16T06:30:00"}]}"#;
        let reading: HealthReading = serde_json::from_str(json).unwrap();
        let at = NaiveDateTime::parse_from_str("2026-12-16T08:00:00", "%Y-%m-%dT%H:%M:%S").unwrap();
        let days = build_days(reading, "dev-a", at);
        assert_eq!(days.len(), 2);
        assert_eq!(days[0].date.to_string(), "2026-12-15");
        assert_eq!(days[0].sleep.as_ref().unwrap().asleep, 420.0);
        assert_eq!(days[0].q["HKQuantityTypeIdentifierStepCount"].sum, Some(7000.0));
        assert_eq!(days[1].date.to_string(), "2026-12-16");
        assert!(days[1].q.is_empty());
        assert!(days.iter().all(|d| d.device == "dev-a" && d.read_at == at));
    }

    #[test]
    fn the_throttle_lets_one_read_through_per_gap() {
        let t = Throttle::default();
        let t0 = std::time::Instant::now();
        assert!(t.begin(t0, false));
        assert!(!t.begin(t0, true), "never two at once");
        t.end(t0);
        assert!(!t.begin(t0 + std::time::Duration::from_secs(60), false));
        assert!(t.begin(t0 + std::time::Duration::from_secs(60), true), "forced");
        t.end(t0 + std::time::Duration::from_secs(60));
        assert!(t.begin(t0 + MIN_GAP + std::time::Duration::from_secs(61), false));
    }
}
```

`HealthReading` here is the plugin's type (Task 3). These tests run on desktop: `build_days` and `Throttle` must not be behind `cfg(mobile)`.

- [ ] **Step 2: Run them to see them fail**

Run: `cd src-tauri && cargo test -p powertodo --lib commands::health`
Expected: FAIL to compile.

- [ ] **Step 3: Implement `health.rs`**

```rust
//! Health (spec 生産性 §1.2): the iPhone reads HealthKit into `_metrics/health.<device>.jsonl`;
//! every platform reads the days back for the analysis. Reads on launch (when allowed before), on
//! return to the front and on background delivery, at most once per `MIN_GAP` unless forced.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use chrono::NaiveDateTime;
use tauri::{AppHandle, Manager, State};
use tauri_plugin_powertodo_ios::HealthReading;

use super::{AppState, with_store};
use crate::error::{AppError, AppResult};
use crate::store::metrics::{self, HealthDay};

pub const MIN_GAP: Duration = Duration::from_secs(600);
const DAYS: u32 = 14;

#[derive(Default)]
pub struct Throttle(Mutex<(bool, Option<Instant>)>);

impl Throttle {
    /// `true` when a read may start now (and marks it running).
    pub fn begin(&self, now: Instant, force: bool) -> bool {
        let mut g = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let (running, last) = *g;
        if running || (!force && last.is_some_and(|l| now.duration_since(l) < MIN_GAP)) {
            return false;
        }
        g.0 = true;
        true
    }
    pub fn end(&self, now: Instant) {
        let mut g = self.0.lock().unwrap_or_else(|e| e.into_inner());
        *g = (false, Some(now));
    }
}

static THROTTLE: std::sync::LazyLock<Throttle> = std::sync::LazyLock::new(Throttle::default);

pub fn build_days(reading: HealthReading, device: &str, read_at: NaiveDateTime) -> Vec<HealthDay> {
    let mut nights = metrics::assign_sleep(&reading.sleep);
    let mut days: Vec<HealthDay> = reading
        .days
        .into_iter()
        .map(|d| HealthDay {
            sleep: nights.remove(&d.date),
            date: d.date,
            read_at,
            device: device.to_string(),
            q: d.q,
            c: d.c,
            workouts: d.workouts,
            mind: d.mind,
        })
        .collect();
    for (date, sleep) in nights {
        days.push(HealthDay {
            date,
            read_at,
            device: device.to_string(),
            q: Default::default(),
            c: Default::default(),
            sleep: Some(sleep),
            workouts: Default::default(),
            mind: None,
        });
    }
    days.sort_by_key(|d| d.date);
    days
}

/// Reads 14 days and writes them; asks for a sync when the file changed. Blocking: call off the main thread.
#[cfg(mobile)]
fn refresh_now(app: &AppHandle) -> AppResult<bool> {
    use tauri_plugin_powertodo_ios::PowerToDoIosExt;
    let reading = app
        .powertodo_ios()
        .health_read(DAYS)
        .map_err(|e| AppError::Io { message: e.to_string() })?;
    let state = app.state::<AppState>();
    let device = state
        .lock_settings()
        .device_id
        .clone()
        .unwrap_or_else(|| "unknown".to_string());
    let read_at = chrono::Local::now().naive_local().with_nanosecond(0).unwrap_or_default();
    let days = build_days(reading, &device, read_at);
    let changed = with_store_blocking(&state, |s| metrics::write_health(s.paths(), &device, &days))?;
    if changed {
        state.sync.request(powertodo_core::sync::engine::SyncReason::AfterSave);
    }
    Ok(changed)
}

/// Throttled background read (launch, return to the front, background delivery).
pub fn refresh_in_background(app: &AppHandle, force: bool) {
    #[cfg(mobile)]
    {
        let handle = app.clone();
        tauri::async_runtime::spawn_blocking(move || {
            if !THROTTLE.begin(Instant::now(), force) {
                return;
            }
            let _ = refresh_now(&handle);
            THROTTLE.end(Instant::now());
        });
    }
    #[cfg(not(mobile))]
    let _ = (app, force);
}
```

Then the commands. Look up how other blocking store access is done outside `#[tauri::command]` (`grep -n "fn with_store" -A15 src-tauri/src/commands/mod.rs`) and use that helper in place of the `with_store_blocking` name above (rename to the real one; if only the async `with_store` exists, read `state.paths` the way `productivity_summary` does inside `with_store`). Check the import paths of `SyncReason`, `AppError` and `chrono::Timelike` (for `with_nanosecond`).

```rust
#[tauri::command]
pub async fn health_status(app: AppHandle) -> AppResult<String> {
    #[cfg(mobile)]
    {
        use tauri_plugin_powertodo_ios::{HealthStatus, PowerToDoIosExt};
        let s = tauri::async_runtime::spawn_blocking(move || app.powertodo_ios().health_status())
            .await
            .map_err(|e| AppError::Io { message: e.to_string() })?
            .map_err(|e| AppError::Io { message: e.to_string() })?;
        return Ok(match s {
            HealthStatus::Unavailable => "unavailable",
            HealthStatus::ShouldRequest => "shouldRequest",
            HealthStatus::Unnecessary => "unnecessary",
        }
        .to_string());
    }
    #[cfg(not(mobile))]
    {
        let _ = app;
        Ok("unavailable".to_string())
    }
}

#[tauri::command]
pub async fn health_request(app: AppHandle) -> AppResult<()> {
    #[cfg(mobile)]
    {
        use tauri_plugin_powertodo_ios::PowerToDoIosExt;
        let handle = app.clone();
        tauri::async_runtime::spawn_blocking(move || handle.powertodo_ios().health_request())
            .await
            .map_err(|e| AppError::Io { message: e.to_string() })?
            .map_err(|e| AppError::Io { message: e.to_string() })?;
        start_observer(&app);
        refresh_in_background(&app, true);
    }
    #[cfg(not(mobile))]
    let _ = app;
    Ok(())
}

#[tauri::command]
pub async fn health_refresh(app: AppHandle) -> AppResult<bool> {
    #[cfg(mobile)]
    {
        return tauri::async_runtime::spawn_blocking(move || refresh_now(&app))
            .await
            .map_err(|e| AppError::Io { message: e.to_string() })?;
    }
    #[cfg(not(mobile))]
    {
        let _ = app;
        Ok(false)
    }
}

#[tauri::command]
pub async fn health_days(state: State<'_, AppState>) -> AppResult<Vec<HealthDay>> {
    with_store(state.inner(), |s| metrics::read_health(s.paths()))
}

/// Starts the HealthKit observers once (background delivery wakes the app; each report reads).
pub fn start_observer(app: &AppHandle) {
    #[cfg(mobile)]
    {
        use std::sync::atomic::{AtomicBool, Ordering};
        use tauri_plugin_powertodo_ios::PowerToDoIosExt;
        static STARTED: AtomicBool = AtomicBool::new(false);
        if STARTED.swap(true, Ordering::SeqCst) {
            return;
        }
        let handle = app.clone();
        if let Err(e) = app.powertodo_ios().on_health_change(move || refresh_in_background(&handle, false)) {
            eprintln!("health observer: {e}");
        }
    }
    #[cfg(not(mobile))]
    let _ = app;
}

/// At launch: when the person was asked before, start observing and read.
pub fn on_launch(app: &AppHandle) {
    #[cfg(mobile)]
    {
        use tauri_plugin_powertodo_ios::{HealthStatus, PowerToDoIosExt};
        let handle = app.clone();
        tauri::async_runtime::spawn_blocking(move || {
            if matches!(handle.powertodo_ios().health_status(), Ok(HealthStatus::Unnecessary)) {
                start_observer(&handle);
                refresh_in_background(&handle, true);
            }
        });
    }
    #[cfg(not(mobile))]
    let _ = app;
}
```

`lib.rs`: register `commands::health::{health_status, health_request, health_refresh, health_days}` in `generate_handler!`; call `commands::health::on_launch(app.handle())` in the `#[cfg(mobile)]` setup block after `on_path_change`; call `commands::health::refresh_in_background(handle, false)` next to `commands::sync::on_resumed(handle)`. After `refresh_now` writes a change, also emit `metrics-changed` with `["health.<device>.jsonl"]` so an open sheet reads again.

`src/types/model.ts`:

```ts
export type HealthStatus = "unavailable" | "shouldRequest" | "unnecessary";
export type HealthQuantity = { unit: string; sum?: number; avg?: number; min?: number; max?: number };
export type HealthSleep = { inBed: number; asleep: number; core: number; deep: number; rem: number; awake: number; start?: string; end?: string };
/** One day of `_metrics/health.<device>.jsonl` (spec 生産性 §1.2). Minutes for sleep; `q` keyed by HealthKit identifier. */
export type HealthDay = {
  date: string;
  readAt: string;
  device: string;
  q?: Record<string, HealthQuantity>;
  c?: Record<string, { count: number; minutes?: number }>;
  sleep?: HealthSleep;
  workouts?: Record<string, { count: number; minutes: number }>;
  mind?: { count: number; valence: number };
};
```

`src/api/client.ts`, next to the productivity calls:

```ts
  healthStatus: () => invoke<HealthStatus>("health_status"),
  healthRequest: () => invoke<void>("health_request"),
  healthRefresh: () => invoke<boolean>("health_refresh"),
  healthDays: () => invoke<HealthDay[]>("health_days"),
```

- [ ] **Step 4: Run the tests and type checks**

Run: `cd src-tauri && cargo test -p powertodo --lib commands::health && cargo clippy -p powertodo --lib 2>&1 | grep -A5 "health.rs" | head -20; cd .. && npx tsc --noEmit`
Expected: 2 passed; no clippy finding in `health.rs`; tsc clean.

- [ ] **Step 5: Commit**

```bash
git add src-tauri/src src/api/client.ts src/types/model.ts
git commit -m "feat(ios): read health on launch, return and background delivery"
```

---

### Task 5: Analysis helpers (`src/app/analysis.ts`)

**Files:**
- Create: `src/app/analysis.ts`, `src/app/analysis.test.ts`

**Interfaces:**
- Consumes: `HealthDay` (Task 4).
- Produces:
  - `export type AnalysisPeriod = "week" | "month" | "year" | "all"`
  - `export type Bucket = { key: string; label: string; from: string; to: string }` (dates `YYYY-MM-DD`, inclusive)
  - `export function periodBuckets(period: AnalysisPeriod, today: string, offset: number, weekStart: "mon" | "sun", firstDay: string | null): { title: string; buckets: Bucket[]; canNext: boolean }` — week: 7 day buckets; month: one per day of the month; year: 12 month buckets; all: one per month from `firstDay`'s month (or today's month) to today's month. `offset` 0 is the current period, -1 the one before; `canNext` is `offset < 0`. Titles: `"12月10日 - 12月16日"`, `"2026年12月"`, `"2026年"`, `"すべて"`.
  - `export type HealthItem = "sleep" | "regularity" | "steps" | "heartRate" | "activeEnergy"`
  - `export const HEALTH_ITEMS: { id: HealthItem; label: string; color: string }[]` — 睡眠 `#246FE0`, 規則正しさ `#8E7CC3`, 歩数 `#058527`, 心拍数 `#DC4C3E`, アクティブエネルギー `#EB8909`.
  - `export function dayValue(item: HealthItem, day: HealthDay): number | null` — sleep: `sleep.asleep` minutes; steps: `q[StepCount].sum`; heartRate: `q[HeartRate].avg`; activeEnergy: `q[ActiveEnergyBurned].sum`; regularity: null (it has its own series). Missing data is `null`, never 0.
  - `export function series(item: HealthItem, days: HealthDay[], buckets: Bucket[]): (number | null)[]` — per bucket the average of the days with a value; `null` when none.
  - `export function sleepWindows(days: HealthDay[], buckets: Bucket[]): ({ bed: number; wake: number } | null)[]` — minutes from midnight of the wake day (bed is negative before midnight); bucket average.
  - `export function average(values: (number | null)[]): number | null`
  - `export function formatItem(item: HealthItem, v: number): string` — `"6 時間 56 分"`, `"7,200 歩"`, `"62 拍/分"`, `"350 kcal"`; regularity uses `formatWindow`.
  - `export function formatWindow(w: { bed: number; wake: number }): string` — `"0:42 - 7:38"`.

- [ ] **Step 1: Failing tests** `src/app/analysis.test.ts`:

```ts
import { test } from "node:test";
import assert from "node:assert/strict";
import type { HealthDay } from "../types/model";
import { average, dayValue, formatItem, formatWindow, periodBuckets, series, sleepWindows } from "./analysis";

const STEPS = "HKQuantityTypeIdentifierStepCount";
const HR = "HKQuantityTypeIdentifierHeartRate";
const day = (date: string, extra: Partial<HealthDay> = {}): HealthDay => ({ date, readAt: `${date}T23:00:00`, device: "dev-a", ...extra });

test("week buckets follow the week start and the offset", () => {
  const w = periodBuckets("week", "2026-12-16", 0, "mon", null);
  assert.equal(w.buckets.length, 7);
  assert.equal(w.buckets[0].from, "2026-12-14");
  assert.equal(w.title, "12月14日 - 12月20日");
  assert.equal(w.canNext, false);
  const prev = periodBuckets("week", "2026-12-16", -1, "sun", null);
  assert.equal(prev.buckets[0].from, "2026-12-06");
  assert.equal(prev.canNext, true);
});

test("month, year and all buckets", () => {
  const m = periodBuckets("month", "2026-12-16", 0, "mon", null);
  assert.equal(m.buckets.length, 31);
  assert.equal(m.title, "2026年12月");
  const y = periodBuckets("year", "2026-12-16", 0, "mon", null);
  assert.equal(y.buckets.length, 12);
  assert.deepEqual([y.buckets[1].from, y.buckets[1].to], ["2026-02-01", "2026-02-28"]);
  const a = periodBuckets("all", "2026-12-16", 0, "mon", "2026-10-05");
  assert.deepEqual(a.buckets.map((b) => b.key), ["2026-10", "2026-11", "2026-12"]);
  assert.equal(a.title, "すべて");
});

test("a missing value is null, not 0", () => {
  assert.equal(dayValue("heartRate", day("2026-12-15")), null);
  assert.equal(dayValue("steps", day("2026-12-15", { q: { [STEPS]: { unit: "count", sum: 0 } } })), 0);
});

test("average ignores missing days", () => {
  assert.equal(average([null, 4, null, 8]), 6);
  assert.equal(average([null, null]), null);
  const days = [day("2026-12-01", { q: { [HR]: { unit: "count/min", avg: 60 } } }), day("2026-12-03", { q: { [HR]: { unit: "count/min", avg: 70 } } })];
  const m = periodBuckets("year", "2026-12-16", 0, "mon", null);
  assert.equal(series("heartRate", days, m.buckets)[11], 65);
  assert.equal(series("heartRate", days, m.buckets)[10], null);
});

test("sleep windows are minutes around the wake day's midnight", () => {
  const d = day("2026-12-15", { sleep: { inBed: 0, asleep: 400, core: 0, deep: 0, rem: 0, awake: 0, start: "2026-12-14T23:30:00", end: "2026-12-15T07:10:00" } });
  const w = sleepWindows([d], periodBuckets("month", "2026-12-16", 0, "mon", null).buckets)[14];
  assert.deepEqual(w, { bed: -30, wake: 430 });
  assert.equal(formatWindow(w!), "23:30 - 7:10");
});

test("values are written in Japanese units", () => {
  assert.equal(formatItem("sleep", 416), "6 時間 56 分");
  assert.equal(formatItem("steps", 7200.4), "7,200 歩");
  assert.equal(formatItem("heartRate", 61.6), "62 拍/分");
  assert.equal(formatItem("activeEnergy", 349.6), "350 kcal");
});
```

- [ ] **Step 2: Run to see it fail**

Run: `node --test src/app/analysis.test.ts` (use the same runner `npm run test:web` uses; check `package.json`)
Expected: FAIL (module missing).

- [ ] **Step 3: Implement `src/app/analysis.ts`**

```ts
import type { HealthDay } from "../types/model";

export type AnalysisPeriod = "week" | "month" | "year" | "all";
export type Bucket = { key: string; label: string; from: string; to: string };
export type HealthItem = "sleep" | "regularity" | "steps" | "heartRate" | "activeEnergy";

export const HEALTH_ITEMS: { id: HealthItem; label: string; color: string }[] = [
  { id: "sleep", label: "睡眠", color: "#246FE0" },
  { id: "regularity", label: "規則正しさ", color: "#8E7CC3" },
  { id: "steps", label: "歩数", color: "#058527" },
  { id: "heartRate", label: "心拍数", color: "#DC4C3E" },
  { id: "activeEnergy", label: "アクティブエネルギー", color: "#EB8909" },
];

const Q = {
  steps: "HKQuantityTypeIdentifierStepCount",
  heartRate: "HKQuantityTypeIdentifierHeartRate",
  activeEnergy: "HKQuantityTypeIdentifierActiveEnergyBurned",
} as const;

const pad = (n: number) => String(n).padStart(2, "0");
const iso = (d: Date) => `${d.getUTCFullYear()}-${pad(d.getUTCMonth() + 1)}-${pad(d.getUTCDate())}`;
const parse = (s: string) => new Date(`${s}T00:00:00Z`);
const addDays = (s: string, n: number) => {
  const d = parse(s);
  d.setUTCDate(d.getUTCDate() + n);
  return iso(d);
};
const monthBucket = (y: number, m: number): Bucket => {
  const from = `${y}-${pad(m)}-01`;
  const last = new Date(Date.UTC(y, m, 0)).getUTCDate();
  return { key: `${y}-${pad(m)}`, label: `${m}月`, from, to: `${y}-${pad(m)}-${pad(last)}` };
};

export function periodBuckets(period: AnalysisPeriod, today: string, offset: number, weekStart: "mon" | "sun", firstDay: string | null): { title: string; buckets: Bucket[]; canNext: boolean } {
  const t = parse(today);
  const canNext = offset < 0;
  if (period === "week") {
    const dow = t.getUTCDay(); // 0 = Sunday
    const back = weekStart === "mon" ? (dow + 6) % 7 : dow;
    const from = addDays(today, -back + offset * 7);
    const buckets = Array.from({ length: 7 }, (_, i) => {
      const d = addDays(from, i);
      return { key: d, label: String(Number(d.slice(8))), from: d, to: d };
    });
    const f = parse(from);
    const e = parse(buckets[6].from);
    return { title: `${f.getUTCMonth() + 1}月${f.getUTCDate()}日 - ${e.getUTCMonth() + 1}月${e.getUTCDate()}日`, buckets, canNext };
  }
  if (period === "month") {
    const first = new Date(Date.UTC(t.getUTCFullYear(), t.getUTCMonth() + offset, 1));
    const y = first.getUTCFullYear();
    const m = first.getUTCMonth() + 1;
    const last = new Date(Date.UTC(y, m, 0)).getUTCDate();
    const buckets = Array.from({ length: last }, (_, i) => {
      const d = `${y}-${pad(m)}-${pad(i + 1)}`;
      return { key: d, label: String(i + 1), from: d, to: d };
    });
    return { title: `${y}年${m}月`, buckets, canNext };
  }
  if (period === "year") {
    const y = t.getUTCFullYear() + offset;
    return { title: `${y}年`, buckets: Array.from({ length: 12 }, (_, i) => monthBucket(y, i + 1)), canNext };
  }
  const start = parse(firstDay && firstDay < today ? firstDay : today);
  const buckets: Bucket[] = [];
  for (let y = start.getUTCFullYear(), m = start.getUTCMonth() + 1; y < t.getUTCFullYear() || (y === t.getUTCFullYear() && m <= t.getUTCMonth() + 1); m === 12 ? (y++, (m = 1)) : m++) {
    buckets.push(monthBucket(y, m));
  }
  return { title: "すべて", buckets, canNext: false };
}

export function dayValue(item: HealthItem, day: HealthDay): number | null {
  switch (item) {
    case "sleep":
      return day.sleep ? day.sleep.asleep : null;
    case "steps":
      return day.q?.[Q.steps]?.sum ?? null;
    case "heartRate":
      return day.q?.[Q.heartRate]?.avg ?? null;
    case "activeEnergy":
      return day.q?.[Q.activeEnergy]?.sum ?? null;
    case "regularity":
      return null;
  }
}

export function average(values: (number | null)[]): number | null {
  const v = values.filter((x): x is number => x !== null);
  return v.length ? v.reduce((a, b) => a + b, 0) / v.length : null;
}

const inBucket = (days: HealthDay[], b: Bucket) => days.filter((d) => d.date >= b.from && d.date <= b.to);

export function series(item: HealthItem, days: HealthDay[], buckets: Bucket[]): (number | null)[] {
  return buckets.map((b) => average(inBucket(days, b).map((d) => dayValue(item, d))));
}

const minutesFrom = (date: string, at: string) => (Date.parse(`${at}Z`) - Date.parse(`${date}T00:00:00Z`)) / 60000;

export function sleepWindows(days: HealthDay[], buckets: Bucket[]): ({ bed: number; wake: number } | null)[] {
  return buckets.map((b) => {
    const ws = inBucket(days, b)
      .filter((d) => d.sleep?.start && d.sleep?.end)
      .map((d) => ({ bed: minutesFrom(d.date, d.sleep!.start!), wake: minutesFrom(d.date, d.sleep!.end!) }));
    if (!ws.length) return null;
    return { bed: average(ws.map((w) => w.bed))!, wake: average(ws.map((w) => w.wake))! };
  });
}

const clock = (m: number) => {
  const r = Math.round(m);
  const x = ((r % 1440) + 1440) % 1440;
  return `${Math.floor(x / 60)}:${pad(x % 60)}`;
};

export function formatWindow(w: { bed: number; wake: number }): string {
  return `${clock(w.bed)} - ${clock(w.wake)}`;
}

export function formatItem(item: HealthItem, v: number): string {
  switch (item) {
    case "sleep": {
      const m = Math.round(v);
      return `${Math.floor(m / 60)} 時間 ${m % 60} 分`;
    }
    case "steps":
      return `${Math.round(v).toLocaleString("en-US")} 歩`;
    case "heartRate":
      return `${Math.round(v)} 拍/分`;
    case "activeEnergy":
      return `${Math.round(v)} kcal`;
    case "regularity":
      return "";
  }
}
```

- [ ] **Step 4: Run the tests**

Run: `npm run test:web 2>&1 | tail -5`
Expected: all pass (the earlier 321 plus 6).

- [ ] **Step 5: Commit**

```bash
git add src/app/analysis.ts src/app/analysis.test.ts
git commit -m "feat: period buckets and health series for the analysis"
```

---

### Task 6: The iPhone screens (M-06 row, M-23, M-22 with 項目ごと), stories and docs

**Files:**
- Create: `src/views/mobile/MobileAnalysis.tsx`, `src/views/mobile/MobileAnalysis.stories.tsx`, `src/mock/health.ts`
- Modify: `src/views/mobile/MobileBrowse.tsx` (row), `src/app/MobileMain.tsx` (state, sheet), the M-06 story if it lists rows
- Modify: `docs/04-iphone.md`, `docs/internal/hand-checks.md`, `design/storyboard.md` (2a note)

**Interfaces:**
- Consumes: `api.healthStatus/healthRequest/healthRefresh/healthDays`, `onMetricsChanged` (Tasks 2, 4), `periodBuckets`, `series`, `sleepWindows`, `average`, `formatItem`, `formatWindow`, `HEALTH_ITEMS` (Task 5).
- Produces: `MobileAnalysis` props `{ open: boolean; status: HealthStatus | null; days: HealthDay[]; today: string; weekStart: "mon" | "sun"; onAllow(): void; onLater(): void; onClose(): void; initialPeriod?: AnalysisPeriod }`.

Behaviour (M-22, M-22b, M-23 of `design/opendesign/screens`):

- M-06: a 「分析」 row right under 「生産性」 (`SidebarItem mobile icon={ChartColumn}` from lucide; check the icon name exists in the installed lucide-react: `grep -o '"ChartColumn"' node_modules/lucide-react/dist/lucide-react.d.ts | head -1`, else use `BarChart3`).
- Opening the sheet: read `healthStatus()` and `healthDays()`. Status `shouldRequest` and the person has not pressed 「あとで」 in this sheet opening: show M-23. 「ヘルスケアを許可」 calls `healthRequest()` (the button shows 「許可を待っています…」 and is disabled until the call returns), then reads status and days again. 「あとで」 shows M-22. The Settings guidance box is always on M-23.
- On every return to the front while the sheet is open, and on `metrics-changed`: read status and days again.
- M-22: title 「分析」, right 「✓」 closes, no left button in 2a; `Segmented` 「週 / 月 / 年 / すべて」 (default 月); 「‹ title ›」 (right arrow disabled when `!canNext`); section 「項目ごと」 with one card per `HEALTH_ITEMS` entry: name, 「平均 …」 (or 「記録なし」 when the average is null), and a bar chart (SVG, one bar per bucket, no bar for `null`); 規則正しさ draws a vertical bar from bed to wake per bucket on a 22:00–9:00 scale.
- Status `unavailable` (no HealthKit): M-22 with every card 「記録なし」.

- [ ] **Step 1: Mock data** `src/mock/health.ts`: 16 invented days `2026-12-01`..`2026-12-16` with steps, heart rate (only on 10 days), active energy and sleep (start/end around midnight), exported as `HEALTH_DAYS` and `HEALTH_TODAY = "2026-12-16"`. Use the values of the design generator (`POINTS` / `SLEEP` / `STEPS` arrays in the design, converted to minutes and steps).

- [ ] **Step 2: Write `MobileAnalysis.tsx`** following `MobileProductivity.tsx` for the sheet (`BottomSheet fill size="large"`, `leading`/`trailing`, `roundButton` style, `Glass`), and `Segmented` from `src/components/Segmented`. Keep the chart drawing in a small `MiniBars` component in the same file (props: `values: (number | null)[]`, `max: number`, `color: string`, `width: number`, `height: number`), and `SleepBars` for 規則正しさ. All text and colours as in the designs.

- [ ] **Step 3: Stories** `MobileAnalysis.stories.tsx` under `title: "Views/Mobile/Analysis"` with stories named exactly `"M-22 分析"` (month, mock days), `"M-22b 分析 (項目ごと)"` (same, scrolled: wrap with a decorator that scrolls the sheet's body to the bottom on mount, or pass `initialPeriod="month"` and render only the 項目ごと section via a prop `initialScroll="items"`), `"M-23 ヘルスケアの許可"` (`status: "shouldRequest"`). Add the M-06 change to the existing M-06 story if it renders `MobileBrowse` (`grep -rn "M-06" src/stories src/views | head`).

- [ ] **Step 4: Wire `MobileMain.tsx`**: `analysisOpen` state; `onOpenAnalysis` on `MobileBrowse`; load status and days when it opens; subscribe `onMetricsChanged` and the app's resume hook the way `refreshProductivity` is wired (lines ~142-157); `onAllow` as described; `weekStart` from the settings already in `MobileMain`.

- [ ] **Step 5: Checks**

Run: `npx tsc --noEmit && npm run test:web 2>&1 | tail -3 && npm run build-storybook >/dev/null 2>&1 && npm run check:stories`
Expected: tsc clean; tests pass; `missing: none`.

Screenshot the three stories (headless Chrome against `storybook-static`, 390x844) and compare with `design/opendesign/screens/M-22.html`, `M-22b.html`, `M-23.html`: the same order, labels and colours.

- [ ] **Step 6: Docs**

- `docs/04-iphone.md`: a 「分析」 section: the row, the permission (and the Settings path), what is read (every readable item, as daily summaries in `_metrics/health.<端末ID>.jsonl`, shared with the other devices), when it is read (open, return, background delivery, 14 days), what 2a shows (項目ごと) and that 推移・影響・1 日の詳細 come later.
- `docs/internal/hand-checks.md`: rows P.13-P.17:
  - P.13 「分析」 row opens M-23 on first use; 「ヘルスケアを許可」 shows the sheet or, if not, allowing in Settings then returning reads the data.
  - P.14 項目ごと shows 睡眠, 規則正しさ, 歩数, アクティブエネルギー for the month; 心拍数 shows 「記録なし」 without a Watch.
  - P.15 The Files app shows `_metrics/health.<端末ID>.jsonl` with one line per day; returning to the front twice within 10 minutes does not change the file.
  - P.16 After a sync, the Mac's data folder has the same `_metrics` file.
  - P.17 An older app version on another device keeps syncing without errors.
- `design/storyboard.md`: in the 分析 section, one line: 「計画 2a では M-22 の 推移・影響 と 「項目」 ボタンを出さない (2b で足す)」.

Run: `npm run test:docs`
Expected: pass.

- [ ] **Step 7: Commit**

```bash
git add src docs design
git commit -m "feat(ios): analysis row, health permission and per-item charts"
```

- [ ] **Step 8: Device build** (after the final review): `scripts/ios-build.sh device`, install with `xcrun devicectl device install app --device <UDID> <app>`; the owner runs P.13-P.15.

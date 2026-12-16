//! Daily health summaries (spec 生産性 §1.2): `_metrics/health.<device>.jsonl`, one JSON object per
//! line and per day. Only the device itself writes its file; a sync conflict merges two copies by
//! `id` (`<date>@<readAt>`), so a day can appear twice and the newest `readAt` wins on reading.
//! Writing compacts the file to one line per day and leaves it untouched when no day changed, so
//! re-reading 14 days on every return to the front does not upload anything.

use std::collections::BTreeMap;

use chrono::{NaiveDate, NaiveDateTime, NaiveTime};
use serde::{Deserialize, Serialize};

use crate::error::AppResult;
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
    paths
        .metrics_dir()
        .join(format!("{HEALTH_PREFIX}{device}.jsonl"))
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
        let keep_old = by_date
            .get(&day.date)
            .is_some_and(|old| old.same_values(day));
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
    std::fs::rename(&tmp, &path)?;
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
            Quantity {
                unit: "count".into(),
                sum: Some(steps),
                avg: None,
                min: None,
                max: None,
            },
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
        let p = Paths {
            data_dir: dir.path().to_path_buf(),
        };
        (dir, p)
    }
    fn file(p: &Paths) -> std::path::PathBuf {
        p.metrics_dir().join("health.dev-a.jsonl")
    }

    #[test]
    fn days_are_written_one_line_each_and_read_back() {
        let (_g, p) = paths();
        let days = [
            day("2026-12-14", "2026-12-16T08:00:00", 5000.0),
            day("2026-12-15", "2026-12-16T08:00:00", 7000.0),
        ];
        assert!(write_health(&p, "dev-a", &days).unwrap());
        let text = std::fs::read_to_string(file(&p)).unwrap();
        assert_eq!(text.lines().count(), 2);
        assert!(
            text.lines()
                .next()
                .unwrap()
                .starts_with(r#"{"id":"2026-12-14@2026-12-16T08:00:00","#)
        );
        assert_eq!(read_health(&p).unwrap(), days.to_vec());
    }

    #[test]
    fn an_unchanged_day_keeps_its_line_and_the_file_is_not_written() {
        let (_g, p) = paths();
        write_health(
            &p,
            "dev-a",
            &[day("2026-12-15", "2026-12-16T08:00:00", 7000.0)],
        )
        .unwrap();
        let before = std::fs::read_to_string(file(&p)).unwrap();
        // Same values read again later: nothing changes on disk.
        assert!(
            !write_health(
                &p,
                "dev-a",
                &[day("2026-12-15", "2026-12-16T09:00:00", 7000.0)]
            )
            .unwrap()
        );
        assert_eq!(std::fs::read_to_string(file(&p)).unwrap(), before);
        // A new value replaces the day's line.
        assert!(
            write_health(
                &p,
                "dev-a",
                &[day("2026-12-15", "2026-12-16T10:00:00", 7500.0)]
            )
            .unwrap()
        );
        let got = read_health(&p).unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(
            got[0].q["HKQuantityTypeIdentifierStepCount"].sum,
            Some(7500.0)
        );
        assert_eq!(
            std::fs::read_to_string(file(&p)).unwrap().lines().count(),
            1
        );
    }

    #[test]
    fn days_outside_the_reading_are_kept() {
        let (_g, p) = paths();
        write_health(
            &p,
            "dev-a",
            &[day("2026-11-01", "2026-11-02T08:00:00", 3000.0)],
        )
        .unwrap();
        write_health(
            &p,
            "dev-a",
            &[day("2026-12-15", "2026-12-16T08:00:00", 7000.0)],
        )
        .unwrap();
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
        write_health(
            &p,
            "dev-a",
            &[day("2026-12-14", "2026-12-16T09:00:00", 3.0)],
        )
        .unwrap();
        assert_eq!(
            std::fs::read_to_string(file(&p)).unwrap().lines().count(),
            2
        );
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
        let s = |stage, a: &str, b: &str| SleepSample {
            stage,
            start: t(a),
            end: t(b),
        };
        let nights = assign_sleep(&[
            s(
                SleepStage::InBed,
                "2026-12-14T23:30:00",
                "2026-12-15T07:10:00",
            ),
            s(
                SleepStage::Core,
                "2026-12-14T23:50:00",
                "2026-12-15T02:00:00",
            ),
            s(
                SleepStage::Deep,
                "2026-12-15T02:00:00",
                "2026-12-15T03:00:00",
            ),
            s(
                SleepStage::Awake,
                "2026-12-15T03:00:00",
                "2026-12-15T03:10:00",
            ),
            s(
                SleepStage::Rem,
                "2026-12-15T03:10:00",
                "2026-12-15T07:00:00",
            ),
            // An afternoon nap: counted on its day, but not as bedtime or wake time.
            s(
                SleepStage::Asleep,
                "2026-12-15T14:00:00",
                "2026-12-15T14:30:00",
            ),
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

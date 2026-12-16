//! Health (spec 生産性 §1.2): the iPhone reads HealthKit into `_metrics/health.<device>.jsonl`;
//! every platform reads the days back for the analysis.
//! Reads on launch (when asked before), on return to the front and on background delivery, at
//! most once per `MIN_GAP` unless forced.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use chrono::{NaiveDate, NaiveDateTime};
use serde::Deserialize;
use tauri::{AppHandle, State};

use super::{AppState, with_store};
use crate::error::AppResult;
use crate::store::metrics::{self, Category, HealthDay, Mind, Quantity, SleepSample, Workout};

/// The shortest time between two reads that nobody forced.
pub const MIN_GAP: Duration = Duration::from_secs(600);
/// How many days (today included) each read covers.
#[cfg_attr(not(mobile), allow(dead_code))]
const DAYS: u32 = 14;

/// One day as the Swift reader sends it (sleep comes separately as intervals).
#[derive(Debug, Deserialize)]
pub struct RawDay {
    pub date: NaiveDate,
    #[serde(default)]
    pub q: BTreeMap<String, Quantity>,
    #[serde(default)]
    pub c: BTreeMap<String, Category>,
    #[serde(default)]
    pub workouts: BTreeMap<String, Workout>,
    #[serde(default)]
    pub mind: Option<Mind>,
}

/// What `healthRead` of the iOS plugin returns.
#[derive(Debug, Deserialize)]
pub struct HealthReading {
    #[serde(default)]
    pub days: Vec<RawDay>,
    #[serde(default)]
    pub sleep: Vec<SleepSample>,
}

/// Whether a read may start: never two at once, and at most one unforced read per `MIN_GAP`.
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

    /// A read is going on now.
    pub fn running(&self) -> bool {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).0
    }

    /// The read that `begin` let through has ended.
    pub fn end(&self, now: Instant) {
        let mut g = self.0.lock().unwrap_or_else(|e| e.into_inner());
        *g = (false, Some(now));
    }
}

/// The reading as the days of the file: sleep joined into its wake day (a day with only sleep gets
/// its own entry), sorted by date. Days before `first` (the first day asked for) are left out: the
/// sleep query reaches one day further back, and that day would come back with only part of a
/// night and none of its other values, replacing what the file holds.
pub fn build_days(
    reading: HealthReading,
    device: &str,
    read_at: NaiveDateTime,
    first: NaiveDate,
) -> Vec<HealthDay> {
    let mut nights = metrics::assign_sleep(&reading.sleep);
    nights.retain(|date, _| *date >= first);
    let mut days: Vec<HealthDay> = reading
        .days
        .into_iter()
        .filter(|d| d.date >= first)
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
            q: BTreeMap::new(),
            c: BTreeMap::new(),
            sleep: Some(sleep),
            workouts: BTreeMap::new(),
            mind: None,
        });
    }
    days.sort_by_key(|d| d.date);
    days
}

#[cfg(mobile)]
mod ios {
    use std::time::Instant;

    use chrono::Timelike;
    use tauri::{AppHandle, Emitter, Manager};
    use tauri_plugin_powertodo_ios::{HealthStatus, PowerToDoIosExt};

    use super::{AppState, DAYS, HealthReading, build_days, with_store};
    use crate::error::{AppError, AppResult};
    use crate::store::metrics;
    use crate::sync::SyncReason;

    static THROTTLE: std::sync::LazyLock<super::Throttle> =
        std::sync::LazyLock::new(super::Throttle::default);

    fn failed(e: impl std::fmt::Display) -> AppError {
        AppError::Io {
            message: e.to_string(),
        }
    }

    pub fn status(app: &AppHandle) -> AppResult<&'static str> {
        Ok(match app.powertodo_ios().health_status().map_err(failed)? {
            HealthStatus::Unavailable => "unavailable",
            HealthStatus::ShouldRequest => "shouldRequest",
            HealthStatus::Unnecessary => "unnecessary",
        })
    }

    pub fn request(app: &AppHandle) -> AppResult<()> {
        app.powertodo_ios().health_request().map_err(failed)
    }

    /// Reads 14 days and writes them; asks for a sync and tells the screens when the file changed.
    /// Blocking: call it off the main thread.
    pub fn refresh_now(app: &AppHandle) -> AppResult<bool> {
        let raw = app.powertodo_ios().health_read(DAYS).map_err(failed)?;
        let reading: HealthReading = serde_json::from_value(raw).map_err(failed)?;
        let state = app.state::<AppState>();
        let Some(device) = state.lock_settings().device_id.clone() else {
            return Ok(false);
        };
        let read_at = chrono::Local::now()
            .naive_local()
            .with_nanosecond(0)
            .unwrap_or_default();
        let first = read_at.date() - chrono::Days::new(u64::from(DAYS) - 1);
        let days = build_days(reading, &device, read_at, first);
        let changed = with_store(&state, |s| metrics::write_health(s.paths(), &device, &days))?;
        if changed {
            state.sync.request(SyncReason::AfterSave);
            let file = format!("health.{device}.jsonl");
            let _ = app.emit("metrics-changed", serde_json::json!({ "files": [file] }));
        }
        Ok(changed)
    }

    pub fn refresh_in_background(app: &AppHandle, force: bool) {
        let handle = app.clone();
        tauri::async_runtime::spawn_blocking(move || {
            if THROTTLE.begin(Instant::now(), force) {
                if let Err(e) = refresh_now(&handle) {
                    eprintln!("health read: {e}");
                }
                THROTTLE.end(Instant::now());
            } else if THROTTLE.running() {
                // The read going on tells HealthKit when it ends.
                return;
            }
            // A background delivery waits for this (or for its timeout) before iOS may suspend.
            let _ = handle.powertodo_ios().health_read_done();
        });
    }

    pub fn start_observer(app: &AppHandle) {
        use std::sync::atomic::{AtomicBool, Ordering};
        static STARTED: AtomicBool = AtomicBool::new(false);
        if STARTED.swap(true, Ordering::SeqCst) {
            return;
        }
        let handle = app.clone();
        if let Err(e) = app
            .powertodo_ios()
            .on_health_change(move || refresh_in_background(&handle, false))
        {
            eprintln!("health observer: {e}");
        }
    }
}

/// Throttled background read (launch, return to the front, background delivery). Off iOS: nothing.
pub fn refresh_in_background(app: &AppHandle, force: bool) {
    #[cfg(mobile)]
    ios::refresh_in_background(app, force);
    #[cfg(not(mobile))]
    let _ = (app, force);
}

/// At launch: when the person was asked before, start observing and read.
pub fn on_launch(app: &AppHandle) {
    #[cfg(mobile)]
    {
        let handle = app.clone();
        tauri::async_runtime::spawn_blocking(move || {
            if matches!(ios::status(&handle), Ok("unnecessary")) {
                ios::start_observer(&handle);
                ios::refresh_in_background(&handle, true);
            }
        });
    }
    #[cfg(not(mobile))]
    let _ = app;
}

/// `unavailable`, `shouldRequest` or `unnecessary` (desktop: always `unavailable`).
#[tauri::command]
pub async fn health_status(app: AppHandle) -> AppResult<String> {
    #[cfg(mobile)]
    {
        let s = tauri::async_runtime::spawn_blocking(move || ios::status(&app))
            .await
            .map_err(|e| crate::error::AppError::Io {
                message: e.to_string(),
            })??;
        Ok(s.to_string())
    }
    #[cfg(not(mobile))]
    {
        let _ = app;
        Ok("unavailable".to_string())
    }
}

/// Asks HealthKit for reading (returns when it answers), then observes and reads.
#[tauri::command]
pub async fn health_request(app: AppHandle) -> AppResult<()> {
    #[cfg(mobile)]
    {
        let handle = app.clone();
        tauri::async_runtime::spawn_blocking(move || ios::request(&handle))
            .await
            .map_err(|e| crate::error::AppError::Io {
                message: e.to_string(),
            })??;
        ios::start_observer(&app);
        ios::refresh_in_background(&app, true);
    }
    #[cfg(not(mobile))]
    let _ = app;
    Ok(())
}

/// Reads 14 days now and starts observing (allowed in Settings since launch: nothing else
/// starts it). `true` when the file changed (desktop: always `false`).
#[tauri::command]
pub async fn health_refresh(app: AppHandle) -> AppResult<bool> {
    #[cfg(mobile)]
    {
        ios::start_observer(&app);
        tauri::async_runtime::spawn_blocking(move || ios::refresh_now(&app))
            .await
            .map_err(|e| crate::error::AppError::Io {
                message: e.to_string(),
            })?
    }
    #[cfg(not(mobile))]
    {
        let _ = app;
        Ok(false)
    }
}

/// Every device's health days in the data folder (one per date, the newest reading).
#[tauri::command]
pub async fn health_days(state: State<'_, AppState>) -> AppResult<Vec<HealthDay>> {
    with_store(state.inner(), |s| metrics::read_health(s.paths()))
}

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
        let days = build_days(reading, "dev-a", at, NaiveDate::from_ymd_opt(2026, 12, 3).unwrap());
        assert_eq!(days.len(), 2);
        assert_eq!(days[0].date.to_string(), "2026-12-15");
        assert_eq!(days[0].sleep.as_ref().unwrap().asleep, 420.0);
        assert_eq!(days[0].q["HKQuantityTypeIdentifierStepCount"].sum, Some(7000.0));
        assert_eq!(days[1].date.to_string(), "2026-12-16");
        assert!(days[1].q.is_empty());
        assert!(days.iter().all(|d| d.device == "dev-a" && d.read_at == at));
    }

    #[test]
    fn a_day_before_the_reading_is_never_written() {
        // The night that ends on the day before the first day asked for comes back partly: it
        // must not replace that day's stored values.
        let json = r#"{"days":[{"date":"2026-12-03","q":{}}],
          "sleep":[{"stage":"core","start":"2026-12-02T04:00:00","end":"2026-12-02T06:00:00"},
                   {"stage":"core","start":"2026-12-02T23:00:00","end":"2026-12-03T06:00:00"}]}"#;
        let reading: HealthReading = serde_json::from_str(json).unwrap();
        let at = NaiveDateTime::parse_from_str("2026-12-16T08:00:00", "%Y-%m-%dT%H:%M:%S").unwrap();
        let days = build_days(reading, "dev-a", at, NaiveDate::from_ymd_opt(2026, 12, 3).unwrap());
        assert_eq!(days.iter().map(|d| d.date.to_string()).collect::<Vec<_>>(), ["2026-12-03"]);
    }

    #[test]
    fn the_throttle_lets_one_read_through_per_gap() {
        let t = Throttle::default();
        let t0 = std::time::Instant::now();
        assert!(t.begin(t0, false));
        assert!(!t.begin(t0, true), "never two at once");
        assert!(t.running());
        t.end(t0);
        assert!(!t.begin(t0 + std::time::Duration::from_secs(60), false));
        assert!(t.begin(t0 + std::time::Duration::from_secs(60), true), "forced");
        t.end(t0 + std::time::Duration::from_secs(60));
        assert!(t.begin(t0 + MIN_GAP + std::time::Duration::from_secs(61), false));
    }
}

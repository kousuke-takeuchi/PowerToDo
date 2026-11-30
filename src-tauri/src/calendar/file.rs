//! `<app_data_dir>/calendar.json`: per device, never synced. The accounts that are logged in (their tokens are in
//! the keychain) and the last fetch of each calendar.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

use super::model::CalEvent;
use crate::error::AppResult;
use crate::store::paths::write_atomic;

pub const FILE: &str = "calendar.json";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CalendarFile {
    /// E-mail addresses of the logged-in accounts, in the order they were added.
    #[serde(default)]
    pub accounts: Vec<String>,
    /// Keyed by `range_key(account, calendar, from, to)`: one entry per range asked (the list's days and each month
    /// the calendar tab showed), so one range never answers for another.
    #[serde(default)]
    pub cache: BTreeMap<String, CacheEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CacheEntry {
    /// Unix seconds of the fetch.
    pub fetched_at: i64,
    pub events: Vec<CalEvent>,
}

/// How many fetched ranges a calendar keeps (the latest fetches); older ones are dropped on `put`.
pub const MAX_RANGES_PER_CALENDAR: usize = 6;

/// The prefix of every cache key of one calendar of one account.
fn calendar_prefix(account: &str, calendar_id: &str) -> String {
    format!("{account}|{calendar_id}|")
}

/// The cache key of the version before ranges (`account|calendar`), never read again.
fn legacy_key(account: &str, calendar_id: &str) -> String {
    format!("{account}|{calendar_id}")
}

/// The cache key of one range (`from` and `to` inclusive, `YYYY-MM-DD`) of one calendar of one account.
pub fn range_key(account: &str, calendar_id: &str, from: NaiveDate, to: NaiveDate) -> String {
    format!(
        "{}{}|{}",
        calendar_prefix(account, calendar_id),
        from.format("%Y-%m-%d"),
        to.format("%Y-%m-%d")
    )
}

pub fn path(app_data_dir: &Path) -> PathBuf {
    app_data_dir.join(FILE)
}

impl CalendarFile {
    /// A missing or unreadable file is an empty one (the accounts are asked for again; nothing is lost but the cache).
    pub fn load(app_data_dir: &Path) -> Self {
        std::fs::read(path(app_data_dir))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, app_data_dir: &Path) -> AppResult<()> {
        write_atomic(
            &path(app_data_dir),
            &serde_json::to_vec_pretty(self).unwrap_or_default(),
        )
    }

    pub fn add_account(&mut self, email: &str) {
        if !self.accounts.iter().any(|a| a == email) {
            self.accounts.push(email.to_string());
        }
    }

    /// Drops the account and everything fetched through it.
    pub fn remove_account(&mut self, email: &str) {
        self.accounts.retain(|a| a != email);
        let prefix = format!("{email}|");
        self.cache.retain(|k, _| !k.starts_with(&prefix));
    }

    pub fn put(
        &mut self,
        account: &str,
        calendar_id: &str,
        from: NaiveDate,
        to: NaiveDate,
        now: i64,
        events: Vec<CalEvent>,
    ) {
        self.cache.insert(
            range_key(account, calendar_id, from, to),
            CacheEntry {
                fetched_at: now,
                events,
            },
        );
        self.prune(account, calendar_id);
    }

    /// Drops the legacy key of the calendar and keeps only its newest `MAX_RANGES_PER_CALENDAR` ranges.
    pub fn prune(&mut self, account: &str, calendar_id: &str) {
        self.cache.remove(&legacy_key(account, calendar_id));
        let prefix = calendar_prefix(account, calendar_id);
        let mut mine: Vec<(i64, String)> = self
            .cache
            .iter()
            .filter(|(k, _)| k.starts_with(&prefix))
            .map(|(k, e)| (e.fetched_at, k.clone()))
            .collect();
        if mine.len() > MAX_RANGES_PER_CALENDAR {
            mine.sort();
            for (_, k) in &mine[..mine.len() - MAX_RANGES_PER_CALENDAR] {
                self.cache.remove(k);
            }
        }
    }

    /// Merges the cache of a fetch into this (freshly read) file and prunes each calendar that was fetched.
    pub fn merge_fetched(&mut self, from: &CalendarFile, fetched: &[(String, String)]) {
        self.cache
            .extend(from.cache.iter().map(|(k, v)| (k.clone(), v.clone())));
        for (account, calendar_id) in fetched {
            self.prune(account, calendar_id);
        }
    }

    pub fn get(
        &self,
        account: &str,
        calendar_id: &str,
        from: NaiveDate,
        to: NaiveDate,
    ) -> Option<&CacheEntry> {
        self.cache.get(&range_key(account, calendar_id, from, to))
    }
}

/// Fetched less than this ago: not fetched again (spec 2026-11-27 §3).
pub const FRESH_SECONDS: i64 = 300;

pub fn is_fresh(entry: Option<&CacheEntry>, now: i64) -> bool {
    entry.is_some_and(|e| now - e.fetched_at < FRESH_SECONDS && now >= e.fetched_at)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    #[test]
    fn accounts_are_unique_and_removing_one_drops_its_cache() {
        let mut f = CalendarFile::default();
        f.add_account("a@x.com");
        f.add_account("a@x.com");
        f.add_account("b@x.com");
        assert_eq!(f.accounts, ["a@x.com", "b@x.com"]);
        let (from, to) = (d("2026-11-30"), d("2027-03-01"));
        f.put("a@x.com", "primary", from, to, 10, vec![]);
        f.put("b@x.com", "primary", from, to, 10, vec![]);
        f.remove_account("a@x.com");
        assert_eq!(f.accounts, ["b@x.com"]);
        assert!(
            f.get("a@x.com", "primary", from, to).is_none()
                && f.get("b@x.com", "primary", from, to).is_some()
        );
    }

    #[test]
    fn the_file_round_trips_and_an_unreadable_one_is_empty() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(CalendarFile::load(dir.path()), CalendarFile::default());
        let mut f = CalendarFile::default();
        f.add_account("a@x.com");
        f.put("a@x.com", "c", d("2026-11-30"), d("2026-12-31"), 5, vec![]);
        f.save(dir.path()).unwrap();
        assert_eq!(CalendarFile::load(dir.path()), f);
        std::fs::write(path(dir.path()), b"not json").unwrap();
        assert_eq!(CalendarFile::load(dir.path()), CalendarFile::default());
    }

    #[test]
    fn each_range_has_its_own_entry() {
        let mut f = CalendarFile::default();
        let ev = |id: &str| CalEvent {
            id: id.into(),
            title: id.into(),
            date: d("2026-10-05"),
            start_time: None,
            end_time: None,
            all_day: true,
            location: None,
            end_date: None,
            description: None,
            link: None,
            meet: None,
        };
        f.put(
            "a@x.com",
            "c",
            d("2026-11-30"),
            d("2027-03-01"),
            100,
            vec![ev("list")],
        );
        f.put(
            "a@x.com",
            "c",
            d("2026-09-28"),
            d("2026-11-08"),
            120,
            vec![ev("month")],
        );
        assert_eq!(
            f.get("a@x.com", "c", d("2026-11-30"), d("2027-03-01"))
                .unwrap()
                .events[0]
                .id,
            "list"
        );
        assert_eq!(
            f.get("a@x.com", "c", d("2026-09-28"), d("2026-11-08"))
                .unwrap()
                .events[0]
                .id,
            "month"
        );
        assert!(
            f.get("a@x.com", "c", d("2026-09-28"), d("2026-11-07"))
                .is_none()
        );
    }

    #[test]
    fn a_calendar_keeps_its_six_latest_ranges_and_drops_the_old_key() {
        let mut f = CalendarFile::default();
        f.cache.insert(
            "a@x.com|c".into(),
            CacheEntry {
                fetched_at: 1,
                events: vec![],
            },
        );
        for i in 0..8 {
            let from = d("2026-01-01") + chrono::Duration::days(i * 40);
            f.put(
                "a@x.com",
                "c",
                from,
                from + chrono::Duration::days(41),
                100 + i,
                vec![],
            );
        }
        f.put(
            "a@x.com",
            "other",
            d("2026-01-01"),
            d("2026-02-11"),
            1,
            vec![],
        );
        let mine: Vec<_> = f
            .cache
            .keys()
            .filter(|k| k.starts_with("a@x.com|c|"))
            .collect();
        assert_eq!(mine.len(), 6);
        assert!(
            !f.cache.contains_key("a@x.com|c"),
            "the key of the earlier version is dropped"
        );
        assert!(
            f.get("a@x.com", "c", d("2026-01-01"), d("2026-02-11"))
                .is_none(),
            "the oldest fetches went"
        );
        assert!(
            f.get("a@x.com", "other", d("2026-01-01"), d("2026-02-11"))
                .is_some(),
            "another calendar is not counted"
        );
    }

    #[test]
    fn merging_a_fetch_prunes_what_is_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let mut disk = CalendarFile::default();
        disk.cache.insert(
            "a@x.com|c".into(),
            CacheEntry {
                fetched_at: 1,
                events: vec![],
            },
        );
        for i in 0..8 {
            let from = d("2026-01-01") + chrono::Duration::days(i * 40);
            disk.cache.insert(
                range_key("a@x.com", "c", from, from + chrono::Duration::days(41)),
                CacheEntry {
                    fetched_at: 100 + i,
                    events: vec![],
                },
            );
        }
        disk.save(dir.path()).unwrap();
        let mut fetched = CalendarFile::load(dir.path());
        fetched.put(
            "a@x.com",
            "c",
            d("2027-01-01"),
            d("2027-02-11"),
            200,
            vec![],
        );
        let mut again = CalendarFile::load(dir.path());
        again.merge_fetched(&fetched, &[("a@x.com".into(), "c".into())]);
        again.save(dir.path()).unwrap();
        let loaded = CalendarFile::load(dir.path());
        let mine = loaded
            .cache
            .keys()
            .filter(|k| k.starts_with("a@x.com|c|"))
            .count();
        assert_eq!(mine, 6);
        assert!(!loaded.cache.contains_key("a@x.com|c"));
        assert!(
            loaded
                .get("a@x.com", "c", d("2027-01-01"), d("2027-02-11"))
                .is_some()
        );
    }

    #[test]
    fn a_fetch_is_fresh_for_five_minutes() {
        let e = CacheEntry {
            fetched_at: 1000,
            events: vec![],
        };
        assert!(is_fresh(Some(&e), 1299));
        assert!(!is_fresh(Some(&e), 1300));
        assert!(!is_fresh(None, 1000));
        assert!(
            !is_fresh(Some(&e), 999),
            "a clock that went back is not fresh"
        );
    }
}

//! Karma points, goals, streaks and levels, computed from the completion log every time
//! (never stored). Pure: no file access, no clock.

use std::collections::{BTreeMap, HashSet};

use chrono::{Datelike, Duration, NaiveDate, NaiveDateTime, NaiveTime};
use serde::Serialize;

use crate::store::activity::{Entry, Op};
use crate::store::common_book::ProductivitySettings;

pub const LEVELS: [(u32, &str); 8] = [
    (0, "初心者"),
    (500, "新米"),
    (2500, "中級者"),
    (5000, "プロフェッショナル"),
    (7500, "エキスパート"),
    (10000, "マスター"),
    (20000, "グランド マスター"),
    (50000, "達人"),
];
pub const DAY_BONUS: i64 = 5;
pub const WEEK_BONUS: i64 = 20;
pub const PENALTY: i64 = 30;

/// The parts of a completion's points: 1, weight (unset = 1), 1 when on time, one per 30
/// minutes of estimate (at most 4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Parts {
    pub base: i64,
    pub weight: i64,
    pub on_time: i64,
    pub estimate: i64,
}

impl Parts {
    pub fn total(&self) -> i64 {
        self.base + self.weight + self.on_time + self.estimate
    }
}

pub fn parts_for(e: &Entry) -> Parts {
    Parts {
        base: 1,
        weight: i64::from(e.weight.unwrap_or(1)),
        on_time: i64::from(e.on_time.unwrap_or(false)),
        estimate: i64::from((e.estimate.unwrap_or(0) / 30).min(4)),
    }
}

/// 1 + weight (unset = 1) + 1 when on time + one per 30 minutes of estimate (at most 4).
pub fn points_for(e: &Entry) -> i64 {
    parts_for(e).total()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ItemKind {
    Task,
    DayGoal,
    WeekGoal,
    Penalty,
    /// What the floor at 0 kept: the change minus the sum of the other items.
    Floor,
}

/// One line of a day's breakdown. `title` is for tasks only. `parts` is `Some` for a task on
/// a working day, `None` for a task on a day off (0 points) and for every other kind.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub kind: ItemKind,
    pub points: i64,
    pub title: Option<String>,
    pub parts: Option<Parts>,
}

impl Item {
    fn line(kind: ItemKind, points: i64) -> Self {
        Item {
            kind,
            points,
            title: None,
            parts: None,
        }
    }
}

/// A day whose points changed: points at the end of the day, the change, and its items
/// (they add up to `change`).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Update {
    pub date: NaiveDate,
    pub points: i64,
    pub change: i64,
    pub items: Vec<Item>,
}

/// `best_from`/`best_to` are days for the daily streak and week start dates for the weekly one.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Streak {
    pub current: u32,
    pub best: u32,
    pub best_from: Option<NaiveDate>,
    pub best_to: Option<NaiveDate>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Bar {
    pub start: NaiveDate,
    pub total: u32,
    pub by_project: Vec<(String, u32)>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Karma {
    pub points: i64,
    pub level: u8,
    pub level_name: String,
    pub next_name: Option<String>,
    pub to_next: Option<i64>,
    /// End-of-day points, last 7 days, oldest first.
    pub trend: Vec<(NaiveDate, i64)>,
    /// Newest first, last 14 days with a change.
    pub updates: Vec<Update>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub since: Option<NaiveDate>,
    pub total_done: u32,
    pub today: u32,
    pub week: u32,
    pub daily_streak: Streak,
    pub weekly_streak: Streak,
    /// Newest first (Todoist order), one per day.
    pub last7: Vec<Bar>,
    /// Newest first, one per week.
    pub last4: Vec<Bar>,
    /// `None` when karma is off.
    pub karma: Option<Karma>,
}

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
        .map(|e| DoneItem {
            title: e.title.clone(),
            project: e.project.clone(),
            at: e.at,
        })
        .collect();
    out.sort_by_key(|i| i.at);
    out
}

/// The change of the karma total on `date` (the summary as it stood at the end of that day).
pub fn day_change(
    entries: &[Entry],
    s: &ProductivitySettings,
    week_start: &str,
    date: NaiveDate,
) -> Option<i64> {
    let k = summarize(entries, s, week_start, date).karma?;
    let n = k.trend.len();
    let today = k.trend.get(n.checked_sub(1)?)?.1;
    let before = n
        .checked_sub(2)
        .and_then(|i| k.trend.get(i))
        .map_or(0, |x| x.1);
    Some(today - before)
}

/// `done` lines not cancelled by an `undo` whose `of` is their id.
fn effective_done(entries: &[Entry]) -> Vec<&Entry> {
    // A device that upgrades later imports completions another device already logged with a
    // random id: an import line is dropped when a normal line has the same task and minute.
    fn key(e: &Entry) -> (Option<&str>, Option<u32>, String) {
        (
            e.project.as_deref(),
            e.no,
            e.at.format("%Y-%m-%dT%H:%M").to_string(),
        )
    }
    let is_import = |e: &Entry| e.id.starts_with("import-");
    // Every normal `done` hides its twin, undone or not.
    let normal: HashSet<(Option<&str>, Option<u32>, String)> = entries
        .iter()
        .filter(|e| e.op == Op::Done && !is_import(e))
        .map(|e| key(e))
        .collect();
    let mut undone: HashSet<&str> = HashSet::new();
    for u in entries.iter().filter(|e| e.op == Op::Undo) {
        if let Some(of) = u.of.as_deref() {
            undone.insert(of);
        }
    }
    // Undoing a hidden import twin cancels the normal line of the pair too.
    let cancelled_pairs: HashSet<(Option<&str>, Option<u32>, String)> = entries
        .iter()
        .filter(|e| e.op == Op::Done && is_import(e) && undone.contains(e.id.as_str()))
        .map(|e| key(e))
        .filter(|k| normal.contains(k))
        .collect();
    entries
        .iter()
        .filter(|e| e.op == Op::Done && !undone.contains(e.id.as_str()))
        .filter(|e| {
            if is_import(e) {
                !normal.contains(&key(e))
            } else {
                !cancelled_pairs.contains(&key(e))
            }
        })
        .collect()
}

/// Per day: is vacation on at the end of that day (the latest vacation line wins).
fn vacation_days(entries: &[Entry], dates: &[NaiveDate]) -> Vec<bool> {
    let mut lines: Vec<&Entry> = entries.iter().filter(|e| e.op == Op::Vacation).collect();
    lines.sort_by_key(|e| e.at);
    let mut next = 0;
    let mut on = false;
    dates
        .iter()
        .map(|d| {
            let end = (*d + Duration::days(1)).and_time(NaiveTime::MIN);
            while next < lines.len() && lines[next].at < end {
                on = lines[next].on.unwrap_or(false);
                next += 1;
            }
            on
        })
        .collect()
}

fn week_start_of(d: NaiveDate, week_start: &str) -> NaiveDate {
    let back = if week_start == "sun" {
        d.weekday().num_days_from_sunday()
    } else {
        d.weekday().num_days_from_monday()
    };
    d - Duration::days(i64::from(back))
}

#[derive(Default)]
struct Run {
    current: u32,
    best: u32,
    run_from: Option<NaiveDate>,
    best_from: Option<NaiveDate>,
    best_to: Option<NaiveDate>,
}

impl Run {
    fn hit(&mut self, d: NaiveDate) {
        if self.current == 0 {
            self.run_from = Some(d);
        }
        self.current += 1;
        if self.current > self.best {
            self.best = self.current;
            self.best_from = self.run_from;
            self.best_to = Some(d);
        }
    }

    fn miss(&mut self) {
        self.current = 0;
    }

    fn finish(self) -> Streak {
        Streak {
            current: self.current,
            best: self.best,
            best_from: self.best_from,
            best_to: self.best_to,
        }
    }
}

fn goal_met(count: u32, goal: u32) -> bool {
    goal == 0 || count >= goal
}

/// One pass over the history: a run ends only at a missed, counted day. Days off, vacation
/// days and today (while not met) are neutral; with karma off every missed day is neutral.
fn daily_streak(
    dates: &[NaiveDate],
    counts: &[u32],
    off: &[bool],
    vacation: &[bool],
    s: &ProductivitySettings,
    today: NaiveDate,
) -> Streak {
    let mut run = Run::default();
    for (i, d) in dates.iter().enumerate() {
        if off[i] || vacation[i] {
            continue;
        }
        if goal_met(counts[i], s.daily_goal) {
            run.hit(*d);
        } else if *d != today && s.karma {
            run.miss();
        }
    }
    run.finish()
}

/// `weeks`: (start, count, any vacation day). The current week is neutral while not met.
fn weekly_streak(
    weeks: &[(NaiveDate, u32, bool)],
    s: &ProductivitySettings,
    current_week: NaiveDate,
) -> Streak {
    let mut run = Run::default();
    for (start, count, vacation) in weeks {
        if *vacation {
            continue;
        }
        if goal_met(*count, s.weekly_goal) {
            run.hit(*start);
        } else if *start != current_week && s.karma {
            run.miss();
        }
    }
    run.finish()
}

/// (level 1..=8, name, next level name and the points still needed).
fn level_of(points: i64) -> (u8, &'static str, Option<(&'static str, i64)>) {
    let idx = LEVELS
        .iter()
        .rposition(|(from, _)| i64::from(*from) <= points)
        .unwrap_or(0);
    let next = LEVELS
        .get(idx + 1)
        .map(|(from, name)| (*name, i64::from(*from) - points));
    (idx as u8 + 1, LEVELS[idx].1, next)
}

/// Biggest project first, ties by name.
fn bar(start: NaiveDate, days: &[&BTreeMap<String, u32>]) -> Bar {
    let mut merged: BTreeMap<String, u32> = BTreeMap::new();
    for m in days {
        for (p, n) in *m {
            *merged.entry(p.clone()).or_default() += n;
        }
    }
    let mut by_project: Vec<(String, u32)> = merged.into_iter().collect();
    by_project.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    Bar {
        start,
        total: by_project.iter().map(|(_, n)| n).sum(),
        by_project,
    }
}

pub fn summarize(
    entries: &[Entry],
    s: &ProductivitySettings,
    week_start: &str,
    today: NaiveDate,
) -> Summary {
    let done = effective_done(entries);
    let start = entries
        .iter()
        .map(|e| e.at.date())
        .chain([today])
        .min()
        .unwrap_or(today);
    let n = (today - start).num_days() as usize + 1;
    let dates: Vec<NaiveDate> = (0..n).map(|i| start + Duration::days(i as i64)).collect();
    let index = |d: NaiveDate| -> Option<usize> {
        let k = (d - start).num_days();
        (0..n as i64).contains(&k).then_some(k as usize)
    };

    let mut counts = vec![0u32; n];
    let mut projects: Vec<BTreeMap<String, u32>> = vec![BTreeMap::new(); n];
    for e in &done {
        if let Some(i) = index(e.at.date()) {
            counts[i] += 1;
            *projects[i]
                .entry(e.project.clone().unwrap_or_default())
                .or_default() += 1;
        }
    }
    let vacation = vacation_days(entries, &dates);
    let off: Vec<bool> = dates
        .iter()
        .map(|d| {
            s.days_off
                .contains(&(d.weekday().number_from_monday() as u8))
        })
        .collect();

    // Weeks from the one holding the first day to the current one.
    let current_week = week_start_of(today, week_start);
    let mut weeks = Vec::new();
    let mut ws = week_start_of(start, week_start);
    while ws <= current_week {
        let mut count = 0;
        let mut vac = false;
        for k in 0..7 {
            if let Some(i) = index(ws + Duration::days(k)) {
                count += counts[i];
                vac |= vacation[i];
            }
        }
        weeks.push((ws, count, vac));
        ws += Duration::days(7);
    }

    let karma = s.karma.then(|| {
        // Each day's items; the day's change before the floor is their sum.
        let mut timed: Vec<Vec<(NaiveDateTime, Item)>> = vec![Vec::new(); n];
        for e in &done {
            if let Some(i) = index(e.at.date()) {
                let (points, parts) = if off[i] {
                    (0, None)
                } else {
                    let p = parts_for(e);
                    (p.total(), Some(p))
                };
                timed[i].push((
                    e.at,
                    Item {
                        kind: ItemKind::Task,
                        points,
                        title: e.title.clone(),
                        parts,
                    },
                ));
            }
        }
        for e in entries.iter().filter(|e| e.op == Op::Penalty) {
            if let Some(i) = index(e.at.date())
                && !off[i]
                && !vacation[i]
            {
                timed[i].push((e.at, Item::line(ItemKind::Penalty, -PENALTY)));
            }
        }
        let mut items: Vec<Vec<Item>> = timed
            .into_iter()
            .map(|mut day| {
                day.sort_by_key(|(at, _)| *at); // stable: at the same time, tasks stay before penalties
                day.into_iter().map(|(_, item)| item).collect()
            })
            .collect();
        for i in 0..n {
            if !off[i] && s.daily_goal > 0 && counts[i] >= s.daily_goal {
                items[i].push(Item::line(ItemKind::DayGoal, DAY_BONUS));
            }
        }
        // The week bonus lands on the last day of a finished week that met its goal.
        for (ws, count, _) in &weeks {
            let last = *ws + Duration::days(6);
            if s.weekly_goal > 0 && *count >= s.weekly_goal && last <= today {
                if let Some(i) = index(last) {
                    items[i].push(Item::line(ItemKind::WeekGoal, WEEK_BONUS));
                }
            }
        }
        let delta: Vec<i64> = items
            .iter()
            .map(|day| day.iter().map(|i| i.points).sum())
            .collect();
        let mut totals = vec![0i64; n];
        let mut running = 0i64;
        for i in 0..n {
            running = (running + delta[i]).max(0);
            totals[i] = running;
        }
        let points = totals[n - 1];
        let trend = (0..7)
            .rev()
            .map(|k| {
                let d = today - Duration::days(k);
                (d, index(d).map_or(0, |i| totals[i]))
            })
            .collect();
        let updates = (0..14)
            .filter_map(|k| {
                let d = today - Duration::days(k);
                let i = index(d)?;
                let before = if i > 0 { totals[i - 1] } else { 0 };
                let change = totals[i] - before;
                if change == 0 {
                    return None;
                }
                let mut day = items[i].clone();
                if change != delta[i] {
                    day.push(Item::line(ItemKind::Floor, change - delta[i]));
                }
                Some(Update {
                    date: d,
                    points: totals[i],
                    change,
                    items: day,
                })
            })
            .collect();
        let (level, name, next) = level_of(points);
        Karma {
            points,
            level,
            level_name: name.to_string(),
            next_name: next.map(|(n, _)| n.to_string()),
            to_next: next.map(|(_, left)| left),
            trend,
            updates,
        }
    });

    let last7 = (0..7)
        .map(|k| {
            let d = today - Duration::days(k);
            match index(d) {
                Some(i) => bar(d, &[&projects[i]]),
                None => bar(d, &[]),
            }
        })
        .collect();
    let last4 = (0..4)
        .map(|k| {
            let ws = current_week - Duration::days(7 * k);
            let days: Vec<&BTreeMap<String, u32>> = (0..7)
                .filter_map(|j| index(ws + Duration::days(j)))
                .map(|i| &projects[i])
                .collect();
            bar(ws, &days)
        })
        .collect();

    Summary {
        since: done.iter().map(|e| e.at.date()).min(),
        total_done: counts.iter().sum(),
        today: counts[n - 1],
        week: weeks.last().map_or(0, |w| w.1),
        daily_streak: daily_streak(&dates, &counts, &off, &vacation, s, today),
        weekly_streak: weekly_streak(&weeks, s, current_week),
        last7,
        last4,
        karma,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDateTime;
    use std::sync::atomic::{AtomicU32, Ordering};

    static NEXT: AtomicU32 = AtomicU32::new(0);

    fn at(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M").unwrap()
    }

    fn day(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    fn done(
        when: &str,
        project: &str,
        weight: Option<u8>,
        est: Option<u32>,
        due: Option<&str>,
    ) -> Entry {
        let when = at(when);
        let due = due.map(day);
        Entry {
            id: format!("d{}", NEXT.fetch_add(1, Ordering::SeqCst)),
            op: Op::Done,
            at: when,
            device: "dev".into(),
            project: Some(project.into()),
            no: Some(1),
            title: Some("t".into()),
            weight,
            estimate: est,
            due,
            on_time: Some(due.is_some_and(|d| when.date() <= d)),
            recurring: Some(false),
            of: None,
            on: None,
        }
    }

    fn plain(when: &str) -> Entry {
        done(when, "仕事", None, None, None)
    }

    fn vac(when: &str, on: bool) -> Entry {
        let id = format!("v{}", NEXT.fetch_add(1, Ordering::SeqCst));
        Entry::vacation(id, at(when), "dev", on)
    }

    fn s() -> ProductivitySettings {
        ProductivitySettings {
            karma: true,
            daily_goal: 2,
            weekly_goal: 5,
            celebrate: true,
            days_off: vec![6, 7],
            vacation: false,
        }
    }

    /// No daily or weekly goal, so no bonuses.
    fn no_goals() -> ProductivitySettings {
        ProductivitySettings {
            daily_goal: 0,
            weekly_goal: 0,
            ..s()
        }
    }

    /// The updates as (date, points, change), for tests that do not look at the items.
    fn short(k: &Karma) -> Vec<(NaiveDate, i64, i64)> {
        k.updates
            .iter()
            .map(|u| (u.date, u.points, u.change))
            .collect()
    }

    fn task(points: i64, parts: Option<(i64, i64, i64, i64)>) -> Item {
        Item {
            kind: ItemKind::Task,
            points,
            title: Some("t".into()),
            parts: parts.map(|(base, weight, on_time, estimate)| Parts {
                base,
                weight,
                on_time,
                estimate,
            }),
        }
    }

    fn line(kind: ItemKind, points: i64) -> Item {
        Item {
            kind,
            points,
            title: None,
            parts: None,
        }
    }

    fn done_at(when: &str, project: &str, no: u32, title: &str) -> Entry {
        let mut e = done(when, project, None, None, None);
        e.no = Some(no);
        e.title = Some(title.into());
        e
    }

    fn undo_at(of: &Entry, when: &str) -> Entry {
        let id = format!("u{}", NEXT.fetch_add(1, Ordering::SeqCst));
        Entry::undo(id, at(when), "dev", of)
    }

    #[test]
    fn done_on_lists_the_days_completions_without_undone_ones() {
        let a = done_at("2026-12-21T09:00", "仕事", 1, "見積書を送る");
        let b = done_at("2026-12-21T10:00", "仕事", 2, "週報を書く");
        let c = done_at("2026-12-20T23:59", "仕事", 3, "前の日");
        let u = undo_at(&b, "2026-12-21T10:05");
        let items = done_on(&[a, b, c, u], day("2026-12-21"));
        let titles: Vec<_> = items.iter().map(|i| i.title.clone().unwrap()).collect();
        assert_eq!(titles, vec!["見積書を送る".to_string()]);
    }

    #[test]
    fn day_change_is_the_karma_gained_that_day() {
        let s = ProductivitySettings {
            days_off: vec![],
            ..no_goals()
        };
        let e = vec![
            done_at("2026-12-20T09:00", "仕事", 1, "a"),
            done_at("2026-12-21T09:00", "仕事", 2, "b"),
            done_at("2026-12-21T10:00", "仕事", 3, "c"),
        ];
        let d = day("2026-12-21");
        let expected: i64 = e[1..].iter().map(points_for).sum();
        assert_eq!(day_change(&e, &s, "mon", d), Some(expected));
        let off = ProductivitySettings { karma: false, ..s };
        assert_eq!(day_change(&e, &off, "mon", d), None);
    }

    fn sums_match(k: &Karma) {
        for u in &k.updates {
            let sum: i64 = u.items.iter().map(|i| i.points).sum();
            assert_eq!(sum, u.change, "items of {} add up to the change", u.date);
        }
    }

    #[test]
    fn breakdown_lists_the_day_in_time_order() {
        // Tue 12-01: 15:00 weight 3, due that day, 60 min -> 1 + 3 + 1 + 2 = 7; 09:00 plain -> 2.
        let late = done(
            "2026-12-01T15:00",
            "仕事",
            Some(3),
            Some(60),
            Some("2026-12-01"),
        );
        let early = plain("2026-12-01T09:00");
        let k = summarize(&[late, early], &no_goals(), "mon", day("2026-12-01"))
            .karma
            .unwrap();
        assert_eq!(short(&k), vec![(day("2026-12-01"), 9, 9)]);
        assert_eq!(
            k.updates[0].items,
            vec![task(2, Some((1, 1, 0, 0))), task(7, Some((1, 3, 1, 2)))]
        );
    }

    #[test]
    fn breakdown_day_off_task_is_zero_and_the_week_bonus_is_listed() {
        // Mon 12-07 .. Fri 12-11 one completion each, and one on Sun 12-13 (a day off).
        // Daily goal 1, weekly goal 5.
        let mut e: Vec<Entry> = (7..=11)
            .map(|d| plain(&format!("2026-12-{d:02}T10:00")))
            .collect();
        e.push(plain("2026-12-13T10:00"));
        let st = ProductivitySettings {
            daily_goal: 1,
            weekly_goal: 5,
            ..s()
        };
        let k = summarize(&e, &st, "mon", day("2026-12-14")).karma.unwrap();
        sums_match(&k);
        let sun = &k.updates[0];
        assert_eq!((sun.date, sun.change), (day("2026-12-13"), 20));
        assert_eq!(sun.items, vec![task(0, None), line(ItemKind::WeekGoal, 20)]);
        let fri = &k.updates[1];
        assert_eq!((fri.date, fri.change), (day("2026-12-11"), 7));
        assert_eq!(
            fri.items,
            vec![task(2, Some((1, 1, 0, 0))), line(ItemKind::DayGoal, 5)]
        );
    }

    #[test]
    fn breakdown_penalty_and_floor_add_up_to_the_change() {
        // Tue 12-01: 5 completions = 10. Fri 12-04 penalty: 10 - 30 stops at 0 (change -10).
        // Sat 12-05 penalty: a day off, not applied, so no update that day.
        let mut e: Vec<Entry> = (0..5).map(|_| plain("2026-12-01T10:00")).collect();
        e.push(Entry::penalty(at("2026-12-04T09:00"), "dev"));
        e.push(Entry::penalty(at("2026-12-05T09:00"), "dev"));
        let k = summarize(&e, &no_goals(), "mon", day("2026-12-14"))
            .karma
            .unwrap();
        sums_match(&k);
        assert_eq!(
            short(&k),
            vec![(day("2026-12-04"), 0, -10), (day("2026-12-01"), 10, 10)]
        );
        assert_eq!(
            k.updates[0].items,
            vec![line(ItemKind::Penalty, -30), line(ItemKind::Floor, 20)]
        );
        assert_eq!(k.updates[1].items.len(), 5);
    }

    #[test]
    fn breakdown_leaves_out_an_undone_completion() {
        let a = plain("2026-12-01T09:00");
        let b = plain("2026-12-01T10:00");
        let u = undo_of(&b, "u1");
        let k = summarize(&[a, b, u], &no_goals(), "mon", day("2026-12-01"))
            .karma
            .unwrap();
        assert_eq!(k.updates[0].items, vec![task(2, Some((1, 1, 0, 0)))]);
    }

    #[test]
    fn parts_serialize_in_camel_case() {
        let json = serde_json::to_value(task(3, Some((1, 1, 1, 0)))).unwrap();
        assert_eq!(json["kind"], "task");
        assert_eq!(json["parts"]["onTime"], 1);
        assert_eq!(serde_json::to_value(ItemKind::DayGoal).unwrap(), "dayGoal");
    }

    #[test]
    fn points_follow_the_rule() {
        // 1 + 1 (weight unset) = 2
        assert_eq!(points_for(&plain("2026-12-14T10:00")), 2);
        // 1 + 3 + 1 (on time) + 90/30 = 3 -> 8
        let e = done(
            "2026-12-14T10:00",
            "仕事",
            Some(3),
            Some(90),
            Some("2026-12-14"),
        );
        assert_eq!(points_for(&e), 8);
        // 1 + 5 + 0 (late) + min(600/30, 4) = 4 -> 10
        let e = done(
            "2026-12-14T10:00",
            "仕事",
            Some(5),
            Some(600),
            Some("2026-12-13"),
        );
        assert_eq!(points_for(&e), 10);
    }

    #[test]
    fn an_undone_completion_does_not_count() {
        let d = plain("2026-12-14T10:00");
        // Same second as the done and listed first: pairing is by `of`, never by order.
        let u = Entry::undo("a-undo".into(), d.at, "dev", &d);
        let r = summarize(&[u, d], &s(), "mon", day("2026-12-14"));
        assert_eq!(r.today, 0);
        assert_eq!(r.total_done, 0);
        assert_eq!(r.since, None);
        assert_eq!(r.karma.unwrap().points, 0);
    }

    fn twin_of(n: &Entry) -> Entry {
        Entry {
            id: "import-t".into(),
            ..n.clone()
        }
    }

    fn undo_of(of: &Entry, id: &str) -> Entry {
        Entry::undo(id.into(), of.at, "dev", of)
    }

    #[test]
    fn undoing_a_normal_done_with_an_import_twin_counts_zero() {
        let n = plain("2026-12-14T10:00");
        let i = twin_of(&n);
        let u = undo_of(&n, "u1");
        let r = summarize(&[n, i, u], &s(), "mon", day("2026-12-14"));
        assert_eq!(r.total_done, 0);
        assert_eq!(r.today, 0);
    }

    #[test]
    fn undoing_the_hidden_import_twin_cancels_the_pair() {
        let n = plain("2026-12-14T10:00");
        let i = twin_of(&n);
        let u = undo_of(&i, "u1");
        let r = summarize(&[n, i, u], &s(), "mon", day("2026-12-14"));
        assert_eq!(r.total_done, 0);
        assert_eq!(r.today, 0);
    }

    #[test]
    fn an_import_alone_counts_and_its_undo_cancels_it() {
        let i = twin_of(&plain("2026-12-14T10:00"));
        let u = undo_of(&i, "u1");
        let r = summarize(&[i.clone()], &s(), "mon", day("2026-12-14"));
        assert_eq!(r.total_done, 1);
        let r = summarize(&[i, u], &s(), "mon", day("2026-12-14"));
        assert_eq!(r.total_done, 0);
    }

    #[test]
    fn a_day_off_does_not_break_the_daily_streak() {
        // Fri 12-11 met, Sat and Sun off, Mon 12-14 met: 2 counted days.
        let e = [
            plain("2026-12-11T09:00"),
            plain("2026-12-11T10:00"),
            plain("2026-12-14T09:00"),
            plain("2026-12-14T10:00"),
        ];
        let r = summarize(&e, &s(), "mon", day("2026-12-14"));
        assert_eq!(r.daily_streak.current, 2);
        assert_eq!(r.daily_streak.best, 2);
        assert_eq!(r.daily_streak.best_from, Some(day("2026-12-11")));
        assert_eq!(r.daily_streak.best_to, Some(day("2026-12-14")));
    }

    #[test]
    fn today_not_yet_met_does_not_break_the_streak() {
        // Thu and Fri met, weekend off, today Mon has 1 of 2: still 2.
        let e = [
            plain("2026-12-10T09:00"),
            plain("2026-12-10T10:00"),
            plain("2026-12-11T09:00"),
            plain("2026-12-11T10:00"),
            plain("2026-12-14T09:00"),
        ];
        let r = summarize(&e, &s(), "mon", day("2026-12-14"));
        assert_eq!(r.daily_streak.current, 2);
        assert_eq!(r.daily_streak.best, 2);
        assert_eq!(r.today, 1);
    }

    #[test]
    fn a_missed_weekday_breaks_the_streak() {
        // Wed met, Thu missed (breaks), Fri met, today Mon 0 (neutral): current 1, best 1.
        let e = [
            plain("2026-12-09T09:00"),
            plain("2026-12-09T10:00"),
            plain("2026-12-11T09:00"),
            plain("2026-12-11T10:00"),
        ];
        let r = summarize(&e, &s(), "mon", day("2026-12-14"));
        assert_eq!(r.daily_streak.current, 1);
        assert_eq!(r.daily_streak.best, 1);
        assert_eq!(r.daily_streak.best_from, Some(day("2026-12-09")));
        assert_eq!(r.daily_streak.best_to, Some(day("2026-12-09")));
    }

    #[test]
    fn weeks_start_on_sunday_when_the_setting_says_so() {
        // 12-13 is a Sunday; today is Mon 12-14.
        let e = [plain("2026-12-13T10:00")];
        let today = day("2026-12-14");
        // "sun": the week runs 12-13..12-19 and holds the completion.
        let r = summarize(&e, &s(), "sun", today);
        assert_eq!(r.week, 1);
        assert_eq!(r.last4[0].start, day("2026-12-13"));
        assert_eq!(r.last4[0].total, 1);
        assert_eq!(r.last4[1].start, day("2026-12-06"));
        // "mon" (and anything else): the week runs 12-14..12-20; 12-13 is in the previous one.
        for ws in ["mon", "xyz"] {
            let r = summarize(&e, &s(), ws, today);
            assert_eq!(r.week, 0);
            assert_eq!(r.last4[0].start, day("2026-12-14"));
            assert_eq!(r.last4[1].start, day("2026-12-07"));
            assert_eq!(r.last4[1].total, 1);
        }
    }

    #[test]
    fn weekly_streak_skips_the_current_week_and_vacation_weeks() {
        // Weekly goal 2, weeks start on Monday.
        // 11-16 week: 2 met; 11-23 week: 2 met; 11-30 week: 1 (missed);
        // 12-07 week: 2 met; 12-14 week (current): 1, not met yet -> skipped.
        let st = ProductivitySettings {
            daily_goal: 0,
            weekly_goal: 2,
            ..s()
        };
        let mut e = vec![
            plain("2026-11-17T10:00"),
            plain("2026-11-18T10:00"),
            plain("2026-11-24T10:00"),
            plain("2026-11-25T10:00"),
            plain("2026-12-01T10:00"),
            plain("2026-12-08T10:00"),
            plain("2026-12-09T10:00"),
            plain("2026-12-14T10:00"),
        ];
        let today = day("2026-12-14");
        let r = summarize(&e, &st, "mon", today);
        // The 11-30 miss breaks the run: best 2 (11-16..11-23), current 1 (12-07).
        assert_eq!(r.weekly_streak.current, 1);
        assert_eq!(r.weekly_streak.best, 2);
        assert_eq!(r.weekly_streak.best_from, Some(day("2026-11-16")));
        assert_eq!(r.weekly_streak.best_to, Some(day("2026-11-23")));
        // Vacation on 12-02 makes the 11-30 week neutral: 3 weeks in a row.
        e.push(vac("2026-12-02T08:00", true));
        e.push(vac("2026-12-03T08:00", false));
        let r = summarize(&e, &st, "mon", today);
        assert_eq!(r.weekly_streak.current, 3);
        assert_eq!(r.weekly_streak.best, 3);
    }

    #[test]
    fn penalties_skip_days_off_and_vacation_and_never_go_below_zero() {
        // Tue 12-01 completions, then penalties on Fri 12-04 (counts), Sat 12-05 (day off),
        // Tue 12-08 (inside vacation 12-07 08:00 .. 12-09 08:00).
        let penalties = |e: &mut Vec<Entry>| {
            e.push(Entry::penalty(at("2026-12-04T09:00"), "dev"));
            e.push(Entry::penalty(at("2026-12-05T09:00"), "dev"));
            e.push(Entry::penalty(at("2026-12-08T09:00"), "dev"));
            e.push(vac("2026-12-07T08:00", true));
            e.push(vac("2026-12-09T08:00", false));
        };
        let today = day("2026-12-14");
        // 5 completions * 2 = 10; minus 30 floors at 0 (not -20).
        let mut e: Vec<Entry> = (0..5).map(|_| plain("2026-12-01T10:00")).collect();
        penalties(&mut e);
        assert_eq!(
            summarize(&e, &no_goals(), "mon", today)
                .karma
                .unwrap()
                .points,
            0
        );
        // 20 * 2 = 40; only the Friday penalty counts: 40 - 30 = 10.
        let mut e: Vec<Entry> = (0..20).map(|_| plain("2026-12-01T10:00")).collect();
        penalties(&mut e);
        let k = summarize(&e, &no_goals(), "mon", today).karma.unwrap();
        assert_eq!(k.points, 10);
        // The Friday change is -30 (40 -> 10); Tuesday 12-01 is the first change (0 -> 40).
        assert_eq!(short(&k)[0], (day("2026-12-04"), 10, -30));
        assert_eq!(short(&k)[1], (day("2026-12-01"), 40, 40));
        sums_match(&k);
    }

    #[test]
    fn bonuses_are_given_once_per_met_day_and_week() {
        // Mon 12-07 .. Fri 12-11, one completion each (2 points), daily goal 1, weekly goal 5.
        // Each day: 2 + 5 = 7, five days = 35; the week is met on Sun 12-13: +20 -> 55.
        let e: Vec<Entry> = (7..=11)
            .map(|d| plain(&format!("2026-12-{d:02}T10:00")))
            .collect();
        let st = ProductivitySettings {
            daily_goal: 1,
            weekly_goal: 5,
            ..s()
        };
        let r = summarize(&e, &st, "mon", day("2026-12-14"));
        let k = r.karma.unwrap();
        assert_eq!(k.points, 55);
        assert_eq!(
            k.trend,
            vec![
                (day("2026-12-08"), 14),
                (day("2026-12-09"), 21),
                (day("2026-12-10"), 28),
                (day("2026-12-11"), 35),
                (day("2026-12-12"), 35),
                (day("2026-12-13"), 55),
                (day("2026-12-14"), 55),
            ]
        );
        assert_eq!(
            short(&k),
            vec![
                (day("2026-12-13"), 55, 20),
                (day("2026-12-11"), 35, 7),
                (day("2026-12-10"), 28, 7),
                (day("2026-12-09"), 21, 7),
                (day("2026-12-08"), 14, 7),
                (day("2026-12-07"), 7, 7),
            ]
        );
        sums_match(&k);
        // Seen on Fri 12-11 the week is not over: no weekly bonus yet, 35.
        let r = summarize(&e, &st, "mon", day("2026-12-11"));
        assert_eq!(r.karma.unwrap().points, 35);
    }

    #[test]
    fn a_goal_of_zero_is_always_met_and_earns_no_bonus() {
        // One completion on Thu 12-10 (2 points), today Mon 12-14.
        // Daily goal 0: Thu, Fri and today count (weekend off) = 3. Weekly goal 0: the 12-07
        // week and the current week count = 2. No bonus: points stay 2.
        let r = summarize(
            &[plain("2026-12-10T10:00")],
            &no_goals(),
            "mon",
            day("2026-12-14"),
        );
        assert_eq!(r.daily_streak.current, 3);
        assert_eq!(r.weekly_streak.current, 2);
        assert_eq!(r.karma.unwrap().points, 2);
    }

    #[test]
    fn karma_off_gives_no_points_and_missed_days_do_not_break_streaks() {
        // Wed 12-09 met, Thu 12-10 missed, Fri 12-11 met, today Mon 12-14 met.
        let e = [
            plain("2026-12-09T09:00"),
            plain("2026-12-09T10:00"),
            plain("2026-12-11T09:00"),
            plain("2026-12-11T10:00"),
            plain("2026-12-14T09:00"),
            plain("2026-12-14T10:00"),
        ];
        let today = day("2026-12-14");
        // Karma on: Thu breaks the run, so Fri + Mon = 2.
        let on = summarize(&e, &s(), "mon", today);
        assert_eq!(on.daily_streak.current, 2);
        assert!(on.karma.is_some());
        // Karma off: Thu is neutral, Wed + Fri + Mon = 3, and there is no karma.
        let off = ProductivitySettings {
            karma: false,
            ..s()
        };
        let r = summarize(&e, &off, "mon", today);
        assert_eq!(r.daily_streak.current, 3);
        assert_eq!(r.daily_streak.best, 3);
        assert_eq!(r.karma, None);
    }

    #[test]
    fn levels_and_points_to_the_next_level() {
        let today = day("2026-12-14");
        // 81 * (1 + 5 + 4 = 10) + 2 = 812 -> level 2, next at 2500: 1688 to go.
        let mut e: Vec<Entry> = (0..81)
            .map(|_| done("2026-12-01T10:00", "仕事", Some(5), Some(120), None))
            .collect();
        e.push(plain("2026-12-01T11:00"));
        let k = summarize(&e, &no_goals(), "mon", today).karma.unwrap();
        assert_eq!(k.points, 812);
        assert_eq!(k.level, 2);
        assert_eq!(k.level_name, "新米");
        assert_eq!(k.next_name.as_deref(), Some("中級者"));
        assert_eq!(k.to_next, Some(1688));
        // 5000 * 10 = 50000 -> level 8, nothing further.
        let e: Vec<Entry> = (0..5000)
            .map(|_| done("2026-12-01T10:00", "仕事", Some(5), Some(120), None))
            .collect();
        let k = summarize(&e, &no_goals(), "mon", today).karma.unwrap();
        assert_eq!(k.points, 50000);
        assert_eq!(k.level, 8);
        assert_eq!(k.level_name, "達人");
        assert_eq!(k.next_name, None);
        assert_eq!(k.to_next, None);
    }

    #[test]
    fn import_line_matching_a_normal_line_counts_once() {
        let normal = done("2026-12-14T09:00", "仕事", None, None, None);
        let mut imported = done("2026-12-14T09:00", "仕事", None, None, None);
        imported.id = "import-仕事-1-2026-12-14T09:00:42".into();
        imported.at =
            NaiveDateTime::parse_from_str("2026-12-14T09:00:42", "%Y-%m-%dT%H:%M:%S").unwrap();
        let mut lone = imported.clone();
        lone.id = "import-仕事-2-2026-12-14T09:00:42".into();
        lone.no = Some(2);
        let r = summarize(&[normal, imported, lone], &s(), "mon", day("2026-12-14"));
        assert_eq!(r.total_done, 2);
    }

    #[test]
    fn bars_are_newest_first_and_split_by_project() {
        // Today Mon 12-14: 2 x 仕事, 1 x 私用. Sun 12-13: 1 x 仕事. Tue 12-08: 1 x 仕事.
        // Mon 12-07: 1 x 私用.
        let e = [
            done("2026-12-14T09:00", "仕事", None, None, None),
            done("2026-12-14T10:00", "仕事", None, None, None),
            done("2026-12-14T11:00", "私用", None, None, None),
            done("2026-12-13T09:00", "仕事", None, None, None),
            done("2026-12-08T09:00", "仕事", None, None, None),
            done("2026-12-07T09:00", "私用", None, None, None),
        ];
        let r = summarize(&e, &s(), "mon", day("2026-12-14"));
        assert_eq!(r.total_done, 6);
        assert_eq!(r.since, Some(day("2026-12-07")));
        assert_eq!(r.today, 3);
        assert_eq!(r.week, 3);
        // last7: 12-14 (3), 12-13 (1), 12-12..12-09 (0), 12-08 (1).
        let totals: Vec<u32> = r.last7.iter().map(|b| b.total).collect();
        assert_eq!(totals, vec![3, 1, 0, 0, 0, 0, 1]);
        assert_eq!(r.last7[0].start, day("2026-12-14"));
        assert_eq!(r.last7[6].start, day("2026-12-08"));
        assert_eq!(
            r.last7[0].by_project,
            vec![("仕事".to_string(), 2), ("私用".to_string(), 1)]
        );
        // last4 (weeks from Monday): 12-14 (3), 12-07 (3: 12-13, 12-08, 12-07), then two empty.
        let starts: Vec<NaiveDate> = r.last4.iter().map(|b| b.start).collect();
        assert_eq!(
            starts,
            vec![
                day("2026-12-14"),
                day("2026-12-07"),
                day("2026-11-30"),
                day("2026-11-23")
            ]
        );
        let totals: Vec<u32> = r.last4.iter().map(|b| b.total).collect();
        assert_eq!(totals, vec![3, 3, 0, 0]);
        assert_eq!(
            r.last4[1].by_project,
            vec![("仕事".to_string(), 2), ("私用".to_string(), 1)]
        );
        assert!(r.last4[2].by_project.is_empty());
    }
}

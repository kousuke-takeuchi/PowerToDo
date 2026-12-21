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
        s.add_task(
            "仕事",
            input("later", Some(today + chrono::Duration::days(5))),
        )
        .unwrap();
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

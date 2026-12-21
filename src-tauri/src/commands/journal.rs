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

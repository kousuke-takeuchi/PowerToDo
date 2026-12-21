//! The daily report (spec 日報): the hand-written fields in `_journal/`, and the automatic parts
//! computed on open (done tasks, karma change, tasks due the next day).

use serde_json::{Map, Value};
use tauri::{AppHandle, Emitter, State};

use super::{AppState, with_store};
use crate::error::{AppError, AppResult};
use crate::store::journal::{self, JournalDay, JournalPatch};
use crate::store::journal_auto::{self, JournalAuto};
use crate::sync::SyncReason;

fn invalid(message: impl Into<String>) -> AppError {
    AppError::Invalid { message: message.into() }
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
        let d = journal_auto::parse_day(&date, s.today())?;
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

#[tauri::command]
pub async fn journal_auto(date: String, state: State<'_, AppState>) -> AppResult<JournalAuto> {
    with_store(state.inner(), |s| {
        let d = journal_auto::parse_day(&date, s.today())?;
        journal_auto::auto_of(s, d)
    })
}

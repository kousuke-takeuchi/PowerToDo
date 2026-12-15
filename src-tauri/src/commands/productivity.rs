//! Productivity and karma (spec 生産性): the summary computed from the activity log, and the
//! shared goal and karma settings.

use tauri::{AppHandle, State};

use super::{AppState, mutate, with_store};
use crate::domain::karma::{self, Summary};
use crate::error::AppResult;
use crate::store::activity;
use crate::store::common_book::ProductivitySettings;

#[tauri::command]
pub async fn productivity_summary(state: State<'_, AppState>) -> AppResult<Summary> {
    with_store(state.inner(), |s| {
        let entries = activity::read_all(s.paths())?;
        Ok(karma::summarize(
            &entries,
            &s.productivity_settings(),
            &s.settings().week_start,
            s.today(),
        ))
    })
}

#[tauri::command]
pub async fn productivity_settings(state: State<'_, AppState>) -> AppResult<ProductivitySettings> {
    with_store(state.inner(), |s| Ok(s.productivity_settings()))
}

/// Saves through `mutate` with `common = true`, like `update_settings`: the common workbook is
/// written, synced, and the UI is told the same way.
#[tauri::command]
pub async fn set_productivity_settings(
    settings: ProductivitySettings,
    app: AppHandle,
    state: State<'_, AppState>,
) -> AppResult<ProductivitySettings> {
    mutate(&app, state.inner(), &[], true, |s| {
        s.set_productivity_settings(settings)?;
        Ok(s.productivity_settings())
    })
}

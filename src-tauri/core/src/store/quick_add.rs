//! Quick add: parse one line of text and add the task, the same way for the app and the Duet MCP server.

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

use crate::domain::model::{INBOX, TaskInput};
use crate::domain::quick_add::{QuickAddResult, parse};
use crate::domain::recurrence;
use crate::error::AppResult;
use crate::store::project_store::{ProjectStore, ProjectView};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickAddOutcome {
    pub parsed: QuickAddResult,
    pub view: ProjectView,
    /// Number of the task just added (new numbers are above every existing one, so it is the highest in `view`).
    pub no: u32,
}

pub fn parse_quick_add_in(store: &ProjectStore, text: &str, today: NaiveDate) -> QuickAddResult {
    let projects: Vec<String> = store
        .summaries()
        .into_iter()
        .filter(|p| !p.archived)
        .map(|p| p.name)
        .collect();
    let labels: Vec<String> = store.labels().into_iter().map(|l| l.name).collect();
    let mut parsed = parse(text, today, &projects, &labels);
    // A recurrence without a date starts on its first occurrence on or after today. An
    // unreadable rule (or one that has no occurrence) leaves the date empty.
    if parsed.due.is_none()
        && let Some(rrule) = &parsed.rrule
    {
        parsed.due = recurrence::first_on_or_after(rrule, today, parsed.due_time)
            .ok()
            .flatten();
    }
    parsed
}

pub fn quick_add_in(
    store: &mut ProjectStore,
    text: &str,
    default_project: &str,
    today: NaiveDate,
) -> AppResult<QuickAddOutcome> {
    quick_add_into(
        store,
        text,
        default_project,
        QuickAddPlace::default(),
        today,
    )
}

/// Where in the default project a quick add lands (the iPhone's 「タスクを追加」 under a section,
/// 「サブタスクを追加」 under a parent). The syntax has no section, so it comes from the screen.
#[derive(Debug, Default, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickAddPlace {
    #[serde(default)]
    pub section: Option<String>,
    #[serde(default)]
    pub parent_no: Option<u32>,
    /// The task's note (description), set in the same change.
    #[serde(default)]
    pub note: Option<String>,
}

/// `place` applies only when the task lands in `default_project` (a `#project` elsewhere drops it).
pub fn quick_add_into(
    store: &mut ProjectStore,
    text: &str,
    default_project: &str,
    place: QuickAddPlace,
    today: NaiveDate,
) -> AppResult<QuickAddOutcome> {
    let parsed = parse_quick_add_in(store, text, today);
    // An archived project takes no new tasks: the inbox stands in for it.
    let default_project = if store.is_archived(default_project) {
        INBOX
    } else {
        default_project
    };
    let project = parsed
        .project
        .clone()
        .unwrap_or_else(|| default_project.to_string());
    // Where the task lands depends on the project; the note does not.
    let note = place
        .note
        .as_deref()
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map(str::to_string);
    let place = if project == default_project {
        place
    } else {
        QuickAddPlace::default()
    };
    let input = TaskInput {
        title: parsed.title.clone(),
        section: place.section,
        priority: parsed.priority,
        due: parsed.due,
        due_time: parsed.due_time,
        note,
        labels: parsed.labels.clone(),
        parent_no: place.parent_no,
        rrule: parsed.rrule.clone(),
        reminders: Vec::new(),
        weight: parsed.weight,
        estimate_minutes: parsed.estimate_minutes,
    };
    let view = store.add_task(&project, input)?;
    let no = view.tasks.iter().map(|t| t.no).max().unwrap_or(0);
    Ok(QuickAddOutcome { parsed, view, no })
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use chrono::NaiveDateTime;

    use super::*;
    use crate::error::AppError;
    use crate::store::paths::Paths;

    fn d(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    fn fixed_now() -> NaiveDateTime {
        d("2026-10-14").and_hms_opt(9, 0, 0).unwrap()
    }

    fn open_store(dir: &Path) -> ProjectStore {
        ProjectStore::open(Paths::new(dir), fixed_now, true).unwrap()
    }

    #[test]
    fn quick_add_skips_archived_projects() {
        let tmp = tempfile::tempdir().unwrap();
        let mut store = open_store(tmp.path());
        store.create_project("古い", "c").unwrap();
        store.set_project_archived("古い", true).unwrap();
        // Not a candidate for "#古い", and the default falls back to the inbox.
        let parsed = parse_quick_add_in(&store, "x #古い", d("2026-10-14"));
        assert_eq!(parsed.project, None);
        let out = quick_add_in(&mut store, "y", "古い", d("2026-10-14")).unwrap();
        assert_eq!(out.view.project.name, INBOX);
    }

    #[test]
    fn quick_add_into_a_section_or_under_a_parent() {
        let tmp = tempfile::tempdir().unwrap();
        let mut store = open_store(tmp.path());
        store.create_project("買い物", "c").unwrap();
        store.add_section("買い物", "今週").unwrap();
        let place = |section: Option<&str>, parent_no| QuickAddPlace {
            section: section.map(str::to_string),
            parent_no,
            note: None,
        };
        let out = quick_add_into(
            &mut store,
            "牛乳 p2",
            "買い物",
            place(Some("今週"), None),
            d("2026-10-14"),
        )
        .unwrap();
        let milk = out.view.tasks.iter().find(|t| t.no == out.no).unwrap();
        assert_eq!(milk.category.as_deref(), Some("今週"));
        assert_eq!(
            milk.priority,
            crate::domain::model::Priority::try_from(2).unwrap()
        );
        // Under a parent: a subtask in the parent's section.
        let out = quick_add_into(
            &mut store,
            "低脂肪",
            "買い物",
            place(None, Some(milk.no)),
            d("2026-10-14"),
        )
        .unwrap();
        let sub = out.view.tasks.iter().find(|t| t.no == out.no).unwrap();
        assert_eq!(sub.parent_no, Some(milk.no));
        assert_eq!(sub.category.as_deref(), Some("今週"));
        // A #project elsewhere ignores the place.
        let out = quick_add_into(
            &mut store,
            "封筒 #受信トレイ",
            "買い物",
            place(Some("今週"), Some(milk.no)),
            d("2026-10-14"),
        )
        .unwrap();
        assert_eq!(out.view.project.name, INBOX);
        let t = out.view.tasks.iter().find(|t| t.no == out.no).unwrap();
        assert_eq!((t.category.as_deref(), t.parent_no), (None, None));
    }

    #[test]
    fn quick_add_takes_the_note_in_the_same_change() {
        let tmp = tempfile::tempdir().unwrap();
        let mut store = open_store(tmp.path());
        store.create_project("仕事", "c").unwrap();
        let place = |note: &str| QuickAddPlace {
            note: Some(note.to_string()),
            ..Default::default()
        };
        let out = quick_add_into(
            &mut store,
            "資料",
            "仕事",
            place("  詳細\n二行目 "),
            d("2026-10-14"),
        )
        .unwrap();
        let t = out.view.tasks.iter().find(|t| t.no == out.no).unwrap();
        assert_eq!(t.note.as_deref(), Some("詳細\n二行目"));
        // A #project elsewhere drops the place but keeps the note.
        let out = quick_add_into(
            &mut store,
            "封筒 #受信トレイ",
            "仕事",
            place("メモ"),
            d("2026-10-14"),
        )
        .unwrap();
        assert_eq!(out.view.project.name, INBOX);
        let t = out.view.tasks.iter().find(|t| t.no == out.no).unwrap();
        assert_eq!(t.note.as_deref(), Some("メモ"));
        // A blank note is no note.
        let out = quick_add_into(&mut store, "空", "仕事", place("  "), d("2026-10-14")).unwrap();
        let t = out.view.tasks.iter().find(|t| t.no == out.no).unwrap();
        assert_eq!(t.note, None);
    }

    #[test]
    fn quick_add_with_a_recurrence_starts_on_the_first_occurrence() {
        let tmp = tempfile::tempdir().unwrap();
        let mut store = open_store(tmp.path());
        // 2026-10-14 is a Wednesday: the next Tuesday is 10-20.
        let out =
            quick_add_in(&mut store, "ゴミ出し 毎週火曜 8:00", INBOX, d("2026-10-14")).unwrap();
        assert_eq!(out.parsed.due, Some(d("2026-10-20")));
        let t = &out.view.tasks[0];
        assert_eq!(t.title, "ゴミ出し");
        assert_eq!(t.due, Some(d("2026-10-20")));
        assert_eq!(t.rrule.as_deref(), Some("FREQ=WEEKLY;BYDAY=TU"));
        assert_eq!(t.rrule_label.as_deref(), Some("毎週火曜"));
        // When today matches, the first occurrence is today.
        let out = quick_add_in(&mut store, "朝会 毎週火曜", INBOX, d("2026-10-13")).unwrap();
        assert_eq!(out.parsed.due, Some(d("2026-10-13")));
        // Rules without a weekday / day anchor start today.
        let out = quick_add_in(&mut store, "週報 毎週", INBOX, d("2026-10-14")).unwrap();
        assert_eq!(out.parsed.due, Some(d("2026-10-14")));
        let out = quick_add_in(&mut store, "家賃 毎月", INBOX, d("2026-10-14")).unwrap();
        assert_eq!(out.parsed.due, Some(d("2026-10-14")));
        // An explicit date wins over the first occurrence.
        let out = quick_add_in(&mut store, "x 毎週火曜 明日", INBOX, d("2026-10-14")).unwrap();
        assert_eq!(out.parsed.due, Some(d("2026-10-15")));
        assert_eq!(out.parsed.rrule.as_deref(), Some("FREQ=WEEKLY;BYDAY=TU"));
    }

    #[test]
    fn quick_add_uses_default_project_unless_hash_names_one() {
        let tmp = tempfile::tempdir().unwrap();
        let mut store = open_store(tmp.path());
        store.create_project("仕事", "var(--c1)").unwrap();

        let out = quick_add_in(&mut store, "牛乳を買う 明日", "仕事", d("2026-10-14")).unwrap();
        assert_eq!(out.view.project.name, "仕事");
        assert_eq!(out.view.tasks.len(), 1);
        assert_eq!(out.view.tasks[0].title, "牛乳を買う");
        assert_eq!(out.view.tasks[0].due, Some(d("2026-10-15")));
        assert_eq!(out.no, out.view.tasks[0].no);

        // The returned no is the task just added, not an older one.
        let out = quick_add_in(&mut store, "二つ目", "仕事", d("2026-10-14")).unwrap();
        assert_eq!(
            out.view
                .tasks
                .iter()
                .find(|t| t.no == out.no)
                .unwrap()
                .title,
            "二つ目"
        );

        let out = quick_add_in(&mut store, "資料 #受信トレイ p1", "仕事", d("2026-10-14")).unwrap();
        assert_eq!(out.view.project.name, "受信トレイ");
        assert_eq!(out.parsed.project.as_deref(), Some("受信トレイ"));
        assert_eq!(out.view.tasks[0].priority.0, 1);

        // An unknown #name stays in the title and goes to the default project.
        let out = quick_add_in(&mut store, "メモ #nothing", "仕事", d("2026-10-14")).unwrap();
        assert_eq!(out.view.project.name, "仕事");
        assert!(out.view.tasks.iter().any(|t| t.title == "メモ #nothing"));
    }

    #[test]
    fn quick_add_rejects_unknown_default_project_and_empty_title() {
        let tmp = tempfile::tempdir().unwrap();
        let mut store = open_store(tmp.path());
        let err = quick_add_in(&mut store, "x", "nope", d("2026-10-14")).unwrap_err();
        assert!(matches!(err, AppError::NotFound { .. }));
        let err = quick_add_in(&mut store, "  ", INBOX, d("2026-10-14")).unwrap_err();
        assert!(matches!(err, AppError::Invalid { .. }));
    }

    #[test]
    fn quick_add_sets_weight_and_estimate() {
        let tmp = tempfile::tempdir().unwrap();
        let mut store = open_store(tmp.path());
        let out = quick_add_in(&mut store, "x w2 ~15m", INBOX, d("2026-10-14")).unwrap();
        let t = out.view.tasks.iter().find(|t| t.no == out.no).unwrap();
        assert_eq!((t.weight, t.estimate_minutes), (Some(2), Some(15)));
    }
}

//! The tools' logic over `ProjectStore`: the read side, and the write side with immediate saves.

use std::sync::{Arc, Mutex};

use chrono::{DateTime, FixedOffset, Local, NaiveDate, NaiveTime};
use powertodo_core::domain::search::{self, Hit};
use powertodo_core::domain::{INBOX, Priority, Task, TaskPatch, recurrence, views};
use powertodo_core::error::{AppError, AppResult};
use powertodo_core::store::comments::{self, Comment, Line, Op};
use powertodo_core::store::docs::{self, Doc, DocSummary};
use powertodo_core::store::journal::{self, JournalDay, JournalPatch};
use powertodo_core::store::journal_auto::{self, JournalAuto};
use powertodo_core::store::metrics::{self, HealthDay};
use powertodo_core::store::paths::Paths;
use powertodo_core::store::project_store::ProjectStore;
use powertodo_core::store::quick_add::{QuickAddPlace, quick_add_into};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::host::{locked, save_pass};

pub type Store = Arc<Mutex<Option<ProjectStore>>>;

/// Asks the sync engine for a sync after a save. The server wraps its `SyncEngine`; tests
/// record the calls.
pub trait SyncRequester: Send + Sync {
    fn after_save(&self);
}

type TodayFn = Arc<dyn Fn() -> NaiveDate + Send + Sync>;
type NowFn = Arc<dyn Fn() -> DateTime<FixedOffset> + Send + Sync>;

pub struct Service {
    store: Store,
    sync: Arc<dyn SyncRequester>,
    author: String,
    today: TodayFn,
    now: NowFn,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectOut {
    pub name: String,
    pub sections: Vec<String>,
    pub open_tasks: u32,
    pub favorite: bool,
    pub inbox: bool,
    pub archived: bool,
    /// Why the project's workbook could not be read; the counts above are then empty.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub load_error: Option<String>,
}

/// What `list_tasks` returns: the tasks, and a note for every project that could not be read
/// (its tasks are missing from the list). `warnings` is left out of the JSON when empty.
#[derive(Debug, Serialize)]
pub struct TaskList {
    pub tasks: Vec<Task>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

impl std::ops::Deref for TaskList {
    type Target = [Task];
    fn deref(&self) -> &[Task] {
        &self.tasks
    }
}

#[derive(Clone, Copy, Debug, Deserialize, JsonSchema, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum TaskViewKind {
    Today,
    Overdue,
    Upcoming,
    All,
}

#[derive(Clone, Debug)]
pub struct TaskQuery {
    pub view: TaskViewKind,
    pub project: Option<String>,
    pub section: Option<String>,
    pub label: Option<String>,
    pub include_done: bool,
    pub limit: usize,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskDetail {
    pub task: Task,
    pub subtasks: Vec<Task>,
    pub comments: Vec<Comment>,
}

#[derive(Debug, Clone)]
pub struct AddTask {
    pub text: String,
    pub project: Option<String>,
    pub section: Option<String>,
    pub parent_no: Option<u32>,
    pub note: Option<String>,
}

/// Fields to set; `clear` names fields to empty. A field left out stays as it is.
#[derive(Debug, Clone, Default)]
pub struct TaskChanges {
    pub title: Option<String>,
    pub due: Option<String>,
    pub due_time: Option<String>,
    pub start: Option<String>,
    pub priority: Option<u8>,
    pub labels: Option<Vec<String>>,
    pub note: Option<String>,
    pub rrule: Option<String>,
    pub weight: Option<u8>,
    pub estimate_minutes: Option<u32>,
    /// Any of "due", "due_time", "start", "note", "rrule", "labels", "weight", "estimate_minutes".
    pub clear: Vec<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Completed {
    pub task: Task,
    /// A recurring task moved on to its next date instead of finishing.
    pub advanced: bool,
    pub next_due: Option<NaiveDate>,
    pub warnings: Vec<String>,
}

const COMMON: &str = "_common";

/// The server's device id: its own `_activity/mcp.jsonl` and `_journal/mcp.jsonl`.
pub const MCP_DEVICE: &str = "mcp";

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DailyReport {
    /// The written fields, merged across every device.
    pub report: JournalDay,
    /// Done tasks, karma points and the tasks due the next day.
    pub auto: JournalAuto,
    /// The day's health reading, when a phone sent one.
    pub health: Option<HealthDay>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportSummary {
    pub date: NaiveDate,
    pub rating: Option<u8>,
    pub tags: Vec<String>,
    pub notes: usize,
    pub consult: usize,
    pub concerns: usize,
    pub learned_first_line: String,
}

impl ReportSummary {
    fn of(d: JournalDay) -> ReportSummary {
        ReportSummary {
            date: d.date,
            rating: d.rating,
            notes: d.notes.len(),
            consult: d.consult.len(),
            concerns: d.concerns.len(),
            learned_first_line: d.learned.lines().next().unwrap_or("").to_string(),
            tags: d.tags,
        }
    }
}

/// Fields to set; `clear` names fields to empty. A field left out stays as it is.
#[derive(Debug, Clone, Default)]
pub struct ReportChanges {
    pub rating: Option<u8>,
    pub tags: Option<Vec<String>>,
    pub notes: Option<Vec<String>>,
    pub consult: Option<Vec<String>>,
    pub concerns: Option<Vec<String>>,
    pub learned: Option<String>,
    pub tomorrow_note: Option<String>,
    /// Any of "rating", "tags", "notes", "consult", "concerns", "learned", "tomorrow_note".
    pub clear: Vec<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, JsonSchema, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum ReportList {
    Notes,
    Consult,
    Concerns,
}

impl ReportList {
    fn key(self) -> &'static str {
        match self {
            ReportList::Notes => "notes",
            ReportList::Consult => "consult",
            ReportList::Concerns => "concerns",
        }
    }
    fn of(self, d: &JournalDay) -> &Vec<String> {
        match self {
            ReportList::Notes => &d.notes,
            ReportList::Consult => &d.consult,
            ReportList::Concerns => &d.concerns,
        }
    }
}

/// Parameter name, stored key and the stored empty value of every field.
const REPORT_FIELDS: [(&str, &str, fn() -> Value); 7] = [
    ("rating", "rating", || Value::Null),
    ("tags", "tags", || Value::Array(vec![])),
    ("notes", "notes", || Value::Array(vec![])),
    ("consult", "consult", || Value::Array(vec![])),
    ("concerns", "concerns", || Value::Array(vec![])),
    ("learned", "learned", || Value::from("")),
    ("tomorrow_note", "tomorrowNote", || Value::from("")),
];

impl ReportChanges {
    /// The stored-key map `JournalPatch::from_json` checks and tidies.
    fn into_map(self) -> AppResult<Map<String, Value>> {
        let mut map = Map::new();
        let mut put = |key: &str, v: Value| {
            map.insert(key.to_string(), v);
        };
        if let Some(r) = self.rating {
            put("rating", Value::from(r));
        }
        if let Some(v) = self.tags {
            put("tags", Value::from(v));
        }
        if let Some(v) = self.notes {
            put("notes", Value::from(v));
        }
        if let Some(v) = self.consult {
            put("consult", Value::from(v));
        }
        if let Some(v) = self.concerns {
            put("concerns", Value::from(v));
        }
        if let Some(v) = self.learned {
            put("learned", Value::from(v));
        }
        if let Some(v) = self.tomorrow_note {
            put("tomorrowNote", Value::from(v));
        }
        for name in &self.clear {
            let (_, key, empty) = REPORT_FIELDS
                .iter()
                .find(|(n, _, _)| n == name)
                .ok_or_else(|| invalid(format!("空にできない欄です: {name}")))?;
            if map.contains_key(*key) {
                return Err(invalid(format!(
                    "{name} を書き換えと空にするの両方に指定しています"
                )));
            }
            map.insert(key.to_string(), empty());
        }
        if map.is_empty() {
            return Err(invalid("変える欄がありません"));
        }
        Ok(map)
    }
}

fn day_of(paths: &Paths, d: NaiveDate) -> AppResult<JournalDay> {
    Ok(journal::read_journal(paths)?
        .into_iter()
        .find(|x| x.date == d)
        .unwrap_or(JournalDay {
            date: d,
            ..JournalDay::default()
        }))
}

fn read_date(v: &str) -> AppResult<NaiveDate> {
    NaiveDate::parse_from_str(v, "%Y-%m-%d").map_err(|_| invalid(format!("日付が読めません: {v}")))
}

fn invalid(message: impl Into<String>) -> AppError {
    AppError::Invalid {
        message: message.into(),
    }
}

fn now_ms(now: &DateTime<FixedOffset>) -> u64 {
    now.timestamp_millis().max(0) as u64
}

fn not_found(message: String) -> AppError {
    AppError::NotFound { message }
}

fn project_not_found(p: &str) -> AppError {
    not_found(format!("プロジェクト「{p}」が見つかりません"))
}

impl Service {
    pub fn new(store: Store, sync: Arc<dyn SyncRequester>, author: String) -> Service {
        Service {
            store,
            sync,
            author,
            today: Arc::new(|| Local::now().date_naive()),
            now: Arc::new(|| Local::now().fixed_offset()),
        }
    }

    pub fn with_clock(
        mut self,
        today: impl Fn() -> NaiveDate + Send + Sync + 'static,
        now: impl Fn() -> DateTime<FixedOffset> + Send + Sync + 'static,
    ) -> Service {
        self.today = Arc::new(today);
        self.now = Arc::new(now);
        self
    }

    /// Runs `f` on the open store, holding the lock only for the call.
    fn with_store<T>(&self, f: impl FnOnce(&ProjectStore) -> AppResult<T>) -> AppResult<T> {
        let guard = self.store.lock().unwrap_or_else(|e| e.into_inner());
        match guard.as_ref() {
            Some(s) => f(s),
            None => Err(AppError::Invalid {
                message: "データフォルダを開いていません".into(),
            }),
        }
    }

    pub fn list_projects(&self) -> AppResult<Vec<ProjectOut>> {
        self.with_store(|s| {
            let mut out = Vec::new();
            for p in s.summaries() {
                let (sections, open_tasks) = match s.view(&p.name) {
                    Ok(v) => (
                        v.sections.into_iter().map(|x| x.name).collect(),
                        v.tasks.iter().filter(|t| t.progress < 100).count() as u32,
                    ),
                    // A project that failed to load still shows up, without details.
                    Err(_) => (Vec::new(), 0),
                };
                out.push(ProjectOut {
                    name: p.name,
                    sections,
                    open_tasks,
                    favorite: p.favorite,
                    inbox: p.inbox,
                    archived: p.archived,
                    load_error: p.load_error,
                });
            }
            Ok(out)
        })
    }

    pub fn list_tasks(&self, q: &TaskQuery) -> AppResult<TaskList> {
        let today = (self.today)();
        self.with_store(|s| {
            if let Some(p) = &q.project {
                let exists = s.summaries().iter().any(|x| &x.name == p && !x.archived);
                if !exists {
                    return Err(project_not_found(p));
                }
                // A project that failed to load is an error, not an empty list.
                if let Some(msg) = s
                    .summaries()
                    .iter()
                    .find(|x| &x.name == p)
                    .and_then(|x| x.load_error.clone())
                {
                    return Err(s.view(p).err().unwrap_or_else(|| invalid(msg)));
                }
                if let Some(sec) = &q.section {
                    let v = s.view(p)?;
                    if !v.sections.iter().any(|x| &x.name == sec) {
                        return Err(not_found(format!("セクション「{sec}」が見つかりません")));
                    }
                }
            } else if let Some(sec) = &q.section {
                // Without a project, the section must exist in some project.
                let any = s.summaries().iter().filter(|x| !x.archived).any(|x| {
                    s.view(&x.name)
                        .map(|v| v.sections.iter().any(|y| &y.name == sec))
                        .unwrap_or(false)
                });
                if !any {
                    return Err(not_found(format!("セクション「{sec}」が見つかりません")));
                }
            }
            if let Some(l) = &q.label
                && !s.labels_union().iter().any(|x| &x.name == l)
            {
                return Err(not_found(format!("ラベル「{l}」が見つかりません")));
            }
            let all = s.all_tasks();
            let source: Vec<Task> = match q.view {
                TaskViewKind::Today => views::today_view(&all, today).today,
                TaskViewKind::Overdue => views::today_view(&all, today).overdue,
                TaskViewKind::Upcoming => views::upcoming(&all, today, 7)
                    .into_iter()
                    .flat_map(|g| g.tasks)
                    .collect(),
                TaskViewKind::All => all,
            };
            let warnings = if q.project.is_none() {
                s.summaries()
                    .into_iter()
                    .filter(|x| !x.archived)
                    .filter_map(|x| {
                        x.load_error.map(|e| {
                            format!("プロジェクト「{}」を読み込めませんでした: {e}", x.name)
                        })
                    })
                    .collect()
            } else {
                Vec::new()
            };
            let tasks = source
                .into_iter()
                .filter(|t| q.project.as_ref().is_none_or(|p| &t.project == p))
                .filter(|t| {
                    q.section
                        .as_ref()
                        .is_none_or(|sec| t.category.as_ref() == Some(sec))
                })
                .filter(|t| q.label.as_ref().is_none_or(|l| t.labels.contains(l)))
                .filter(|t| q.include_done || t.progress < 100)
                .take(q.limit.clamp(1, 500))
                .collect();
            Ok(TaskList { tasks, warnings })
        })
    }

    pub fn search_tasks(
        &self,
        query: &str,
        include_done: bool,
        limit: usize,
    ) -> AppResult<Vec<Hit>> {
        self.with_store(|s| {
            Ok(search::search(
                &s.all_tasks(),
                query,
                include_done,
                limit.clamp(1, 200),
            ))
        })
    }

    pub fn get_task(&self, project: &str, no: u32) -> AppResult<TaskDetail> {
        self.with_store(|s| {
            Self::require_project(s, project)?;
            let view = s.view(project)?;
            let task = view
                .tasks
                .iter()
                .find(|t| t.no == no)
                .cloned()
                .ok_or_else(|| not_found(format!("タスク {project} #{no} が見つかりません")))?;
            let subtasks = view
                .tasks
                .iter()
                .filter(|t| t.parent_no == Some(no))
                .cloned()
                .collect();
            let comments = comments::read(s.paths(), project, no)?;
            Ok(TaskDetail {
                task,
                subtasks,
                comments,
            })
        })
    }

    pub fn list_docs(&self, project: &str, section: Option<&str>) -> AppResult<Vec<DocSummary>> {
        self.with_store(|s| {
            Self::require_project(s, project)?;
            let mut list = docs::list(s.paths(), project)?;
            if let Some(sec) = section {
                list.retain(|d| d.section.as_deref() == Some(sec));
            }
            Ok(list)
        })
    }

    pub fn read_doc(&self, project: &str, id: &str) -> AppResult<Doc> {
        self.with_store(|s| {
            Self::require_project(s, project)?;
            docs::read(s.paths(), project, id)
        })
    }

    /// Every xlsx write goes through here. Under the store lock: refuse a project that is
    /// held, pick up an outside change to a clean project, run `f`, then save whatever is
    /// dirty right away (refusing to overwrite a file that changed behind our back). A
    /// project that was already held (dirty, waiting for the user) is skipped, so it never
    /// blocks writes to others. The sync request goes out after the lock is released.
    fn write_projects<T>(
        &self,
        keys: &[&str],
        f: impl FnOnce(&mut ProjectStore) -> AppResult<T>,
    ) -> AppResult<T> {
        let keys: Vec<String> = keys.iter().map(|k| k.to_string()).collect();
        self.write_projects_with(move |_| Ok(keys), f)
    }

    /// Like `write_projects`, but the keys are worked out under the same lock as the write.
    fn write_projects_with<T>(
        &self,
        keys: impl FnOnce(&ProjectStore) -> AppResult<Vec<String>>,
        f: impl FnOnce(&mut ProjectStore) -> AppResult<T>,
    ) -> AppResult<T> {
        let (out, saved, save_err) = {
            let mut guard = self.store.lock().unwrap_or_else(|e| e.into_inner());
            let s = guard
                .as_mut()
                .ok_or_else(|| invalid("データフォルダを開いていません"))?;
            let keys = keys(s)?;
            for key in &keys {
                if s.is_held(key) {
                    return Err(locked(key));
                }
                let dirty = if key == COMMON {
                    s.common_dirty()
                } else {
                    s.dirty_projects().iter().any(|d| d == key)
                };
                if !dirty && s.changed_on_disk(key) {
                    if key == COMMON {
                        s.reload_common()?;
                    } else {
                        s.reload_external(key)?;
                    }
                }
            }
            let out = f(s);
            // Only the caller's own projects make this call fail.
            let pass = save_pass(s, |name| keys.iter().any(|k| k == name));
            let (saved, save_err) = (pass.saved, pass.error);
            (out, saved, save_err)
        };
        if saved {
            self.sync.after_save();
        }
        match save_err {
            Some(e) => Err(e),
            None => out,
        }
    }

    pub fn add_task(&self, req: AddTask) -> AppResult<Task> {
        let text = req.text.trim().to_string();
        if text.is_empty() {
            return Err(invalid("タスクの名前が空です"));
        }
        let today = (self.today)();
        let default = req.project.clone().unwrap_or_else(|| INBOX.to_string());
        let place = QuickAddPlace {
            section: req.section.clone(),
            parent_no: req.parent_no,
            note: req.note.clone(),
        };
        self.write_projects_with(
            // The project the task lands in (a `#project` in the text wins) decides what to
            // lock; it is worked out under the same lock as the write.
            |s| {
                if req.project.is_some() {
                    Self::require_project(s, &default)?;
                }
                let parsed = powertodo_core::store::quick_add::parse_quick_add_in(s, &text, today);
                let t = parsed.project.unwrap_or(default.clone());
                Ok(vec![if s.is_archived(&t) {
                    INBOX.to_string()
                } else {
                    t
                }])
            },
            |s| {
                let out = quick_add_into(s, &text, &default, place, today)?;
                let view = out.view;
                view.tasks
                    .into_iter()
                    .find(|t| t.no == out.no)
                    .ok_or_else(|| invalid("追加したタスクが見つかりません"))
            },
        )
    }

    pub fn update_task(&self, project: &str, no: u32, changes: TaskChanges) -> AppResult<Task> {
        let patch = self.build_patch(&changes)?;
        self.write_projects(&[project], |s| {
            let view = s.update_task(project, no, patch)?;
            view.tasks
                .into_iter()
                .find(|t| t.no == no)
                .ok_or_else(|| not_found(format!("タスク {project} #{no} が見つかりません")))
        })
    }

    /// Turns the request into a patch; every check happens here, before anything changes.
    fn build_patch(&self, c: &TaskChanges) -> AppResult<TaskPatch> {
        const CLEARABLE: [&str; 8] = [
            "due",
            "due_time",
            "start",
            "note",
            "rrule",
            "labels",
            "weight",
            "estimate_minutes",
        ];
        for name in &c.clear {
            if !CLEARABLE.contains(&name.as_str()) {
                return Err(invalid(format!(
                    "clear に指定できない項目です: {name}(使えるのは {})",
                    CLEARABLE.join(", ")
                )));
            }
        }
        let clears = |n: &str| c.clear.iter().any(|x| x == n);
        for (name, set) in [
            ("due", c.due.is_some()),
            ("due_time", c.due_time.is_some()),
            ("start", c.start.is_some()),
            ("note", c.note.is_some()),
            ("rrule", c.rrule.is_some()),
            ("labels", c.labels.is_some()),
            ("weight", c.weight.is_some()),
            ("estimate_minutes", c.estimate_minutes.is_some()),
        ] {
            if set && clears(name) {
                return Err(invalid(format!(
                    "{name} は設定と clear を同時に指定できません"
                )));
            }
        }
        let date = |label: &str, v: &str| {
            NaiveDate::parse_from_str(v, "%Y-%m-%d")
                .map_err(|_| invalid(format!("{label}は YYYY-MM-DD の形で指定してください: {v}")))
        };
        let mut patch = TaskPatch::default();
        if let Some(t) = &c.title {
            let t = t.trim();
            if t.is_empty() {
                return Err(invalid("タスクの名前が空です"));
            }
            patch.title = Some(t.to_string());
        }
        if let Some(p) = c.priority {
            if !(1..=4).contains(&p) {
                return Err(invalid("優先度は 1〜4 で指定してください"));
            }
            patch.priority = Some(Priority(p));
        }
        if let Some(w) = c.weight {
            if !(1..=5).contains(&w) {
                return Err(invalid("weight は 1〜5 です"));
            }
            patch.weight = Some(Some(w));
        }
        if let Some(m) = c.estimate_minutes {
            if !(1..=1440).contains(&m) {
                return Err(invalid("estimate_minutes は 1〜1440 です"));
            }
            patch.estimate_minutes = Some(Some(m));
        }
        let due_time = match &c.due_time {
            Some(v) => Some(
                NaiveTime::parse_from_str(v, "%H:%M")
                    .map_err(|_| invalid(format!("時刻は HH:MM の形で指定してください: {v}")))?,
            ),
            None => None,
        };
        if let Some(v) = &c.due {
            patch.due = Some(Some(date("期限", v)?));
        }
        if let Some(v) = &c.start {
            patch.start = Some(Some(date("開始日", v)?));
        }
        patch.due_time = due_time.map(Some);
        if let Some(r) = &c.rrule {
            let first = recurrence::first_on_or_after(r, (self.today)(), due_time)
                .map_err(|e| invalid(format!("繰り返しの書き方が正しくありません: {e}")))?;
            if first.is_none() {
                return Err(invalid("繰り返しに今日以降の回がありません"));
            }
            patch.rrule = Some(Some(r.clone()));
        }
        patch.note = c.note.clone().map(Some);
        patch.labels = c.labels.clone();
        if clears("due") {
            patch.due = Some(None);
        }
        if clears("due_time") {
            patch.due_time = Some(None);
        }
        if clears("start") {
            patch.start = Some(None);
        }
        if clears("note") {
            patch.note = Some(None);
        }
        if clears("rrule") {
            patch.rrule = Some(None);
        }
        if clears("labels") {
            patch.labels = Some(Vec::new());
        }
        if clears("weight") {
            patch.weight = Some(None);
        }
        if clears("estimate_minutes") {
            patch.estimate_minutes = Some(None);
        }
        Ok(patch)
    }

    pub fn complete_task(&self, project: &str, no: u32, done: bool) -> AppResult<Completed> {
        self.write_projects(&[project], |s| {
            let view = s.complete_task(project, no, done)?;
            let warnings = view.warnings.clone();
            let task = view
                .tasks
                .into_iter()
                .find(|t| t.no == no)
                .ok_or_else(|| not_found(format!("タスク {project} #{no} が見つかりません")))?;
            let advanced = done && task.progress < 100;
            let next_due = if advanced { task.due } else { None };
            Ok(Completed {
                task,
                advanced,
                next_due,
                warnings,
            })
        })
    }

    pub fn add_comment(&self, project: &str, no: u32, text: &str) -> AppResult<Comment> {
        let text = text.trim();
        if text.is_empty() {
            return Err(invalid("コメントが空です"));
        }
        let now = (self.now)();
        let comment = self.with_store(|s| {
            Self::require_project(s, project)?;
            let view = s.view(project)?;
            if !view.tasks.iter().any(|t| t.no == no) {
                return Err(not_found(format!(
                    "タスク {project} #{no} が見つかりません"
                )));
            }
            let id = comments::new_id(now_ms(&now));
            let line = Line {
                id: id.clone(),
                op: Op::Add,
                target: None,
                at: now.to_rfc3339(),
                author: self.author.clone(),
                text: Some(text.to_string()),
                files: None,
            };
            comments::append(s.paths(), project, no, &line)?;
            comments::read(s.paths(), project, no)?
                .into_iter()
                .rev()
                .find(|c| c.id == id)
                .ok_or_else(|| invalid("追加したコメントが見つかりません"))
        })?;
        self.sync.after_save();
        Ok(comment)
    }

    pub fn create_doc(
        &self,
        project: &str,
        title: &str,
        body: &str,
        section: Option<&str>,
    ) -> AppResult<Doc> {
        let now = (self.now)();
        let doc = self.with_store(|s| {
            Self::require_project(s, project)?;
            docs::create(
                s.paths(),
                project,
                section,
                title,
                body,
                &self.author,
                now,
                now_ms(&now),
            )
        })?;
        self.sync.after_save();
        Ok(doc)
    }

    pub fn update_doc(
        &self,
        project: &str,
        id: &str,
        base_updated: Option<String>,
        title: Option<String>,
        body: Option<String>,
    ) -> AppResult<docs::Saved> {
        if title.is_none() && body.is_none() {
            return Err(invalid("題名か本文のどちらかを指定してください"));
        }
        // With the `updated` that `read_doc` gave, a newer file ends in a conflict copy. Without
        // it, the base is read now, so only edits made during this call are caught.
        let base = match base_updated {
            Some(b) => b,
            None => self.read_doc(project, id)?.updated,
        };
        self.update_doc_from(project, id, &base, title, body)
    }

    /// `update_doc` on a given base version; split out so a stale base can be tested.
    fn update_doc_from(
        &self,
        project: &str,
        id: &str,
        base_updated: &str,
        title: Option<String>,
        body: Option<String>,
    ) -> AppResult<docs::Saved> {
        let now = (self.now)();
        let saved = self.with_store(|s| {
            Self::require_project(s, project)?;
            docs::save(
                s.paths(),
                project,
                id,
                base_updated,
                docs::Edit {
                    title,
                    body,
                    ..Default::default()
                },
                &self.author,
                now,
                now_ms(&now),
            )
        })?;
        self.sync.after_save();
        Ok(saved)
    }

    fn require_project(s: &ProjectStore, project: &str) -> AppResult<()> {
        if s.summaries().iter().any(|x| x.name == project) {
            Ok(())
        } else {
            Err(project_not_found(project))
        }
    }

    /// Writes one day's patch as the server's device, under one store lock, and asks for a
    /// sync when the file changed. `build` sees the day merged across every device.
    fn write_report(
        &self,
        date: &str,
        build: impl FnOnce(&JournalDay) -> AppResult<JournalPatch>,
    ) -> AppResult<JournalDay> {
        let d = journal_auto::parse_day(date, (self.today)())?;
        let now = (self.now)();
        let (changed, day) = self.with_store(|s| {
            let patch = build(&day_of(s.paths(), d)?)?;
            let changed = journal::write_journal(s.paths(), MCP_DEVICE, d, &patch, now)?;
            Ok((changed, day_of(s.paths(), d)?))
        })?;
        if changed {
            self.sync.after_save();
        }
        Ok(day)
    }

    pub fn get_daily_report(&self, date: &str) -> AppResult<DailyReport> {
        let d = journal_auto::parse_day(date, (self.today)())?;
        self.with_store(|s| {
            let health = metrics::read_health(s.paths())?
                .into_iter()
                .find(|h| h.date == d);
            Ok(DailyReport {
                report: day_of(s.paths(), d)?,
                auto: journal_auto::auto_of(s, d)?,
                health,
            })
        })
    }

    pub fn list_daily_reports(
        &self,
        from: &str,
        to: &str,
        tag: Option<&str>,
    ) -> AppResult<Vec<ReportSummary>> {
        let (from, to) = (read_date(from)?, read_date(to)?);
        if from > to {
            return Err(invalid("from が to より後の日付です"));
        }
        self.with_store(|s| {
            let mut out: Vec<ReportSummary> = journal::read_journal(s.paths())?
                .into_iter()
                .filter(|d| d.date >= from && d.date <= to && d.is_written())
                .filter(|d| tag.is_none_or(|t| d.tags.iter().any(|x| x == t)))
                .map(ReportSummary::of)
                .collect();
            out.sort_by(|a, b| b.date.cmp(&a.date));
            Ok(out)
        })
    }

    pub fn update_daily_report(&self, date: &str, changes: ReportChanges) -> AppResult<JournalDay> {
        let patch = JournalPatch::from_json(&changes.into_map()?)?;
        self.write_report(date, |_| Ok(patch))
    }

    pub fn add_daily_report_items(
        &self,
        date: &str,
        list: ReportList,
        items: &[String],
    ) -> AppResult<JournalDay> {
        let items: Vec<String> = items
            .iter()
            .map(|i| i.trim().to_string())
            .filter(|i| !i.is_empty())
            .collect();
        if items.is_empty() {
            return Err(invalid("足す項目がありません"));
        }
        self.write_report(date, |day| {
            let mut next = list.of(day).clone();
            next.extend(items);
            let mut map = Map::new();
            map.insert(list.key().to_string(), Value::from(next));
            JournalPatch::from_json(&map)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{NaiveDateTime, TimeZone};
    use powertodo_core::domain::{Priority, TaskInput};
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[derive(Default)]
    struct Recorder(AtomicUsize);
    impl SyncRequester for Recorder {
        fn after_save(&self) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    fn today() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, 10).unwrap()
    }
    fn now() -> DateTime<FixedOffset> {
        FixedOffset::east_opt(9 * 3600)
            .unwrap()
            .with_ymd_and_hms(2026, 12, 10, 9, 0, 0)
            .unwrap()
    }
    fn clock() -> NaiveDateTime {
        now().naive_local()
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

    fn day(offset: i64) -> Option<NaiveDate> {
        Some(today() + chrono::Duration::days(offset))
    }

    struct Fixture {
        _tmp: tempfile::TempDir,
        paths: Paths,
        svc: Service,
        rec: Arc<Recorder>,
    }

    /// Project 仕事: sections A and B; #1 overdue, #2 due today (labelled x), #3 in 3 days
    /// (section A), #4 in 10 days, #5 due today but done, #6 subtask of #2.
    /// Project 家: #1 due today. Project 古い: archived.
    fn fixture() -> Fixture {
        let tmp = tempfile::tempdir().unwrap();
        let paths = Paths::new(tmp.path());
        let mut s = ProjectStore::open(paths.clone(), clock, true).unwrap();
        s.create_project("仕事", "#3b82f6").unwrap();
        s.create_project("家", "#22c55e").unwrap();
        s.add_section("仕事", "A").unwrap();
        s.add_section("仕事", "B").unwrap();
        s.add_task("仕事", input("overdue", day(-2))).unwrap();
        let mut two = input("today", day(0));
        two.labels = vec!["x".into()];
        s.add_task("仕事", two).unwrap();
        let mut three = input("soon", day(3));
        three.section = Some("A".into());
        s.add_task("仕事", three).unwrap();
        s.add_task("仕事", input("later", day(10))).unwrap();
        s.add_task("仕事", input("finished", day(0))).unwrap();
        s.complete_task("仕事", 5, true).unwrap();
        let mut sub = input("sub", None);
        sub.parent_no = Some(2);
        s.add_task("仕事", sub).unwrap();
        s.add_task("家", input("laundry", day(0))).unwrap();
        s.create_project("古い", "#999999").unwrap();
        // Start from what is on disk, as the server does after startup.
        for name in s.dirty_projects() {
            s.save(&name).unwrap();
        }
        if s.common_dirty() {
            s.save_common().unwrap();
        }
        let store: Store = Arc::new(Mutex::new(Some(s)));
        let rec = Arc::new(Recorder::default());
        let svc = Service::new(store, rec.clone(), "Claude".into()).with_clock(today, now);
        Fixture {
            _tmp: tmp,
            paths,
            svc,
            rec,
        }
    }

    fn q(view: TaskViewKind) -> TaskQuery {
        TaskQuery {
            view,
            project: None,
            section: None,
            label: None,
            include_done: false,
            limit: 100,
        }
    }

    fn titles(v: &[Task]) -> Vec<String> {
        v.iter().map(|t| t.title.clone()).collect()
    }
    fn sorted(mut v: Vec<String>) -> Vec<String> {
        v.sort();
        v
    }

    #[test]
    fn list_projects_order_sections_and_open_counts() {
        let f = fixture();
        let p = f.svc.list_projects().unwrap();
        let names: Vec<&str> = p.iter().map(|x| x.name.as_str()).collect();
        assert_eq!(names[0], "受信トレイ");
        assert!(p[0].inbox);
        let work = p.iter().find(|x| x.name == "仕事").unwrap();
        assert_eq!(work.sections, vec!["A", "B"]);
        // 6 tasks, 1 done.
        assert_eq!(work.open_tasks, 5);
        let home = p.iter().find(|x| x.name == "家").unwrap();
        assert_eq!(home.open_tasks, 1);
        assert!(home.sections.is_empty());
        let json = serde_json::to_value(work).unwrap();
        assert_eq!(json["openTasks"], 5);
    }

    #[test]
    fn archived_projects_are_listed_and_flagged() {
        let f = fixture();
        {
            let mut g = f.svc.store.lock().unwrap();
            g.as_mut()
                .unwrap()
                .set_project_archived("古い", true)
                .unwrap();
        }
        let p = f.svc.list_projects().unwrap();
        assert!(p.iter().find(|x| x.name == "古い").unwrap().archived);
    }

    #[test]
    fn views() {
        let f = fixture();
        assert_eq!(
            sorted(titles(&f.svc.list_tasks(&q(TaskViewKind::Today)).unwrap())),
            vec!["laundry", "today"]
        );
        assert_eq!(
            titles(&f.svc.list_tasks(&q(TaskViewKind::Overdue)).unwrap()),
            vec!["overdue"]
        );
        // Seven days from today: today and the task in 3 days, not 10, not overdue.
        assert_eq!(
            sorted(titles(
                &f.svc.list_tasks(&q(TaskViewKind::Upcoming)).unwrap()
            )),
            vec!["laundry", "soon", "today"]
        );
        let all = f.svc.list_tasks(&q(TaskViewKind::All)).unwrap();
        assert!(!titles(&all).contains(&"finished".to_string()));
        assert_eq!(all.len(), 6);
        let mut with_done = q(TaskViewKind::All);
        with_done.include_done = true;
        assert_eq!(f.svc.list_tasks(&with_done).unwrap().len(), 7);
    }

    #[test]
    fn filters() {
        let f = fixture();
        let mut query = q(TaskViewKind::All);
        query.project = Some("家".into());
        assert_eq!(titles(&f.svc.list_tasks(&query).unwrap()), vec!["laundry"]);

        let mut query = q(TaskViewKind::All);
        query.project = Some("仕事".into());
        query.section = Some("A".into());
        assert_eq!(titles(&f.svc.list_tasks(&query).unwrap()), vec!["soon"]);

        let mut query = q(TaskViewKind::All);
        query.label = Some("x".into());
        assert_eq!(titles(&f.svc.list_tasks(&query).unwrap()), vec!["today"]);
    }

    #[test]
    fn unknown_project_section_label_are_not_found() {
        let f = fixture();
        let mut query = q(TaskViewKind::All);
        query.project = Some("ない".into());
        let e = f.svc.list_tasks(&query).unwrap_err();
        assert_eq!(e.to_string(), "プロジェクト「ない」が見つかりません");
        assert!(matches!(e, AppError::NotFound { .. }));

        let mut query = q(TaskViewKind::All);
        query.project = Some("仕事".into());
        query.section = Some("Z".into());
        assert_eq!(
            f.svc.list_tasks(&query).unwrap_err().to_string(),
            "セクション「Z」が見つかりません"
        );

        let mut query = q(TaskViewKind::All);
        query.label = Some("nolabel".into());
        assert_eq!(
            f.svc.list_tasks(&query).unwrap_err().to_string(),
            "ラベル「nolabel」が見つかりません"
        );
    }

    #[test]
    fn archived_project_is_not_found_for_list_tasks() {
        let f = fixture();
        {
            let mut g = f.svc.store.lock().unwrap();
            g.as_mut()
                .unwrap()
                .set_project_archived("古い", true)
                .unwrap();
        }
        let mut query = q(TaskViewKind::All);
        query.project = Some("古い".into());
        assert!(matches!(
            f.svc.list_tasks(&query),
            Err(AppError::NotFound { .. })
        ));
    }

    #[test]
    fn limit_is_applied_and_clamped() {
        let f = fixture();
        let mut query = q(TaskViewKind::All);
        query.limit = 2;
        assert_eq!(f.svc.list_tasks(&query).unwrap().len(), 2);
        query.limit = 0;
        assert_eq!(f.svc.list_tasks(&query).unwrap().len(), 1);
    }

    #[test]
    fn search() {
        let f = fixture();
        let hits = f.svc.search_tasks("laundry", false, 10).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].task.title, "laundry");
        assert!(
            f.svc
                .search_tasks("finished", false, 10)
                .unwrap()
                .is_empty()
        );
        assert_eq!(f.svc.search_tasks("finished", true, 10).unwrap().len(), 1);
    }

    #[test]
    fn get_task_with_subtasks_and_comments() {
        let f = fixture();
        let line = Line {
            id: comments::new_id(1_000),
            op: Op::Add,
            target: None,
            at: now().to_rfc3339(),
            author: "Claude".into(),
            text: Some("hello".into()),
            files: None,
        };
        comments::append(&f.paths, "仕事", 2, &line).unwrap();
        let d = f.svc.get_task("仕事", 2).unwrap();
        assert_eq!(d.task.title, "today");
        assert_eq!(titles(&d.subtasks), vec!["sub"]);
        assert_eq!(d.comments.len(), 1);
        assert_eq!(d.comments[0].text, "hello");
        let none = f.svc.get_task("仕事", 1).unwrap();
        assert!(none.subtasks.is_empty() && none.comments.is_empty());
    }

    #[test]
    fn get_task_unknown_no_is_not_found() {
        let f = fixture();
        let e = f.svc.get_task("仕事", 99).unwrap_err();
        assert_eq!(e.to_string(), "タスク 仕事 #99 が見つかりません");
        assert!(matches!(e, AppError::NotFound { .. }));
        assert!(matches!(
            f.svc.get_task("ない", 1),
            Err(AppError::NotFound { .. })
        ));
    }

    #[test]
    fn docs_list_filter_and_read() {
        let f = fixture();
        let a = docs::create(
            &f.paths,
            "仕事",
            Some("A"),
            "in A",
            "body A",
            "Claude",
            now(),
            1_000,
        )
        .unwrap();
        docs::create(
            &f.paths,
            "仕事",
            None,
            "whole",
            "body W",
            "Claude",
            now(),
            2_000,
        )
        .unwrap();
        assert_eq!(f.svc.list_docs("仕事", None).unwrap().len(), 2);
        let only_a = f.svc.list_docs("仕事", Some("A")).unwrap();
        assert_eq!(only_a.len(), 1);
        assert_eq!(only_a[0].title, "in A");
        let d = f.svc.read_doc("仕事", &a.id).unwrap();
        assert_eq!(d.body.trim(), "body A");
        assert!(matches!(
            f.svc.read_doc("仕事", "0000000000000-0000000000000000"),
            Err(AppError::NotFound { .. })
        ));
        assert!(matches!(
            f.svc.list_docs("ない", None),
            Err(AppError::NotFound { .. })
        ));
    }

    #[test]
    fn upcoming_is_in_day_order() {
        let f = fixture();
        // No sorting here: the service must already return day order.
        let dues: Vec<_> = f
            .svc
            .list_tasks(&q(TaskViewKind::Upcoming))
            .unwrap()
            .iter()
            .map(|t| t.due)
            .collect();
        assert_eq!(dues, vec![day(0), day(0), day(3)]);
    }

    #[test]
    fn get_task_subtasks_keep_their_order() {
        let f = fixture();
        {
            let mut g = f.svc.store.lock().unwrap();
            let mut second = input("sub2", None);
            second.parent_no = Some(2);
            g.as_mut().unwrap().add_task("仕事", second).unwrap();
        }
        let d = f.svc.get_task("仕事", 2).unwrap();
        assert_eq!(titles(&d.subtasks), vec!["sub", "sub2"]);
    }

    #[test]
    fn get_task_reports_a_load_error_as_itself() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = Paths::new(tmp.path());
        {
            let mut s = ProjectStore::open(paths.clone(), clock, true).unwrap();
            s.create_project("壊れ", "#3b82f6").unwrap();
            for name in s.dirty_projects() {
                s.save(&name).unwrap();
            }
        }
        std::fs::write(paths.project("壊れ").unwrap(), b"not an xlsx").unwrap();
        let s = ProjectStore::open(paths, clock, false).unwrap();
        assert!(
            s.summaries()
                .iter()
                .any(|p| p.name == "壊れ" && p.load_error.is_some())
        );
        let svc = Service::new(
            Arc::new(Mutex::new(Some(s))),
            Arc::new(Recorder::default()),
            "Claude".into(),
        );
        let e = svc.get_task("壊れ", 1).unwrap_err();
        assert!(!matches!(e, AppError::NotFound { .. }), "{e:?}");
        assert!(!e.to_string().contains("見つかりません"), "{e}");
    }

    // ---- write side ----

    /// What a fresh open of the data folder sees.
    fn reopened(f: &Fixture) -> ProjectStore {
        ProjectStore::open(f.paths.clone(), clock, false).unwrap()
    }

    fn task_on_disk(f: &Fixture, project: &str, no: u32) -> Task {
        reopened(f)
            .view(project)
            .unwrap()
            .tasks
            .into_iter()
            .find(|t| t.no == no)
            .unwrap()
    }

    /// Nothing dirty in memory, one sync request, and the disk agrees.
    fn assert_saved(f: &Fixture, requests: usize) {
        let g = f.svc.store.lock().unwrap();
        let s = g.as_ref().unwrap();
        assert!(s.dirty_projects().is_empty(), "{:?}", s.dirty_projects());
        assert!(!s.common_dirty());
        assert_eq!(f.rec.0.load(Ordering::SeqCst), requests);
    }

    fn add(text: &str) -> AddTask {
        AddTask {
            text: text.into(),
            project: None,
            section: None,
            parent_no: None,
            note: None,
        }
    }

    #[test]
    fn add_task_plain_text_goes_to_the_inbox() {
        let f = fixture();
        let t = f.svc.add_task(add("牛乳を買う")).unwrap();
        assert_eq!(t.project, INBOX);
        assert_eq!(t.title, "牛乳を買う");
        assert_saved(&f, 1);
        assert_eq!(task_on_disk(&f, INBOX, t.no).title, "牛乳を買う");
    }

    #[test]
    fn add_task_parses_project_due_priority_label() {
        let f = fixture();
        let t = f.svc.add_task(add("#仕事 報告書 明日 p1 @電話")).unwrap();
        assert_eq!(t.project, "仕事");
        assert_eq!(t.title, "報告書");
        assert_eq!(t.due, day(1));
        assert_eq!(t.priority, Priority(1));
        assert_eq!(t.labels, vec!["電話"]);
        assert_saved(&f, 1);
        assert_eq!(task_on_disk(&f, "仕事", t.no).labels, vec!["電話"]);
    }

    #[test]
    fn add_task_in_project_section_under_a_parent_with_a_note() {
        let f = fixture();
        let mut req = add("下書き");
        req.project = Some("仕事".into());
        req.section = Some("A".into());
        req.parent_no = Some(3);
        req.note = Some("メモです".into());
        let t = f.svc.add_task(req).unwrap();
        assert_eq!(t.project, "仕事");
        assert_eq!(t.category.as_deref(), Some("A"));
        assert_eq!(t.parent_no, Some(3));
        assert_eq!(t.note.as_deref(), Some("メモです"));
        assert_saved(&f, 1);
        let disk = task_on_disk(&f, "仕事", t.no);
        assert_eq!(disk.note.as_deref(), Some("メモです"));
        assert_eq!(disk.parent_no, Some(3));
    }

    #[test]
    fn add_task_empty_text_is_invalid() {
        let f = fixture();
        for text in ["", "   "] {
            let e = f.svc.add_task(add(text)).unwrap_err();
            assert!(matches!(e, AppError::Invalid { .. }));
            assert_eq!(e.to_string(), "タスクの名前が空です");
        }
        assert_saved(&f, 0);
    }

    #[test]
    fn update_task_each_field() {
        let f = fixture();
        let t = f
            .svc
            .update_task(
                "仕事",
                4,
                TaskChanges {
                    title: Some("new".into()),
                    due: Some("2027-01-05".into()),
                    due_time: Some("09:30".into()),
                    start: Some("2027-01-01".into()),
                    priority: Some(1),
                    labels: Some(vec!["a".into(), "b".into()]),
                    note: Some("n".into()),
                    rrule: Some("FREQ=WEEKLY".into()),
                    clear: vec![],
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(t.title, "new");
        assert_eq!(t.due, NaiveDate::from_ymd_opt(2027, 1, 5));
        assert_eq!(t.due_time, NaiveTime::from_hms_opt(9, 30, 0));
        assert_eq!(t.start, NaiveDate::from_ymd_opt(2027, 1, 1));
        assert_eq!(t.priority, Priority(1));
        assert_eq!(t.labels, vec!["a", "b"]);
        assert_eq!(t.note.as_deref(), Some("n"));
        assert_eq!(t.rrule.as_deref(), Some("FREQ=WEEKLY"));
        assert_saved(&f, 1);
        let disk = task_on_disk(&f, "仕事", 4);
        assert_eq!(disk.title, "new");
        assert_eq!(disk.labels, vec!["a", "b"]);
        assert_eq!(disk.due, NaiveDate::from_ymd_opt(2027, 1, 5));
    }

    #[test]
    fn clear_empties_a_field_and_leaving_it_out_keeps_it() {
        let f = fixture();
        // Task 2 has a due date and the label x.
        let kept = f
            .svc
            .update_task(
                "仕事",
                2,
                TaskChanges {
                    title: Some("renamed".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(kept.due, day(0));
        assert_eq!(kept.labels, vec!["x"]);
        let cleared = f
            .svc
            .update_task(
                "仕事",
                2,
                TaskChanges {
                    clear: vec!["due".into(), "labels".into()],
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(cleared.due, None);
        assert!(cleared.labels.is_empty());
        assert_eq!(cleared.title, "renamed");
        let disk = task_on_disk(&f, "仕事", 2);
        assert_eq!(disk.due, None);
        assert!(disk.labels.is_empty());
    }

    #[test]
    fn weight_and_estimate_are_stored_shown_and_cleared() {
        let f = fixture();
        let t = f
            .svc
            .update_task(
                "仕事",
                2,
                TaskChanges {
                    weight: Some(4),
                    estimate_minutes: Some(45),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(t.weight, Some(4));
        assert_eq!(t.estimate_minutes, Some(45));
        let json = serde_json::to_value(&f.svc.get_task("仕事", 2).unwrap().task).unwrap();
        assert_eq!(json["weight"], 4);
        assert_eq!(json["estimateMinutes"], 45);
        let disk = task_on_disk(&f, "仕事", 2);
        assert_eq!(disk.weight, Some(4));
        assert_eq!(disk.estimate_minutes, Some(45));
        let cleared = f
            .svc
            .update_task(
                "仕事",
                2,
                TaskChanges {
                    clear: vec!["weight".into(), "estimate_minutes".into()],
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(cleared.weight, None);
        assert_eq!(cleared.estimate_minutes, None);
        let disk = task_on_disk(&f, "仕事", 2);
        assert_eq!(disk.weight, None);
        assert_eq!(disk.estimate_minutes, None);
    }

    #[test]
    fn weight_and_estimate_out_of_range_are_refused() {
        let f = fixture();
        let cases = [
            (
                TaskChanges {
                    weight: Some(9),
                    ..Default::default()
                },
                "weight は 1〜5 です",
            ),
            (
                TaskChanges {
                    weight: Some(0),
                    ..Default::default()
                },
                "weight は 1〜5 です",
            ),
            (
                TaskChanges {
                    estimate_minutes: Some(0),
                    ..Default::default()
                },
                "estimate_minutes は 1〜1440 です",
            ),
            (
                TaskChanges {
                    estimate_minutes: Some(1441),
                    ..Default::default()
                },
                "estimate_minutes は 1〜1440 です",
            ),
        ];
        for (changes, expected) in cases {
            let e = f.svc.update_task("仕事", 2, changes).unwrap_err();
            assert!(matches!(e, AppError::Invalid { .. }), "{e:?}");
            assert!(e.to_string().contains(expected), "{e} vs {expected}");
        }
        assert_saved(&f, 0);
    }

    #[test]
    fn update_task_rejects_bad_input_and_changes_nothing() {
        let f = fixture();
        let before = task_on_disk(&f, "仕事", 2);
        let cases: Vec<(TaskChanges, &str)> = vec![
            (
                TaskChanges {
                    title: Some("changed".into()),
                    due: Some("2027-13-40".into()),
                    ..Default::default()
                },
                "期限は YYYY-MM-DD",
            ),
            (
                TaskChanges {
                    start: Some("soon".into()),
                    ..Default::default()
                },
                "開始日は YYYY-MM-DD",
            ),
            (
                TaskChanges {
                    due_time: Some("25:00".into()),
                    ..Default::default()
                },
                "時刻は HH:MM",
            ),
            (
                TaskChanges {
                    priority: Some(5),
                    ..Default::default()
                },
                "優先度は 1〜4",
            ),
            (
                TaskChanges {
                    priority: Some(0),
                    ..Default::default()
                },
                "優先度は 1〜4",
            ),
            (
                TaskChanges {
                    rrule: Some("EVERY OTHER BLUE MOON".into()),
                    ..Default::default()
                },
                "繰り返しの書き方が正しくありません",
            ),
            (
                TaskChanges {
                    clear: vec!["title".into()],
                    ..Default::default()
                },
                "clear に指定できない項目です: title",
            ),
            (
                TaskChanges {
                    due: Some("2027-01-05".into()),
                    clear: vec!["due".into()],
                    ..Default::default()
                },
                "due は設定と clear を同時に指定できません",
            ),
        ];
        for (changes, expected) in cases {
            let e = f.svc.update_task("仕事", 2, changes).unwrap_err();
            assert!(matches!(e, AppError::Invalid { .. }), "{e:?}");
            assert!(e.to_string().contains(expected), "{e} vs {expected}");
        }
        assert_eq!(task_on_disk(&f, "仕事", 2), before);
        assert_eq!(f.svc.get_task("仕事", 2).unwrap().task, before);
        assert_saved(&f, 0);
    }

    #[test]
    fn update_task_rejects_an_empty_title_and_a_dead_rrule() {
        let f = fixture();
        let before = task_on_disk(&f, "仕事", 2);
        for (changes, expected) in [
            (
                TaskChanges {
                    title: Some("  ".into()),
                    due: Some("2027-01-05".into()),
                    ..Default::default()
                },
                "タスクの名前が空です",
            ),
            (
                TaskChanges {
                    rrule: Some("FREQ=WEEKLY;BYDAY=MO;UNTIL=20261211T000000Z".into()),
                    ..Default::default()
                },
                "繰り返しに今日以降の回がありません",
            ),
        ] {
            let e = f.svc.update_task("仕事", 2, changes).unwrap_err();
            assert!(matches!(e, AppError::Invalid { .. }), "{e:?}");
            assert_eq!(e.to_string(), expected);
        }
        assert_eq!(task_on_disk(&f, "仕事", 2), before);
        assert_saved(&f, 0);
    }

    #[test]
    fn a_held_dirty_project_does_not_block_writes_to_another() {
        let f = fixture();
        // 仕事: unsaved edit, then the file changes behind the store; the first write holds it.
        f.svc
            .store
            .lock()
            .unwrap()
            .as_mut()
            .unwrap()
            .add_task("仕事", input("unsaved", None))
            .unwrap();
        let outside = replace_file_behind_the_store(&f);
        assert!(matches!(
            f.svc.complete_task("仕事", 1, true),
            Err(AppError::Locked { .. })
        ));
        assert_eq!(f.rec.0.load(Ordering::SeqCst), 0);
        let mut req = add("牛乳");
        req.project = Some("家".into());
        let t = f.svc.add_task(req).unwrap();
        assert_eq!(t.project, "家");
        assert_eq!(f.rec.0.load(Ordering::SeqCst), 1);
        assert_eq!(task_on_disk(&f, "家", t.no).title, "牛乳");
        let g = f.svc.store.lock().unwrap();
        let s = g.as_ref().unwrap();
        assert!(s.is_held("仕事"));
        assert_eq!(s.dirty_projects(), vec!["仕事".to_string()]);
        drop(g);
        assert_eq!(
            std::fs::read(f.paths.project("仕事").unwrap()).unwrap(),
            outside
        );
    }

    #[test]
    fn complete_and_undo() {
        let f = fixture();
        let c = f.svc.complete_task("仕事", 4, true).unwrap();
        assert_eq!(c.task.progress, 100);
        assert!(!c.advanced);
        assert_eq!(c.next_due, None);
        assert!(c.warnings.is_empty());
        assert_saved(&f, 1);
        assert_eq!(task_on_disk(&f, "仕事", 4).progress, 100);
        let u = f.svc.complete_task("仕事", 4, false).unwrap();
        assert_eq!(u.task.progress, 0);
        assert!(!u.advanced);
        assert_saved(&f, 2);
        assert_eq!(task_on_disk(&f, "仕事", 4).progress, 0);
    }

    #[test]
    fn completing_a_daily_task_advances_it() {
        let f = fixture();
        f.svc
            .update_task(
                "仕事",
                2,
                TaskChanges {
                    rrule: Some("FREQ=DAILY".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        let c = f.svc.complete_task("仕事", 2, true).unwrap();
        assert!(c.advanced);
        assert_eq!(c.next_due, day(1));
        assert_eq!(c.task.progress, 0);
        assert_saved(&f, 2);
        let disk = task_on_disk(&f, "仕事", 2);
        assert_eq!(disk.due, day(1));
        assert_eq!(disk.progress, 0);
        let json = serde_json::to_value(&c).unwrap();
        assert_eq!(json["advanced"], true);
        assert!(json["nextDue"].is_string());
    }

    /// Replaces `仕事`'s file with a different valid book, as Excel or a sync would.
    fn replace_file_behind_the_store(f: &Fixture) -> Vec<u8> {
        let other = tempfile::tempdir().unwrap();
        let mut o = ProjectStore::open(Paths::new(other.path()), clock, true).unwrap();
        o.create_project("仕事", "#3b82f6").unwrap();
        o.add_task("仕事", input("from outside", day(5))).unwrap();
        o.save("仕事").unwrap();
        let src = Paths::new(other.path()).project("仕事").unwrap();
        let dst = f.paths.project("仕事").unwrap();
        std::fs::copy(src, &dst).unwrap();
        std::fs::read(dst).unwrap()
    }

    #[test]
    fn a_clean_project_changed_on_disk_is_reloaded_then_edited() {
        let f = fixture();
        replace_file_behind_the_store(&f);
        let t = f
            .svc
            .update_task(
                "仕事",
                1,
                TaskChanges {
                    title: Some("edited".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        // Task 1 of the outside book, edited; the outside book's content survived the save.
        assert_eq!(t.title, "edited");
        let disk = reopened(&f).view("仕事").unwrap();
        assert_eq!(disk.tasks.len(), 1);
        assert_eq!(disk.tasks[0].title, "edited");
        assert_saved(&f, 1);
    }

    #[test]
    fn a_held_project_is_refused_and_the_file_is_untouched() {
        let f = fixture();
        let outside = replace_file_behind_the_store(&f);
        f.svc.store.lock().unwrap().as_mut().unwrap().hold("仕事");
        let e = f
            .svc
            .update_task(
                "仕事",
                1,
                TaskChanges {
                    title: Some("edited".into()),
                    ..Default::default()
                },
            )
            .unwrap_err();
        assert!(matches!(e, AppError::Locked { .. }));
        assert_eq!(
            e.to_string(),
            "「仕事」はほかの場所で変更されています。PowerToDo のアプリで確かめてください"
        );
        assert_eq!(
            std::fs::read(f.paths.project("仕事").unwrap()).unwrap(),
            outside
        );
        assert_eq!(f.rec.0.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn unsaved_edits_and_an_outside_change_hold_the_project_instead_of_overwriting() {
        let f = fixture();
        // An unsaved edit in memory, then the file changes behind the store.
        f.svc
            .store
            .lock()
            .unwrap()
            .as_mut()
            .unwrap()
            .add_task("仕事", input("unsaved", None))
            .unwrap();
        let outside = replace_file_behind_the_store(&f);
        let e = f
            .svc
            .update_task(
                "仕事",
                1,
                TaskChanges {
                    title: Some("edited".into()),
                    ..Default::default()
                },
            )
            .unwrap_err();
        assert!(matches!(e, AppError::Locked { .. }));
        assert_eq!(
            std::fs::read(f.paths.project("仕事").unwrap()).unwrap(),
            outside
        );
        assert!(
            f.svc
                .store
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .is_held("仕事")
        );
        // A later write is refused up front.
        assert!(matches!(
            f.svc.complete_task("仕事", 1, true),
            Err(AppError::Locked { .. })
        ));
    }

    #[test]
    fn add_comment_by_claude_shows_in_get_task() {
        let f = fixture();
        let c = f.svc.add_comment("仕事", 2, "  進めます  ").unwrap();
        assert_eq!(c.author, "Claude");
        assert_eq!(c.text, "進めます");
        let d = f.svc.get_task("仕事", 2).unwrap();
        assert_eq!(d.comments.len(), 1);
        assert_eq!(d.comments[0].id, c.id);
        assert_eq!(f.rec.0.load(Ordering::SeqCst), 1);
        assert_eq!(
            comments::read(&f.paths, "仕事", 2).unwrap()[0].text,
            "進めます"
        );
    }

    #[test]
    fn add_comment_rejects_empty_text_and_unknown_tasks() {
        let f = fixture();
        let e = f.svc.add_comment("仕事", 2, "  ").unwrap_err();
        assert!(matches!(e, AppError::Invalid { .. }));
        assert_eq!(e.to_string(), "コメントが空です");
        assert!(matches!(
            f.svc.add_comment("仕事", 99, "x"),
            Err(AppError::NotFound { .. })
        ));
        assert!(matches!(
            f.svc.add_comment("ない", 1, "x"),
            Err(AppError::NotFound { .. })
        ));
        assert_eq!(f.rec.0.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn create_doc_then_read_doc() {
        let f = fixture();
        let d = f
            .svc
            .create_doc("仕事", "議事録", "本文", Some("A"))
            .unwrap();
        assert_eq!(d.author, "Claude");
        assert_eq!(d.section.as_deref(), Some("A"));
        assert_eq!(f.rec.0.load(Ordering::SeqCst), 1);
        let r = f.svc.read_doc("仕事", &d.id).unwrap();
        assert_eq!(r.title, "議事録");
        assert_eq!(r.body.trim(), "本文");
        assert!(matches!(
            f.svc.create_doc("ない", "t", "b", None),
            Err(AppError::NotFound { .. })
        ));
    }

    #[test]
    fn update_doc_writes_and_a_stale_base_conflicts() {
        let f = fixture();
        let d = f.svc.create_doc("仕事", "t", "v1", None).unwrap();
        let later = now() + chrono::Duration::minutes(5);
        let saved = f
            .svc
            .update_doc("仕事", &d.id, None, None, Some("v2".into()))
            .unwrap();
        let docs::Saved::Written(w) = saved else {
            panic!("expected written, got {saved:?}")
        };
        assert_eq!(w.body.trim(), "v2");
        assert_eq!(w.title, "t");
        // Another writer saves with a newer `updated`.
        let current = docs::read(&f.paths, "仕事", &d.id).unwrap();
        docs::save(
            &f.paths,
            "仕事",
            &d.id,
            &current.updated,
            docs::Edit {
                body: Some("v3".into()),
                ..Default::default()
            },
            "someone",
            later,
            9_000_000_000_000,
        )
        .unwrap();
        // An update that was based on the version before that conflicts.
        let stale = f
            .svc
            .update_doc_from("仕事", &d.id, &current.updated, None, Some("mine".into()))
            .unwrap();
        let docs::Saved::Conflict { doc, copy } = stale else {
            panic!("expected conflict, got {stale:?}")
        };
        assert_eq!(doc.body.trim(), "v3");
        assert_eq!(copy.body.trim(), "mine");
        assert_eq!(f.svc.read_doc("仕事", &d.id).unwrap().body.trim(), "v3");
    }

    #[test]
    fn update_doc_with_the_read_base_conflicts_when_the_doc_changed_since() {
        let f = fixture();
        let d = f.svc.create_doc("仕事", "t", "v1", None).unwrap();
        // The agent reads the doc, then someone else edits it.
        let read = f.svc.read_doc("仕事", &d.id).unwrap();
        let later = now() + chrono::Duration::minutes(5);
        docs::save(
            &f.paths,
            "仕事",
            &d.id,
            &read.updated,
            docs::Edit {
                body: Some("theirs".into()),
                ..Default::default()
            },
            "someone",
            later,
            9_000_000_000_000,
        )
        .unwrap();
        let before = docs::list(&f.paths, "仕事").unwrap().len();
        let r = f
            .svc
            .update_doc(
                "仕事",
                &d.id,
                Some(read.updated.clone()),
                None,
                Some("mine".into()),
            )
            .unwrap();
        let docs::Saved::Conflict { doc, copy } = r else {
            panic!("expected conflict, got {r:?}")
        };
        assert_eq!(doc.body.trim(), "theirs");
        assert_eq!(copy.body.trim(), "mine");
        assert_eq!(f.svc.read_doc("仕事", &d.id).unwrap().body.trim(), "theirs");
        assert_eq!(docs::list(&f.paths, "仕事").unwrap().len(), before + 1);
    }

    #[test]
    fn update_doc_without_title_or_body_is_refused() {
        let f = fixture();
        let d = f.svc.create_doc("仕事", "t", "v1", None).unwrap();
        let after_create = f.rec.0.load(Ordering::SeqCst);
        let e = f
            .svc
            .update_doc("仕事", &d.id, None, None, None)
            .unwrap_err();
        assert!(matches!(e, AppError::Invalid { .. }));
        assert_eq!(e.to_string(), "題名か本文のどちらかを指定してください");
        assert_eq!(f.svc.read_doc("仕事", &d.id).unwrap().body.trim(), "v1");
        assert_eq!(f.rec.0.load(Ordering::SeqCst), after_create);
    }

    /// A store where 壊れ.xlsx is not a workbook.
    fn broken_fixture() -> Fixture {
        let tmp = tempfile::tempdir().unwrap();
        let paths = Paths::new(tmp.path());
        let mut s = ProjectStore::open(paths.clone(), clock, true).unwrap();
        s.create_project("仕事", "#3b82f6").unwrap();
        s.create_project("壊れ", "#999999").unwrap();
        s.add_task("仕事", input("ok", day(0))).unwrap();
        for name in s.dirty_projects() {
            s.save(&name).unwrap();
        }
        if s.common_dirty() {
            s.save_common().unwrap();
        }
        drop(s);
        std::fs::write(paths.project("壊れ").unwrap(), "ただのテキスト").unwrap();
        let s = ProjectStore::open(paths.clone(), clock, true).unwrap();
        let rec = Arc::new(Recorder::default());
        let svc = Service::new(Arc::new(Mutex::new(Some(s))), rec.clone(), "Claude".into())
            .with_clock(today, now);
        Fixture {
            _tmp: tmp,
            paths,
            svc,
            rec,
        }
    }

    #[test]
    fn a_project_that_failed_to_load_is_reported() {
        let f = broken_fixture();
        let ps = f.svc.list_projects().unwrap();
        let broken = ps.iter().find(|p| p.name == "壊れ").unwrap();
        assert!(broken.load_error.is_some());
        assert!(
            ps.iter()
                .find(|p| p.name == "仕事")
                .unwrap()
                .load_error
                .is_none()
        );
        let json = serde_json::to_value(&ps).unwrap();
        assert!(json.to_string().contains("loadError"));
        assert!(
            !json[ps.iter().position(|p| p.name == "仕事").unwrap()]
                .to_string()
                .contains("loadError")
        );

        let all = f.svc.list_tasks(&q(TaskViewKind::All)).unwrap();
        assert_eq!(titles(&all), vec!["ok"]);
        assert_eq!(all.warnings.len(), 1);
        assert!(all.warnings[0].starts_with("プロジェクト「壊れ」を読み込めませんでした: "));
        let json = serde_json::to_value(&all).unwrap();
        assert_eq!(json["tasks"].as_array().unwrap().len(), 1);
        assert_eq!(json["warnings"].as_array().unwrap().len(), 1);

        let mut query = q(TaskViewKind::All);
        query.project = Some("仕事".into());
        let ok = f.svc.list_tasks(&query).unwrap();
        assert!(ok.warnings.is_empty());
        assert!(serde_json::to_value(&ok).unwrap().get("warnings").is_none());
        query.project = Some("壊れ".into());
        assert!(f.svc.list_tasks(&query).is_err());
    }

    #[test]
    fn closed_store_is_invalid() {
        let svc = Service::new(
            Arc::new(Mutex::new(None)),
            Arc::new(Recorder::default()),
            "Claude".into(),
        );
        let e = svc.list_projects().unwrap_err();
        assert!(matches!(e, AppError::Invalid { .. }));
        assert_eq!(e.to_string(), "データフォルダを開いていません");
    }

    #[test]
    fn view_kind_deserializes_snake_case() {
        let k: TaskViewKind = serde_json::from_str("\"overdue\"").unwrap();
        assert_eq!(k, TaskViewKind::Overdue);
    }

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }
    fn ago(n: i64) -> String {
        (today() - chrono::Duration::days(n))
            .format("%Y-%m-%d")
            .to_string()
    }
    fn syncs(f: &Fixture) -> usize {
        f.rec.0.load(Ordering::SeqCst)
    }

    #[test]
    fn get_daily_report_returns_written_fields_and_the_next_days_tasks() {
        let f = fixture();
        let changes = ReportChanges {
            notes: Some(s(&["資料を見た"])),
            ..ReportChanges::default()
        };
        f.svc.update_daily_report(&ago(1), changes).unwrap();
        let r = f.svc.get_daily_report(&ago(1)).unwrap();
        assert_eq!(r.report.notes, ["資料を見た"]);
        let tomorrow = sorted(titles(&r.auto.tomorrow));
        assert!(tomorrow.contains(&"today".to_string()), "{tomorrow:?}");
        assert!(tomorrow.contains(&"laundry".to_string()), "{tomorrow:?}");
        assert!(r.health.is_none());
        assert!(f.paths.journal_dir().join("mcp.jsonl").is_file());
    }

    #[test]
    fn a_future_date_is_refused_by_every_date_tool() {
        let f = fixture();
        let future = (today() + chrono::Duration::days(1))
            .format("%Y-%m-%d")
            .to_string();
        assert!(f.svc.get_daily_report(&future).is_err());
        let changes = ReportChanges {
            rating: Some(3),
            ..ReportChanges::default()
        };
        assert!(f.svc.update_daily_report(&future, changes).is_err());
        assert!(
            f.svc
                .add_daily_report_items(&future, ReportList::Notes, &s(&["a"]))
                .is_err()
        );
        assert!(!f.paths.journal_dir().join("mcp.jsonl").exists());
        assert_eq!(syncs(&f), 0);
    }

    #[test]
    fn update_changes_only_the_given_fields_and_replaces_lists() {
        let f = fixture();
        let first = ReportChanges {
            notes: Some(s(&["a", "b"])),
            learned: Some("わかった".into()),
            ..ReportChanges::default()
        };
        f.svc.update_daily_report(&ago(0), first).unwrap();
        let second = ReportChanges {
            rating: Some(4),
            notes: Some(s(&["c"])),
            ..ReportChanges::default()
        };
        let day = f.svc.update_daily_report(&ago(0), second).unwrap();
        assert_eq!(day.rating, Some(4));
        assert_eq!(day.notes, ["c"]);
        assert_eq!(day.learned, "わかった");
    }

    #[test]
    fn clear_empties_a_field_and_bad_updates_are_refused() {
        let f = fixture();
        let first = ReportChanges {
            rating: Some(2),
            learned: Some("x".into()),
            ..ReportChanges::default()
        };
        f.svc.update_daily_report(&ago(0), first).unwrap();
        let clear = ReportChanges {
            clear: s(&["learned", "rating"]),
            ..ReportChanges::default()
        };
        let day = f.svc.update_daily_report(&ago(0), clear).unwrap();
        assert_eq!((day.rating, day.learned.as_str()), (None, ""));

        let unknown = ReportChanges {
            clear: s(&["mood"]),
            ..ReportChanges::default()
        };
        assert!(f.svc.update_daily_report(&ago(0), unknown).is_err());
        assert!(
            f.svc
                .update_daily_report(&ago(0), ReportChanges::default())
                .is_err()
        );
        let out_of_range = ReportChanges {
            rating: Some(6),
            ..ReportChanges::default()
        };
        assert!(f.svc.update_daily_report(&ago(0), out_of_range).is_err());
    }

    #[test]
    fn a_field_both_set_and_cleared_is_refused() {
        let f = fixture();
        let both = ReportChanges {
            learned: Some("a".into()),
            clear: s(&["learned"]),
            ..ReportChanges::default()
        };
        assert!(f.svc.update_daily_report(&ago(0), both).is_err());
        assert!(!f.paths.journal_dir().join("mcp.jsonl").exists());
    }

    #[test]
    fn an_unchanged_update_does_not_request_sync() {
        let f = fixture();
        let changes = || ReportChanges {
            consult: Some(s(&["見積もりの相談"])),
            ..ReportChanges::default()
        };
        f.svc.update_daily_report(&ago(0), changes()).unwrap();
        f.svc.update_daily_report(&ago(0), changes()).unwrap();
        assert_eq!(syncs(&f), 1);
    }

    #[test]
    fn add_items_appends_to_the_list_merged_from_every_device() {
        let f = fixture();
        let mut patch = serde_json::Map::new();
        patch.insert("notes".into(), serde_json::json!(["x"]));
        let patch = JournalPatch::from_json(&patch).unwrap();
        let d = today();
        journal::write_journal(&f.paths, "dev-a", d, &patch, now()).unwrap();

        let day = f
            .svc
            .add_daily_report_items(&ago(0), ReportList::Notes, &s(&["y"]))
            .unwrap();
        assert_eq!(day.notes, ["x", "y"]);
        assert_eq!(syncs(&f), 1);
    }

    #[test]
    fn blank_items_are_dropped_and_all_blank_is_refused() {
        let f = fixture();
        let day = f
            .svc
            .add_daily_report_items(&ago(0), ReportList::Concerns, &s(&[" a ", "  ", "b"]))
            .unwrap();
        assert_eq!(day.concerns, ["a", "b"]);
        assert!(
            f.svc
                .add_daily_report_items(&ago(0), ReportList::Concerns, &s(&["  ", ""]))
                .is_err()
        );
        assert_eq!(syncs(&f), 1);
    }

    #[test]
    fn list_filters_by_range_and_tag_newest_first() {
        let f = fixture();
        let up = |n: i64, c: ReportChanges| f.svc.update_daily_report(&ago(n), c).unwrap();
        up(
            5,
            ReportChanges {
                tags: Some(s(&["会議"])),
                learned: Some("一行目\n二行目".into()),
                ..ReportChanges::default()
            },
        );
        up(
            3,
            ReportChanges {
                notes: Some(s(&["a", "b"])),
                ..ReportChanges::default()
            },
        );
        up(
            1,
            ReportChanges {
                rating: Some(5),
                ..ReportChanges::default()
            },
        );
        // Written, then emptied: not a written day.
        up(
            2,
            ReportChanges {
                rating: Some(1),
                ..ReportChanges::default()
            },
        );
        up(
            2,
            ReportChanges {
                clear: s(&["rating"]),
                ..ReportChanges::default()
            },
        );

        let all = f.svc.list_daily_reports(&ago(6), &ago(0), None).unwrap();
        let dates: Vec<String> = all.iter().map(|r| r.date.to_string()).collect();
        assert_eq!(dates, [ago(1), ago(3), ago(5)]);
        assert_eq!(all[1].notes, 2);
        assert_eq!(all[2].learned_first_line, "一行目");

        let tagged = f
            .svc
            .list_daily_reports(&ago(6), &ago(0), Some("会議"))
            .unwrap();
        assert_eq!(tagged.len(), 1);
        let narrow = f.svc.list_daily_reports(&ago(4), &ago(2), None).unwrap();
        assert_eq!(narrow.len(), 1);
        let future_to = (today() + chrono::Duration::days(30))
            .format("%Y-%m-%d")
            .to_string();
        assert_eq!(
            f.svc
                .list_daily_reports(&ago(6), &future_to, None)
                .unwrap()
                .len(),
            3
        );
        assert!(f.svc.list_daily_reports(&ago(0), &ago(6), None).is_err());
        assert!(f.svc.list_daily_reports("bad", &ago(0), None).is_err());
    }
}

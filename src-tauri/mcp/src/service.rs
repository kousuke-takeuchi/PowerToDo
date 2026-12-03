//! The tools' logic over `ProjectStore`. This file has the read side; writes come later.

use std::sync::{Arc, Mutex};

use chrono::{DateTime, FixedOffset, Local, NaiveDate};
use powertodo_core::domain::search::{self, Hit};
use powertodo_core::domain::{Task, views};
use powertodo_core::error::{AppError, AppResult};
use powertodo_core::store::comments::{self, Comment};
use powertodo_core::store::docs::{self, Doc, DocSummary};
use powertodo_core::store::project_store::ProjectStore;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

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
    #[allow(dead_code)] // used by the write side
    sync: Arc<dyn SyncRequester>,
    #[allow(dead_code)] // used by the write side
    author: String,
    today: TodayFn,
    #[allow(dead_code)] // used by the write side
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
                });
            }
            Ok(out)
        })
    }

    pub fn list_tasks(&self, q: &TaskQuery) -> AppResult<Vec<Task>> {
        let today = (self.today)();
        self.with_store(|s| {
            if let Some(p) = &q.project {
                let exists = s.summaries().iter().any(|x| &x.name == p && !x.archived);
                if !exists {
                    return Err(project_not_found(p));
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
            Ok(source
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
                .collect())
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
            let view = s.view(project).map_err(|_| project_not_found(project))?;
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

    fn require_project(s: &ProjectStore, project: &str) -> AppResult<()> {
        if s.summaries().iter().any(|x| x.name == project) {
            Ok(())
        } else {
            Err(project_not_found(project))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{NaiveDateTime, TimeZone};
    use powertodo_core::domain::{Priority, TaskInput};
    use powertodo_core::store::comments::{Line, Op};
    use powertodo_core::store::paths::Paths;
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
        }
    }

    fn day(offset: i64) -> Option<NaiveDate> {
        Some(today() + chrono::Duration::days(offset))
    }

    struct Fixture {
        _tmp: tempfile::TempDir,
        paths: Paths,
        svc: Service,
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
        let store: Store = Arc::new(Mutex::new(Some(s)));
        let svc = Service::new(store, Arc::new(Recorder::default()), "Claude".into())
            .with_clock(today, now);
        Fixture {
            _tmp: tmp,
            paths,
            svc,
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
}

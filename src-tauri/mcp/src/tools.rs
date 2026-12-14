//! The MCP tools: thin wrappers over `Service`, each run on a blocking thread because the
//! store sits behind a std mutex and does file I/O.

use std::sync::Arc;
use std::time::Instant;

use powertodo_core::error::{AppError, AppResult};
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock};
use rmcp::{ErrorData, ServerHandler, tool, tool_handler, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::service::{AddTask, Service, TaskChanges, TaskQuery, TaskViewKind};

#[derive(Clone)]
pub struct PowerToDoTools {
    service: Arc<Service>,
    tool_router: ToolRouter<Self>,
}

fn default_view() -> TaskViewKind {
    TaskViewKind::Today
}
fn default_list_limit() -> usize {
    100
}
fn default_search_limit() -> usize {
    50
}
fn default_true() -> bool {
    true
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListTasksParams {
    /// 見るビュー。today (今日)、overdue (期限切れ)、upcoming (これから)、all (すべて)。省略すると today。
    #[serde(default = "default_view")]
    pub view: TaskViewKind,
    /// プロジェクト名で絞る。
    #[serde(default)]
    pub project: Option<String>,
    /// セクション名で絞る。
    #[serde(default)]
    pub section: Option<String>,
    /// ラベルで絞る。
    #[serde(default)]
    pub label: Option<String>,
    /// 完了したタスクも含める。view が all のときだけ効く。省略すると false。
    #[serde(default)]
    pub include_done: bool,
    /// 返す件数の上限。省略すると 100。
    #[serde(default = "default_list_limit")]
    pub limit: usize,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SearchTasksParams {
    /// 探す言葉。
    pub query: String,
    /// 完了したタスクも含める。省略すると false。
    #[serde(default)]
    pub include_done: bool,
    /// 返す件数の上限。省略すると 50。
    #[serde(default = "default_search_limit")]
    pub limit: usize,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct TaskRef {
    /// プロジェクト名。
    pub project: String,
    /// プロジェクト内のタスク番号。
    pub no: u32,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AddTaskParams {
    /// クイック追加の書き方のテキスト。例: 「資料を作る 明日 p1 #仕事 @ラベル」。
    pub text: String,
    /// 入れるプロジェクト名。省略するとテキストの指定か受信箱。
    #[serde(default)]
    pub project: Option<String>,
    /// 入れるセクション名。
    #[serde(default)]
    pub section: Option<String>,
    /// 親タスクの番号 (サブタスクにする)。
    #[serde(default)]
    pub parent_no: Option<u32>,
    /// メモ。
    #[serde(default)]
    pub note: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct UpdateTaskParams {
    /// プロジェクト名。
    pub project: String,
    /// プロジェクト内のタスク番号。
    pub no: u32,
    /// 新しい題名。
    #[serde(default)]
    pub title: Option<String>,
    /// 期限 (YYYY-MM-DD)。
    #[serde(default)]
    pub due: Option<String>,
    /// 期限の時刻 (HH:MM)。
    #[serde(default)]
    pub due_time: Option<String>,
    /// 開始日 (YYYY-MM-DD)。
    #[serde(default)]
    pub start: Option<String>,
    /// 優先度 (1 が最も高い、4 が既定)。
    #[serde(default)]
    pub priority: Option<u8>,
    /// ラベル (いまのラベルをこの一覧で置き換える)。
    #[serde(default)]
    pub labels: Option<Vec<String>>,
    /// メモ。
    #[serde(default)]
    pub note: Option<String>,
    /// 繰り返しの規則 (RRULE)。
    #[serde(default)]
    pub rrule: Option<String>,
    /// 重さ (1〜5)。
    #[serde(default)]
    pub weight: Option<u8>,
    /// 見積もり (分、1〜1440)。
    #[serde(default)]
    pub estimate_minutes: Option<u32>,
    /// 空にする項目。due、due_time、start、note、rrule、labels、weight、estimate_minutes のどれか。
    #[serde(default)]
    pub clear: Vec<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CompleteTaskParams {
    /// プロジェクト名。
    pub project: String,
    /// プロジェクト内のタスク番号。
    pub no: u32,
    /// true で完了、false で未完了に戻す。省略すると true。
    #[serde(default = "default_true")]
    pub done: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AddCommentParams {
    /// プロジェクト名。
    pub project: String,
    /// プロジェクト内のタスク番号。
    pub no: u32,
    /// コメントの本文。
    pub text: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListDocsParams {
    /// プロジェクト名。
    pub project: String,
    /// セクション名で絞る。
    #[serde(default)]
    pub section: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ReadDocParams {
    /// プロジェクト名。
    pub project: String,
    /// ドキュメントの id (list_docs で分かる)。
    pub id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CreateDocParams {
    /// プロジェクト名。
    pub project: String,
    /// 題名。
    pub title: String,
    /// 本文。
    pub body: String,
    /// 入れるセクション名。
    #[serde(default)]
    pub section: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct UpdateDocParams {
    /// プロジェクト名。
    pub project: String,
    /// ドキュメントの id。
    pub id: String,
    /// read_doc が返した updated の値。直す前に読んだ版を示す。
    #[serde(default)]
    pub base_updated: Option<String>,
    /// 新しい題名。
    #[serde(default)]
    pub title: Option<String>,
    /// 新しい本文 (全体を置き換える)。title と body のどちらかは要る。
    #[serde(default)]
    pub body: Option<String>,
}

pub(crate) fn kind_of(e: &AppError) -> String {
    serde_json::to_value(e)
        .ok()
        .and_then(|v| v["kind"].as_str().map(str::to_owned))
        .unwrap_or_else(|| "unknown".into())
}

/// Turns what a blocking call gave back into the tool result. A panic or cancelled task and a
/// value that cannot be written as JSON are tool errors too (not protocol errors), with a short
/// Japanese text and no internal detail; the log line carries no payload.
fn outcome<T: Serialize>(
    name: &str,
    joined: Result<AppResult<T>, tokio::task::JoinError>,
    ms: u128,
) -> CallToolResult {
    let fail = |text: &str| CallToolResult::error(vec![ContentBlock::text(text)]);
    match joined {
        Err(_) => {
            eprintln!("tool={name} err=panic ms={ms}");
            fail("内部エラーが起きました")
        }
        Ok(Err(e)) => {
            eprintln!("tool={name} err={} ms={ms}", kind_of(&e));
            fail(&e.to_string())
        }
        Ok(Ok(value)) => match serde_json::to_string(&value) {
            Ok(text) => {
                eprintln!("tool={name} ok ms={ms}");
                CallToolResult::success(vec![ContentBlock::text(text)])
            }
            Err(_) => {
                eprintln!("tool={name} err=serialize ms={ms}");
                fail("結果を返せませんでした")
            }
        },
    }
}

#[tool_router]
impl PowerToDoTools {
    pub fn new(service: Arc<Service>) -> Self {
        Self {
            service,
            tool_router: Self::tool_router(),
        }
    }

    /// Runs `f` on a blocking thread and turns its result into a tool result: the JSON of the
    /// value on success, the Japanese message with `is_error` on an `AppError`.
    async fn run<T, F>(&self, name: &'static str, f: F) -> Result<CallToolResult, ErrorData>
    where
        T: Serialize + Send + 'static,
        F: FnOnce(&Service) -> AppResult<T> + Send + 'static,
    {
        let service = self.service.clone();
        let started = Instant::now();
        let joined = tokio::task::spawn_blocking(move || f(&service)).await;
        let ms = started.elapsed().as_millis();
        Ok(outcome(name, joined, ms))
    }

    #[tool(
        name = "list_projects",
        title = "プロジェクトの一覧",
        description = "プロジェクトの一覧を、セクション、未完了のタスク数、お気に入り、受信箱、アーカイブ済みかどうかとともに返します。ファイルを読み込めなかったプロジェクトには loadError が付きます。",
        annotations(title = "プロジェクトの一覧", read_only_hint = true)
    )]
    async fn list_projects(&self) -> Result<CallToolResult, ErrorData> {
        self.run("list_projects", |s| s.list_projects()).await
    }

    #[tool(
        name = "list_tasks",
        title = "タスクの一覧",
        description = "タスクを一覧にします。view は today (今日)、overdue (期限切れ)、upcoming (これから)、all (すべて)。today、overdue、upcoming は未完了のタスクだけを返し、include_done は view が all のときだけ効きます。project、section、label で絞れます。結果は {tasks, warnings} で、読み込めなかったプロジェクトがあると warnings に書かれ、そのタスクは tasks に入りません。",
        annotations(title = "タスクの一覧", read_only_hint = true)
    )]
    async fn list_tasks(
        &self,
        Parameters(p): Parameters<ListTasksParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let q = TaskQuery {
            view: p.view,
            project: p.project,
            section: p.section,
            label: p.label,
            include_done: p.include_done,
            limit: p.limit,
        };
        self.run("list_tasks", move |s| s.list_tasks(&q)).await
    }

    #[tool(
        name = "search_tasks",
        title = "タスクを探す",
        description = "題名、メモ、ラベルなどから言葉でタスクを探します。",
        annotations(title = "タスクを探す", read_only_hint = true)
    )]
    async fn search_tasks(
        &self,
        Parameters(p): Parameters<SearchTasksParams>,
    ) -> Result<CallToolResult, ErrorData> {
        self.run("search_tasks", move |s| {
            s.search_tasks(&p.query, p.include_done, p.limit)
        })
        .await
    }

    #[tool(
        name = "get_task",
        title = "タスクの詳細",
        description = "1 つのタスクを、サブタスクとコメントとともに返します。タスクは project と no で指します。",
        annotations(title = "タスクの詳細", read_only_hint = true)
    )]
    async fn get_task(
        &self,
        Parameters(p): Parameters<TaskRef>,
    ) -> Result<CallToolResult, ErrorData> {
        self.run("get_task", move |s| s.get_task(&p.project, p.no))
            .await
    }

    #[tool(
        name = "add_task",
        title = "タスクを足す",
        description = "クイック追加の書き方 (日付、優先度、#プロジェクト、@ラベルなど) でタスクを足します。w1〜w5 (重さ)、~30m または for 30m (見積もり) も書けます。project を省くと、テキストの指定か受信箱に入ります。",
        annotations(
            title = "タスクを足す",
            read_only_hint = false,
            destructive_hint = true
        )
    )]
    async fn add_task(
        &self,
        Parameters(p): Parameters<AddTaskParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let req = AddTask {
            text: p.text,
            project: p.project,
            section: p.section,
            parent_no: p.parent_no,
            note: p.note,
        };
        self.run("add_task", move |s| s.add_task(req)).await
    }

    #[tool(
        name = "update_task",
        title = "タスクを直す",
        description = "タスクの項目を直します。渡した項目だけが変わります。項目を空にするときは clear に名前を入れます (due、due_time、start、note、rrule、labels、weight、estimate_minutes)。日付は YYYY-MM-DD、時刻は HH:MM。weight は重さ (1〜5)、estimate_minutes は見積もり (分、1〜1440)。",
        annotations(
            title = "タスクを直す",
            read_only_hint = false,
            destructive_hint = true
        )
    )]
    async fn update_task(
        &self,
        Parameters(p): Parameters<UpdateTaskParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let changes = TaskChanges {
            title: p.title,
            due: p.due,
            due_time: p.due_time,
            start: p.start,
            priority: p.priority,
            labels: p.labels,
            note: p.note,
            rrule: p.rrule,
            weight: p.weight,
            estimate_minutes: p.estimate_minutes,
            clear: p.clear,
        };
        self.run("update_task", move |s| {
            s.update_task(&p.project, p.no, changes)
        })
        .await
    }

    #[tool(
        name = "complete_task",
        title = "タスクを完了にする",
        description = "タスクを完了にします。繰り返しのタスクは次の日付へ進みます。done を false にすると未完了に戻します。",
        annotations(
            title = "タスクを完了にする",
            read_only_hint = false,
            destructive_hint = true
        )
    )]
    async fn complete_task(
        &self,
        Parameters(p): Parameters<CompleteTaskParams>,
    ) -> Result<CallToolResult, ErrorData> {
        self.run("complete_task", move |s| {
            s.complete_task(&p.project, p.no, p.done)
        })
        .await
    }

    #[tool(
        name = "add_comment",
        title = "コメントを足す",
        description = "タスクにコメントを足します。",
        annotations(
            title = "コメントを足す",
            read_only_hint = false,
            destructive_hint = true
        )
    )]
    async fn add_comment(
        &self,
        Parameters(p): Parameters<AddCommentParams>,
    ) -> Result<CallToolResult, ErrorData> {
        self.run("add_comment", move |s| {
            s.add_comment(&p.project, p.no, &p.text)
        })
        .await
    }

    #[tool(
        name = "list_docs",
        title = "ドキュメントの一覧",
        description = "プロジェクトのドキュメントの一覧を返します (本文は含みません)。section で絞れます。",
        annotations(title = "ドキュメントの一覧", read_only_hint = true)
    )]
    async fn list_docs(
        &self,
        Parameters(p): Parameters<ListDocsParams>,
    ) -> Result<CallToolResult, ErrorData> {
        self.run("list_docs", move |s| {
            s.list_docs(&p.project, p.section.as_deref())
        })
        .await
    }

    #[tool(
        name = "read_doc",
        title = "ドキュメントを読む",
        description = "ドキュメントを本文とともに返します。",
        annotations(title = "ドキュメントを読む", read_only_hint = true)
    )]
    async fn read_doc(
        &self,
        Parameters(p): Parameters<ReadDocParams>,
    ) -> Result<CallToolResult, ErrorData> {
        self.run("read_doc", move |s| s.read_doc(&p.project, &p.id))
            .await
    }

    #[tool(
        name = "create_doc",
        title = "ドキュメントを作る",
        description = "プロジェクトにドキュメントを作ります。",
        annotations(
            title = "ドキュメントを作る",
            read_only_hint = false,
            destructive_hint = true
        )
    )]
    async fn create_doc(
        &self,
        Parameters(p): Parameters<CreateDocParams>,
    ) -> Result<CallToolResult, ErrorData> {
        self.run("create_doc", move |s| {
            s.create_doc(&p.project, &p.title, &p.body, p.section.as_deref())
        })
        .await
    }

    #[tool(
        name = "update_doc",
        title = "ドキュメントを直す",
        description = "ドキュメントの題名か本文を直します。body を渡すと本文全体が置き換わります。title と body のどちらかは要ります。直す前に read_doc で読み、返された updated を base_updated に渡してください。読んだあとにほかの場所で直されていると、上書きせず、競合として別のドキュメントに残します。",
        annotations(
            title = "ドキュメントを直す",
            read_only_hint = false,
            destructive_hint = true
        )
    )]
    async fn update_doc(
        &self,
        Parameters(p): Parameters<UpdateDocParams>,
    ) -> Result<CallToolResult, ErrorData> {
        self.run("update_doc", move |s| {
            s.update_doc(&p.project, &p.id, p.base_updated, p.title, p.body)
        })
        .await
    }
}

#[tool_handler(
    router = self.tool_router,
    name = "powertodo",
    instructions = "PowerToDo のタスクとドキュメントを読み書きします。日付は YYYY-MM-DD、時刻は HH:MM。タスクは project と no で指します。"
)]
impl ServerHandler for PowerToDoTools {}

#[cfg(test)]
mod tests {
    use super::*;

    fn text_of(r: &CallToolResult) -> String {
        r.content[0].as_text().map(|t| t.text.clone()).unwrap()
    }

    struct Unserializable;
    impl Serialize for Unserializable {
        fn serialize<S: serde::Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
            Err(serde::ser::Error::custom("boom"))
        }
    }

    #[tokio::test]
    async fn a_panic_in_the_blocking_task_is_a_tool_error() {
        let joined =
            tokio::task::spawn_blocking(|| -> AppResult<u8> { panic!("inner detail") }).await;
        let r = outcome("t", joined, 1);
        assert_eq!(r.is_error, Some(true));
        assert_eq!(text_of(&r), "内部エラーが起きました");
    }

    #[tokio::test]
    async fn a_cancelled_task_is_a_tool_error() {
        let handle = tokio::task::spawn(std::future::pending::<AppResult<u8>>());
        handle.abort();
        let r = outcome("t", handle.await, 1);
        assert_eq!(r.is_error, Some(true));
        assert_eq!(text_of(&r), "内部エラーが起きました");
    }

    #[test]
    fn a_serialization_failure_is_a_tool_error() {
        let r = outcome("t", Ok(Ok(Unserializable)), 1);
        assert_eq!(r.is_error, Some(true));
        assert_eq!(text_of(&r), "結果を返せませんでした");
    }

    #[test]
    fn app_errors_and_values_map_as_before() {
        let e = outcome::<u8>(
            "t",
            Ok(Err(AppError::NotFound {
                message: "見つかりません".into(),
            })),
            1,
        );
        assert_eq!(
            (e.is_error, text_of(&e).as_str()),
            (Some(true), "見つかりません")
        );
        let ok = outcome("t", Ok(Ok(5u8)), 1);
        assert_eq!((ok.is_error, text_of(&ok).as_str()), (Some(false), "5"));
    }
}

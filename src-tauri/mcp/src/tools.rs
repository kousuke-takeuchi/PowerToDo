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

use crate::service::{
    AddTask, ReportChanges, ReportList, Service, TaskChanges, TaskQuery, TaskViewKind,
};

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

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DailyReportRef {
    /// 日付 (YYYY-MM-DD)。今日より後の日は使えない。
    pub date: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListDailyReportsParams {
    /// 期間の最初の日 (YYYY-MM-DD)。
    pub from: String,
    /// 期間の最後の日 (YYYY-MM-DD)。
    pub to: String,
    /// このタグが付いた日だけを返す。
    #[serde(default)]
    pub tag: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateDailyReportParams {
    /// 日付 (YYYY-MM-DD)。今日より後の日は使えない。
    pub date: String,
    /// 評価 (1〜5)。消すときは clear に rating を入れる。
    #[serde(default)]
    pub rating: Option<u8>,
    /// タグ (いまのタグをこの一覧で置き換える)。
    #[serde(default)]
    pub tags: Option<Vec<String>>,
    /// 作業メモ (いまの一覧を置き換える)。
    #[serde(default)]
    pub notes: Option<Vec<String>>,
    /// 相談したいこと (いまの一覧を置き換える)。
    #[serde(default)]
    pub consult: Option<Vec<String>>,
    /// 懸念点 (いまの一覧を置き換える)。
    #[serde(default)]
    pub concerns: Option<Vec<String>>,
    /// わかったこと。
    #[serde(default)]
    pub learned: Option<String>,
    /// 明日へのメモ。get_daily_report が返す tomorrowNote の名前でも受け取る。
    #[serde(default, alias = "tomorrowNote")]
    pub tomorrow_note: Option<String>,
    /// 空にする欄。rating、tags、notes、consult、concerns、learned、tomorrow_note のどれか。
    #[serde(default)]
    pub clear: Vec<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AddDailyReportItemsParams {
    /// 日付 (YYYY-MM-DD)。今日より後の日は使えない。
    pub date: String,
    /// 足す先の一覧。notes (作業メモ)、consult (相談したいこと)、concerns (懸念点)。
    pub list: ReportList,
    /// 足す項目。一覧の最後に、この順で入る。
    pub items: Vec<String>,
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

    #[tool(
        name = "get_daily_report",
        title = "日報を読む",
        description = "その日の日報を返します。report は手で書いた欄 (rating 評価、tags タグ、notes 作業メモ、consult 相談したいこと、concerns 懸念点、learned わかったこと、tomorrowNote 明日へのメモ) で、すべての端末の分を合わせた値です。auto は自動の部分 (done その日に完了したタスク、points カルマの点、tomorrow 次の日が期限のタスク)、health はその日のヘルスケアです。カレンダーの予定は含みません。",
        annotations(title = "日報を読む", read_only_hint = true)
    )]
    async fn get_daily_report(
        &self,
        Parameters(p): Parameters<DailyReportRef>,
    ) -> Result<CallToolResult, ErrorData> {
        self.run("get_daily_report", move |s| s.get_daily_report(&p.date))
            .await
    }

    #[tool(
        name = "list_daily_reports",
        title = "日報の一覧",
        description = "期間 (from から to まで) に書いた日報を、新しい日から返します。日付、評価、タグ、各一覧の件数 (notes、consult、concerns)、わかったことの最初の行が入ります。tag で絞れます。",
        annotations(title = "日報の一覧", read_only_hint = true)
    )]
    async fn list_daily_reports(
        &self,
        Parameters(p): Parameters<ListDailyReportsParams>,
    ) -> Result<CallToolResult, ErrorData> {
        self.run("list_daily_reports", move |s| {
            s.list_daily_reports(&p.from, &p.to, p.tag.as_deref())
        })
        .await
    }

    #[tool(
        name = "update_daily_report",
        title = "日報を直す",
        description = "日報の欄を書き換えます。渡した欄だけが変わります。一覧の欄 (tags、notes、consult、concerns) は丸ごと置き換わるので、項目を足すだけなら add_daily_report_items を使ってください。欄を空にするときは clear に名前を入れます。rating は 1〜5。",
        annotations(title = "日報を直す", read_only_hint = false, destructive_hint = true)
    )]
    async fn update_daily_report(
        &self,
        Parameters(p): Parameters<UpdateDailyReportParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let changes = ReportChanges {
            rating: p.rating,
            tags: p.tags,
            notes: p.notes,
            consult: p.consult,
            concerns: p.concerns,
            learned: p.learned,
            tomorrow_note: p.tomorrow_note,
            clear: p.clear,
        };
        self.run("update_daily_report", move |s| {
            s.update_daily_report(&p.date, changes)
        })
        .await
    }

    #[tool(
        name = "add_daily_report_items",
        title = "日報に項目を足す",
        description = "日報の一覧 (notes 作業メモ、consult 相談したいこと、concerns 懸念点) の最後に項目を足します。ほかの端末で書いた項目は残ります。空の項目は無視します。",
        annotations(
            title = "日報に項目を足す",
            read_only_hint = false,
            destructive_hint = true
        )
    )]
    async fn add_daily_report_items(
        &self,
        Parameters(p): Parameters<AddDailyReportItemsParams>,
    ) -> Result<CallToolResult, ErrorData> {
        self.run("add_daily_report_items", move |s| {
            s.add_daily_report_items(&p.date, p.list, &p.items)
        })
        .await
    }
}

#[tool_handler(
    router = self.tool_router,
    name = "powertodo",
    instructions = "PowerToDo のタスク、ドキュメント、日報を読み書きします。日付は YYYY-MM-DD、時刻は HH:MM。タスクは project と no で指します。日報は date で指し、今日より後の日は使えません。"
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

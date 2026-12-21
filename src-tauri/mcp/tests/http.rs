//! The MCP tools over real Streamable HTTP, against a temp data folder.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use chrono::{DateTime, FixedOffset, NaiveDate, NaiveDateTime, TimeZone};
use powertodo_core::domain::{Priority, TaskInput};
use powertodo_core::store::paths::Paths;
use powertodo_core::store::project_store::ProjectStore;
use powertodo_mcp::server::router;
use powertodo_mcp::service::{Service, Store, SyncRequester};
use serde_json::{Value, json};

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

struct Server {
    _tmp: tempfile::TempDir,
    url: String,
    rec: Arc<Recorder>,
    http: reqwest::Client,
}

async fn start() -> Server {
    // Core turns on reqwest's rustls build, which needs a provider even for plain http.
    powertodo_core::sync::tls::install_crypto_provider();
    let tmp = tempfile::tempdir().unwrap();
    let mut s = ProjectStore::open(Paths::new(tmp.path()), clock, true).unwrap();
    s.create_project("仕事", "#3b82f6").unwrap();
    s.add_task(
        "仕事",
        TaskInput {
            title: "資料を作る".into(),
            section: None,
            priority: Some(Priority(2)),
            due: Some(today()),
            due_time: None,
            note: None,
            labels: vec![],
            parent_no: None,
            rrule: None,
            reminders: vec![],
            weight: None,
            estimate_minutes: None,
        },
    )
    .unwrap();
    for name in s.dirty_projects() {
        s.save(&name).unwrap();
    }
    if s.common_dirty() {
        s.save_common().unwrap();
    }
    let store: Store = Arc::new(Mutex::new(Some(s)));
    let rec = Arc::new(Recorder::default());
    let svc = Arc::new(Service::new(store, rec.clone(), "Claude".into()).with_clock(today, now));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = router(svc, None, powertodo_mcp::server::loopback_hosts());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    Server {
        _tmp: tmp,
        url: format!("http://{addr}/mcp"),
        rec,
        http: reqwest::Client::new(),
    }
}

impl Server {
    async fn rpc(&self, id: u32, method: &str, params: Value) -> Value {
        let res = self
            .http
            .post(&self.url)
            .header("Accept", "application/json, text/event-stream")
            .json(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))
            .send()
            .await
            .unwrap();
        assert!(res.status().is_success(), "{method}: {}", res.status());
        let ct = res.headers()["content-type"].to_str().unwrap().to_owned();
        assert!(ct.starts_with("application/json"), "{method}: {ct}");
        res.json().await.unwrap()
    }

    async fn call(&self, name: &str, args: Value) -> Value {
        let v = self
            .rpc(10, "tools/call", json!({"name": name, "arguments": args}))
            .await;
        v["result"].clone()
    }
}

/// The enum values of a property schema, following a `$ref` into `$defs` when there is one.
fn collect_enum(root: &Value, prop: &Value) -> Vec<String> {
    let mut node = prop.clone();
    if let Some(r) = prop["$ref"]
        .as_str()
        .or_else(|| prop["allOf"][0]["$ref"].as_str())
    {
        node = root[r.trim_start_matches("#/").split('/').next().unwrap()]
            [r.rsplit('/').next().unwrap()]
        .clone();
    }
    let mut out = vec![];
    if let Some(a) = node["enum"].as_array() {
        out.extend(a.iter().map(|v| v.as_str().unwrap().to_owned()));
    }
    for k in ["oneOf", "anyOf"] {
        if let Some(a) = node[k].as_array() {
            for v in a {
                if let Some(c) = v["const"].as_str() {
                    out.push(c.to_owned());
                }
                if let Some(e) = v["enum"].as_array() {
                    out.extend(e.iter().map(|x| x.as_str().unwrap().to_owned()));
                }
            }
        }
    }
    out
}

fn text(result: &Value) -> &str {
    result["content"][0]["text"].as_str().unwrap()
}

#[tokio::test]
async fn initialize_and_list_tools() {
    let s = start().await;
    let init = s
        .rpc(
            1,
            "initialize",
            json!({
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": {"name": "test", "version": "0"}
            }),
        )
        .await;
    assert_eq!(init["result"]["serverInfo"]["name"], "powertodo");
    assert!(
        init["result"]["instructions"]
            .as_str()
            .unwrap()
            .contains("YYYY-MM-DD")
    );

    let list = s.rpc(2, "tools/list", json!({})).await;
    let tools = list["result"]["tools"].as_array().unwrap();
    let mut names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    names.sort();
    let mut want = vec![
        "list_projects",
        "list_tasks",
        "search_tasks",
        "get_task",
        "add_task",
        "update_task",
        "complete_task",
        "add_comment",
        "list_docs",
        "read_doc",
        "create_doc",
        "update_doc",
        "get_daily_report",
        "list_daily_reports",
        "update_daily_report",
        "add_daily_report_items",
    ];
    want.sort();
    assert_eq!(names, want);
    for t in tools {
        let name = t["name"].as_str().unwrap();
        assert!(
            t["title"].as_str().is_some_and(|x| !x.is_empty()),
            "{name} title"
        );
        let a = &t["annotations"];
        match name {
            "list_projects" | "list_tasks" | "search_tasks" | "get_task" | "list_docs"
            | "read_doc" | "get_daily_report" | "list_daily_reports" => {
                assert_eq!(a["readOnlyHint"], true, "{name}")
            }
            _ => {
                assert_eq!(a["destructiveHint"], true, "{name}");
                assert_eq!(a["readOnlyHint"], false, "{name}");
            }
        }
    }
    let lt = tools.iter().find(|t| t["name"] == "list_tasks").unwrap();
    assert!(lt["description"].as_str().unwrap().contains("include_done"));
    let view = &lt["inputSchema"]["properties"]["view"];
    let mut values = collect_enum(&lt["inputSchema"], view);
    values.sort();
    assert_eq!(values, ["all", "overdue", "today", "upcoming"]);
    let ud = tools.iter().find(|t| t["name"] == "update_doc").unwrap();
    assert!(ud["inputSchema"]["properties"]["base_updated"].is_object());
    assert!(ud["description"].as_str().unwrap().contains("base_updated"));
    let ut = tools.iter().find(|t| t["name"] == "update_task").unwrap();
    for field in ["clear", "labels"] {
        let f = &ut["inputSchema"]["properties"][field];
        assert!(
            f.to_string().contains("\"array\""),
            "update_task.{field}: {f}"
        );
    }
    let ar = tools
        .iter()
        .find(|t| t["name"] == "add_daily_report_items")
        .unwrap();
    let mut lists = collect_enum(&ar["inputSchema"], &ar["inputSchema"]["properties"]["list"]);
    lists.sort();
    assert_eq!(lists, ["concerns", "consult", "notes"]);
    let ur = tools
        .iter()
        .find(|t| t["name"] == "update_daily_report")
        .unwrap();
    assert!(ur["inputSchema"]["properties"]["clear"].is_object());
}

#[tokio::test]
async fn list_projects_lists_the_project() {
    let s = start().await;
    let r = s.call("list_projects", json!({})).await;
    assert_ne!(r["isError"], true);
    assert!(text(&r).contains("仕事"));
}

#[tokio::test]
async fn add_task_parses_quick_add_and_requests_sync() {
    let s = start().await;
    let r = s.call("add_task", json!({"text": "テスト 明日"})).await;
    assert_ne!(r["isError"], true, "{r}");
    let task: Value = serde_json::from_str(text(&r)).unwrap();
    assert_eq!(task["due"], "2026-12-11");
    assert_eq!(task["title"], "テスト");
    assert_eq!(s.rec.0.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn unknown_task_is_a_tool_error() {
    let s = start().await;
    let r = s
        .call("get_task", json!({"project": "仕事", "no": 99}))
        .await;
    assert_eq!(r["isError"], true);
    assert!(text(&r).contains("見つかりません"));
}

#[tokio::test]
async fn a_daily_report_written_by_a_tool_reads_back() {
    let s = start().await;
    let r = s
        .call(
            "update_daily_report",
            json!({"date": "2026-12-10", "rating": 4, "learned": "わかった"}),
        )
        .await;
    assert_ne!(r["isError"], true, "{r}");
    let r = s
        .call(
            "add_daily_report_items",
            json!({"date": "2026-12-10", "list": "notes", "items": ["a", "b"]}),
        )
        .await;
    assert_ne!(r["isError"], true, "{r}");

    let r = s
        .call("get_daily_report", json!({"date": "2026-12-10"}))
        .await;
    let v: Value = serde_json::from_str(text(&r)).unwrap();
    assert_eq!(v["report"]["rating"], 4);
    assert_eq!(v["report"]["notes"], json!(["a", "b"]));
    assert_eq!(v["report"]["learned"], "わかった");
    assert!(v["auto"]["tomorrow"].is_array());

    let r = s
        .call(
            "list_daily_reports",
            json!({"from": "2026-12-01", "to": "2026-12-31"}),
        )
        .await;
    let v: Value = serde_json::from_str(text(&r)).unwrap();
    assert_eq!(v[0]["date"], "2026-12-10");
    assert_eq!(v[0]["notes"], 2);
    assert_eq!(v[0]["learnedFirstLine"], "わかった");

    let r = s
        .call("get_daily_report", json!({"date": "2026-12-11"}))
        .await;
    assert_eq!(r["isError"], true);
    assert!(text(&r).contains("先の日"));
    assert_eq!(s.rec.0.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn update_daily_report_takes_the_names_it_returns_and_refuses_unknown_ones() {
    let s = start().await;
    let r = s
        .call(
            "update_daily_report",
            json!({"date": "2026-12-10", "rating": 4, "tomorrowNote": "早く寝る"}),
        )
        .await;
    assert_ne!(r["isError"], true, "{r}");
    let r = s
        .call("get_daily_report", json!({"date": "2026-12-10"}))
        .await;
    let v: Value = serde_json::from_str(text(&r)).unwrap();
    assert_eq!(v["report"]["tomorrowNote"], "早く寝る");

    let r = s
        .call(
            "update_daily_report",
            json!({"date": "2026-12-10", "rating": 3, "mood": "good"}),
        )
        .await;
    assert!(r.is_null() || r["isError"] == true, "{r}");
    let r = s
        .call("get_daily_report", json!({"date": "2026-12-10"}))
        .await;
    let v: Value = serde_json::from_str(text(&r)).unwrap();
    assert_eq!(v["report"]["rating"], 4);
}

# Duet MCP 2: `powertodo-mcp` server and tools Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A headless Rust server, `powertodo-mcp`, that opens a PowerToDo data folder, syncs it with the NAS as one more device, and serves the 12 MCP tools of the spec over Streamable HTTP on a loopback address. No authentication yet: plan 3 adds OAuth, Tailscale Funnel and the k3s deployment.

**Architecture:**
- The quick-add pipeline moves from the app into `powertodo-core` (`store::quick_add`), so the server adds tasks exactly as the app does.
- A new workspace member `src-tauri/mcp` (package `powertodo-mcp`, a binary plus a library for tests) has these modules:
  - `service`: the tools' logic over `ProjectStore`. Every write is saved to xlsx at once, under the store lock, then a sync is requested.
  - `host`: a headless `SyncHost`.
  - `config`: settings from environment variables.
  - `tools`: the rmcp tool layer.
  - `main`: startup.
- Tools return JSON text built from core types (`Task`, `Comment`, `Doc`, `DocSummary`, `docs::Saved`), so dates and field names match the app's (`camelCase`, `YYYY-MM-DD`).

**Tech Stack:**
- Rust edition 2024, tokio.
- `rmcp` 3.11.0 (Apache-2.0, published 2026-11-17), with features `server`, `macros`, `transport-streamable-http-server`.
- `axum` 0.8, `schemars` 1.
- `powertodo-core`.

**Spec:** `docs/superpowers/specs/2026-12-03-duet-mcp-design.md` (approved 2026-12-03): sections 1 and 2, 「データ」, 「テスト」, and 「分け方」 row 2.

## Global Constraints

- Only crate versions published at least two weeks before the work: on or before 2026-11-19.
  - `rmcp = "=3.11.0"` (exact pin; 3.12.x is too new).
  - For `axum` 0.8.x, `schemars` 1.x, `tokio` and any other new crate, pick the newest version published on or before 2026-11-19, check its date on crates.io (`https://crates.io/api/v1/crates/<name>/versions`), and pin it with `=`. Record each choice in the task report.
- `powertodo-mcp` must not depend on `tauri*`, `keyring*`, `apple-native-keyring-store` or `objc2*`. `scripts/check-core-deps.sh` is extended to check it (Task 6).
- No new files in the data folder. The server writes the xlsx, `_comments/` and `_docs/` exactly as the app does, through `powertodo-core`. Its own state (sync records) goes in a separate state folder.
- Every write is saved to disk immediately, under the store lock, and then `SyncReason::AfterSave` is requested. Nothing is left dirty, because the sync engine skips dirty files.
- No delete tool. No tools to create, change, move or reorder projects or sections.
- The author name for comments and documents comes from the config and defaults to `Claude`.
- Error messages returned to the client are Japanese, from `AppError`'s message or written in this plan. Identifiers, comments, logs and commit messages are English.
- Logs carry tool names, result kinds and durations only. They never carry task titles, notes, document bodies, comments or the NAS password.
- Plan 2 has no authentication. The server refuses to listen on a non-loopback address (`127.0.0.0/8`, `::1`) and says why.
- `today` is the server process's local date (`chrono::Local`). The deployment sets `TZ` (plan 3).
- No `Co-Authored-By` or any other AI trailer in commits. English Conventional Commits.

## Review Focus

1. An edit made through a tool must reach the NAS. The project must be saved (not left dirty), and a sync must be requested. Test in Task 3: the project is clean after each write tool, and the fake engine hook records `AfterSave`.
2. A project file that changed on disk under the server (a sync download installs through the store, but an operator could still edit a file) must never be overwritten silently. A changed file that is not dirty is reloaded before a write. A held file makes the tool fail with a Japanese message. Test in Task 3.
3. `update_task` must clear a field only when asked (`clear: ["due"]`) and never because a field was left out. A bad date or time gives a Japanese error and changes nothing. Test in Task 3.
4. A first start with an empty data folder and the NAS configured must end with the NAS content in the folder, not with a fresh inbox that the engine flags as suspect and that would stop all syncing. Test of the decision function in Task 4; hand check in plan 3.
5. `list_tasks` with an unknown project, section or label gives a Japanese 「見つかりません」 error, not an empty list that the agent would read as 「タスクなし」. Test in Task 2.

---

## File Structure

| File | Responsibility |
|---|---|
| `src-tauri/core/src/store/quick_add.rs` (moved code) | `parse_quick_add_in`, `quick_add_in`, `quick_add_into`, `QuickAddPlace`, `QuickAddOutcome` |
| `src-tauri/core/src/store/mod.rs` | `pub mod quick_add;` |
| `src-tauri/src/commands/mod.rs` | re-export the quick-add items from core instead of defining them |
| `src-tauri/Cargo.toml` | workspace `members` adds `"mcp"` |
| `src-tauri/mcp/Cargo.toml` (new) | package `powertodo-mcp`: `[lib]` + `[[bin]]` |
| `src-tauri/mcp/src/lib.rs` | `pub mod config; pub mod host; pub mod service; pub mod tools; pub mod server;` |
| `src-tauri/mcp/src/config.rs` | `Config::from_env` |
| `src-tauri/mcp/src/service.rs` | `Service`: the tools' logic, immediate saves, sync requests |
| `src-tauri/mcp/src/host.rs` | `HeadlessHost: SyncHost` |
| `src-tauri/mcp/src/tools.rs` | rmcp `#[tool_router]` with 12 tools, parameters, annotations, error mapping |
| `src-tauri/mcp/src/server.rs` | startup order, backend, first-run mirror, axum router, loopback guard |
| `src-tauri/mcp/src/main.rs` | `#[tokio::main]` → `server::run(Config::from_env()?)` |
| `src-tauri/mcp/tests/http.rs` | HTTP smoke test (initialize, tools/list, tools/call) |
| `scripts/check-core-deps.sh`, `.github/workflows/ci.yml` | also check and build `powertodo-mcp` on Linux |
| `docs/internal/duet-mcp.md` (new), `docs/internal/README.md`, `docs/internal/architecture.md`, `CLAUDE.md` | how to run it locally, the new crate |

---

### Task 1: Quick add into core

**Files:**
- Create: `src-tauri/core/src/store/quick_add.rs`
- Modify: `src-tauri/core/src/store/mod.rs`, `src-tauri/src/commands/mod.rs` (~:361 `QuickAddOutcome`, ~:1225-1300 the functions and `QuickAddPlace`)

**Interfaces:**
- Produces, in `powertodo_core::store::quick_add`, with signatures unchanged:

```rust
pub fn parse_quick_add_in(store: &ProjectStore, text: &str, today: NaiveDate) -> QuickAddResult
pub fn quick_add_in(store: &mut ProjectStore, text: &str, default_project: &str, today: NaiveDate) -> AppResult<QuickAddOutcome>
pub fn quick_add_into(store: &mut ProjectStore, text: &str, default_project: &str, place: QuickAddPlace, today: NaiveDate) -> AppResult<QuickAddOutcome>
pub struct QuickAddPlace { pub section: Option<String>, pub parent_no: Option<u32> }   // Debug, Default, Clone, Deserialize, camelCase
pub struct QuickAddOutcome { pub parsed: QuickAddResult, pub view: ProjectView, pub no: u32 } // Debug, Clone, Serialize, camelCase
```

- [ ] **Step 1: Move.** Cut the five items, with their doc comments and attributes, from `src-tauri/src/commands/mod.rs` into `src-tauri/core/src/store/quick_add.rs`. Add the imports they need there: `chrono::NaiveDate`; `serde::{Deserialize, Serialize}`; `crate::domain::{INBOX, TaskInput, QuickAddResult, quick_add::parse, recurrence}` (adjust paths to what compiles); `crate::store::project_store::{ProjectStore, ProjectView}`; `crate::error::AppResult`. Add `pub mod quick_add;` to `core/src/store/mod.rs`. In `commands/mod.rs`, add `pub use powertodo_core::store::quick_add::{parse_quick_add_in, quick_add_in, quick_add_into, QuickAddPlace, QuickAddOutcome};` so every caller and test in the app keeps compiling.
- [ ] **Step 2: Tests follow the code.** Move the quick-add unit tests from `commands/mod.rs`'s test module into `quick_add.rs`, but only those that call just these functions and the store (keep tests that need `AppState` or Tauri in the app). Keep their helpers. If a helper is shared with other app tests, copy only what the moved tests need into `quick_add.rs`'s test module, and list it in the report.
- [ ] **Step 3: Check.** In `src-tauri`: `cargo test --workspace` (expected total: unchanged from main, 899 with the known `store::watcher` timing failure on this Mac), `cargo build`, `../scripts/check-core-deps.sh`.
- [ ] **Step 4: Commit.**

```bash
git add -A src-tauri/core/src/store src-tauri/src/commands/mod.rs
git commit -m "refactor(core): move the quick-add pipeline into powertodo-core"
```

---

### Task 2: `powertodo-mcp` crate, config and the read side of `Service`

**Files:**
- Modify: `src-tauri/Cargo.toml` (`members = [".", "core", "mcp"]`)
- Create: `src-tauri/mcp/Cargo.toml`, `src-tauri/mcp/src/{lib.rs,config.rs,service.rs}`, `src-tauri/mcp/src/main.rs` (a stub that prints usage for now)

**Interfaces:**
- Produces:

```rust
// config.rs
pub struct NasConfig { pub url: String, pub user: String, pub password: String, pub proxy: Option<String> }
pub struct Config { pub data_dir: PathBuf, pub state_dir: PathBuf, pub listen: SocketAddr, pub author: String, pub nas: Option<NasConfig> }
impl Config {
    /// POWERTODO_MCP_DATA_DIR (required), POWERTODO_MCP_STATE_DIR (required),
    /// POWERTODO_MCP_LISTEN (default 127.0.0.1:8787), POWERTODO_MCP_AUTHOR (default "Claude"),
    /// POWERTODO_NAS_URL / POWERTODO_NAS_USER / POWERTODO_NAS_PASSWORD (all three or none),
    /// POWERTODO_NAS_PROXY (optional, e.g. socks5h://127.0.0.1:1055).
    pub fn from_env() -> Result<Config, String>;
    pub fn from_vars(get: impl Fn(&str) -> Option<String>) -> Result<Config, String>; // testable
}

// service.rs
pub type Store = Arc<Mutex<Option<ProjectStore>>>;
pub trait SyncRequester: Send + Sync { fn after_save(&self); }   // SyncEngine wrapper in server.rs; a recorder in tests
pub struct Service { /* store: Store, sync: Arc<dyn SyncRequester>, author: String, today: Arc<dyn Fn() -> NaiveDate + Send + Sync>, now: Arc<dyn Fn() -> DateTime<FixedOffset> + Send + Sync> */ }
#[derive(Serialize)] #[serde(rename_all = "camelCase")]
pub struct ProjectOut { pub name: String, pub sections: Vec<String>, pub open_tasks: u32, pub favorite: bool, pub inbox: bool, pub archived: bool }
#[derive(Clone, Copy, Debug, Deserialize, JsonSchema, PartialEq)] #[serde(rename_all = "snake_case")]
pub enum TaskViewKind { Today, Overdue, Upcoming, All }
pub struct TaskQuery { pub view: TaskViewKind, pub project: Option<String>, pub section: Option<String>, pub label: Option<String>, pub include_done: bool, pub limit: usize }
#[derive(Serialize)] #[serde(rename_all = "camelCase")]
pub struct TaskDetail { pub task: Task, pub subtasks: Vec<Task>, pub comments: Vec<Comment> }
impl Service {
    pub fn new(store: Store, sync: Arc<dyn SyncRequester>, author: String) -> Service;      // today/now from chrono::Local
    pub fn with_clock(self, today: impl Fn() -> NaiveDate + Send + Sync + 'static, now: impl Fn() -> DateTime<FixedOffset> + Send + Sync + 'static) -> Service;
    pub fn list_projects(&self) -> AppResult<Vec<ProjectOut>>;
    pub fn list_tasks(&self, q: &TaskQuery) -> AppResult<Vec<Task>>;
    pub fn search_tasks(&self, query: &str, include_done: bool, limit: usize) -> AppResult<Vec<Hit>>; // domain::search::Hit
    pub fn get_task(&self, project: &str, no: u32) -> AppResult<TaskDetail>;
    pub fn list_docs(&self, project: &str, section: Option<&str>) -> AppResult<Vec<DocSummary>>;
    pub fn read_doc(&self, project: &str, id: &str) -> AppResult<Doc>;
}
```

`mcp/Cargo.toml`: `[lib] name = "powertodo_mcp"`, `[[bin]] name = "powertodo-mcp" path = "src/main.rs"`. Dependencies: `powertodo-core = { path = "../core" }`, `chrono`, `serde`, `serde_json`, `schemars` (pinned, see Global Constraints). Dev-dependencies: `tempfile`. Add tokio, rmcp and axum in later tasks.

Read semantics (spec section 2):
- `list_projects`: `summaries()` in order. `sections` comes from `view(name).sections` in order. `open_tasks` counts tasks with `progress < 100`. Archived projects are included and flagged.
- `list_tasks`:
  - The source depends on `view`:
    - `today`: `views::today_view(all, today).today`.
    - `overdue`: `today_view(...).overdue`.
    - `upcoming`: `views::upcoming(all, today, 7)` flattened in day order.
    - `all`: `all_tasks()`.
  - Then filter by `project` (exact name), `section` (`category == Some(section)`), `label` (in `labels`) and `include_done` (otherwise `progress < 100`), and take `limit`.
  - Bounds: `limit` is 1..=500 and defaults to 100.
  - A `project` that does not exist (or is archived), a `section` not in that project, or a `label` not in `labels_union()` returns `AppError::NotFound`: 「プロジェクト「{p}」が見つかりません」, 「セクション「{s}」が見つかりません」, 「ラベル「{l}」が見つかりません」.
- `search_tasks`: `domain::search::search(&all_tasks(), query, include_done, limit.clamp(1, 200))`.
- `get_task`: from `view(project)`, the task with `no` (else NotFound 「タスク {project} #{no} が見つかりません」), its subtasks (`parent_no == Some(no)`, in order) and its comments (`store::comments::read`).
- `list_docs`: `docs::list`, filtered to `section` when one is given. `read_doc`: `docs::read`.

- [ ] **Step 1: Failing tests.** In `config.rs` tests:
  - defaults;
  - a missing data dir gives an error naming the variable;
  - giving 1 or 2 of the three NAS variables is an error;
  - all three give `Some(NasConfig)`.

  In `service.rs` tests, build a store with `ProjectStore::open(Paths::new(tmp), clock, true)`, add projects, sections and tasks through `ProjectStore` calls, and use a recording `SyncRequester` and a fixed clock:
  - `list_projects` order, sections and open counts;
  - each `TaskViewKind` with a fixed `today` (an overdue task, one due today, one due in 3 days, one in 10 days, one done);
  - project, section and label filters;
  - the three NotFound cases (Review Focus 5);
  - `limit`;
  - search;
  - `get_task` with subtasks and a comment written through `comments::append`;
  - an unknown task No;
  - `list_docs` section filter and `read_doc`, with docs made through `docs::create`.
- [ ] **Step 2:** Run `cargo test -p powertodo-mcp`. Expected: FAIL (the items are not defined yet).
- [ ] **Step 3:** Implement `Config` and the read side of `Service`. Lock the store only for the duration of each call. `None` in the store gives `AppError::Invalid` 「データフォルダを開いていません」.
- [ ] **Step 4:** Run `cargo test -p powertodo-mcp` (PASS), then `cargo test --workspace` and `cargo build -p powertodo-mcp`.
- [ ] **Step 5: Commit** `feat(mcp): powertodo-mcp crate with config and read-only service`.

---

### Task 3: Write side of `Service`

**Files:**
- Modify: `src-tauri/mcp/src/service.rs`

**Interfaces:**
- Produces:

```rust
pub struct AddTask { pub text: String, pub project: Option<String>, pub section: Option<String>, pub parent_no: Option<u32>, pub note: Option<String> }
#[derive(Default)]
pub struct TaskChanges { pub title: Option<String>, pub due: Option<String>, pub due_time: Option<String>, pub start: Option<String>,
                         pub priority: Option<u8>, pub labels: Option<Vec<String>>, pub note: Option<String>, pub rrule: Option<String>,
                         pub clear: Vec<String> }   // clear: any of "due", "due_time", "start", "note", "rrule", "labels"
#[derive(Serialize)] #[serde(rename_all = "camelCase")]
pub struct Completed { pub task: Task, pub advanced: bool, pub next_due: Option<NaiveDate>, pub warnings: Vec<String> }
impl Service {
    pub fn add_task(&self, req: AddTask) -> AppResult<Task>;
    pub fn update_task(&self, project: &str, no: u32, changes: TaskChanges) -> AppResult<Task>;
    pub fn complete_task(&self, project: &str, no: u32, done: bool) -> AppResult<Completed>;
    pub fn add_comment(&self, project: &str, no: u32, text: &str) -> AppResult<Comment>;
    pub fn create_doc(&self, project: &str, title: &str, body: &str, section: Option<&str>) -> AppResult<Doc>;
    pub fn update_doc(&self, project: &str, id: &str, title: Option<String>, body: Option<String>) -> AppResult<docs::Saved>;
}
```

Rules:
- **One private helper for every xlsx write:** `fn write_projects<T>(&self, keys: &[&str], f: impl FnOnce(&mut ProjectStore) -> AppResult<T>) -> AppResult<T>`. Under the store lock it does the following, then calls `sync.after_save()` after unlocking:
  1. **Before `f`,** for each key (a project name or `"_common"`):
     - If `store.is_held(key)`, return `AppError::Locked` 「「{key}」はほかの場所で変更されています。PowerToDo のアプリで確かめてください」.
     - If the key is not dirty and `store.changed_on_disk(key)`, call `reload_external(key)` (or `reload_common()` for `_common`).
  2. **Run `f`.**
  3. **After `f`,** for each name in `dirty_projects()`, then `_common` if `common_dirty()`:
     - If `changed_on_disk(name)`, call `store.hold(name)` and return the same Locked error.
     - Otherwise call `save(name)` or `save_common()`.
- **`add_task`:**
  - Call `quick_add_into(store, text, project.unwrap_or(INBOX), QuickAddPlace { section, parent_no }, today)`. A `#project` in the text wins, as in the app.
  - Then, if `note`, `update_task(view.project.name, no, TaskPatch { note: Some(Some(note)), .. })` in the same helper call.
  - Return the new task from the final view.
  - An empty `text` gives Invalid 「タスクの名前が空です」.
- **`update_task`:** map `TaskChanges` to `TaskPatch`.
  - `due` and `start` parse as `%Y-%m-%d`; `due_time` parses as `%H:%M`.
  - `priority` must be 1..=4.
  - `rrule` is checked with `domain::recurrence::first_on_or_after(&rrule, today, due_time)`; an error gives Invalid 「繰り返しの書き方が正しくありません: {e}」.
  - `clear` names set `Some(None)` (or `Some(vec![])` for labels). An unknown name in `clear` is Invalid.
  - A field both set and cleared is Invalid.
  - Any parse error returns before any change (Review Focus 3).
  - Return the updated task.
- **`complete_task`:**
  - Call `complete_task(project, no, done)`.
  - Read the task back from the returned view.
  - Set `advanced = done && task.progress < 100` (a recurring task that moved on), `next_due = task.due` when advanced, and `warnings = view.warnings`.
- **`add_comment`:**
  - Trim the text; an empty text gives Invalid 「コメントが空です」.
  - Check that the task exists through `view(project)`.
  - Build the `Line { id: comments::new_id(now_ms), op: Op::Add, target: None, at: now.to_rfc3339(), author, text: Some(text), files: None }`, then `comments::append`, then `comments::read`, and return the last comment with that id.
  - No xlsx write is needed: call `sync.after_save()` directly.
- **`create_doc` and `update_doc`:**
  - Call `docs::create` and `docs::save` with the config `author` and `now`.
  - `update_doc` reads the current doc first and passes its `updated` as `base_updated`, so the edit is based on the latest version.
  - Return the `Saved` variant as is: the agent must see `conflict` and `recreated`.
  - Call `sync.after_save()` afterwards.

- [ ] **Step 1: Failing tests** (same fixtures as Task 2):
  - `add_task`:
    - plain text goes to the inbox;
    - `#仕事 明日 p1 @電話` parses to project, due, priority and label;
    - `project` + `section` + `parent_no`;
    - `note`;
    - an empty text.
  - `update_task`:
    - each field;
    - `clear: ["due"]` clears the due date, while leaving `due` out keeps it (Review Focus 3);
    - a bad date, a bad time, priority 5, a bad rrule, an unknown clear name, and set+clear each give the error and leave the task unchanged.
  - `complete_task`:
    - plain complete and undo;
    - a daily recurring task gives `advanced: true` with `next_due` the next day.
  - After every write tool, `dirty_projects()` is empty and `common_dirty()` is false, the recorder saw one `after_save`, and re-opening the folder with a new `ProjectStore` shows the change (Review Focus 1).
  - Overwrite guard (Review Focus 2): write a project once, then rewrite its xlsx on disk behind the store's back by copying another valid book over it. The next `update_task` on it either reloads and applies when the store had no unsaved edit, or, for a held project, returns the Locked error and leaves the file unchanged.
  - `add_comment`: author `Claude`, the comment appears in `get_task`, and an empty text is rejected.
  - `create_doc` → `read_doc`.
  - `update_doc` returns `written`. After the file is edited by another `docs::save` with a newer `updated`, a stale `update_doc` returns `conflict`.
- [ ] **Step 2:** Run the tests and see them fail.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** `cargo test -p powertodo-mcp`, `cargo test --workspace`.
- [ ] **Step 5: Commit** `feat(mcp): write tools in the service with immediate saves and sync requests`.

---

### Task 4: Headless sync host and server startup

**Files:**
- Create: `src-tauri/mcp/src/host.rs`, `src-tauri/mcp/src/server.rs`
- Modify: `src-tauri/mcp/src/main.rs`, `src-tauri/mcp/Cargo.toml` (tokio with `rt-multi-thread`, `macros`, `net`, `signal`; pinned)

**Interfaces:**
- Produces:

```rust
// host.rs
pub struct HeadlessHost { /* store: Store, last_status: Mutex<Option<SyncStatusView>> */ }
impl HeadlessHost { pub fn new(store: Store) -> HeadlessHost; pub fn last_status(&self) -> Option<SyncStatusView>; }
impl SyncHost for HeadlessHost { /* see below */ }
pub fn save_dirty(store: &mut ProjectStore) -> AppResult<()>;   // shared with service: saves every dirty project and the common book, holding changed-on-disk ones

// server.rs
pub fn is_loopback(addr: &SocketAddr) -> bool;
pub fn needs_initial_mirror(data_dir_had_xlsx: bool, nas_configured: bool) -> bool;   // true only for a fresh folder with a NAS
pub fn resolve_host(host: &str) -> Result<IpAddr, ResolveError>;                       // IP literal passthrough, else first ToSocketAddrs result
pub async fn run(config: Config) -> Result<(), String>;
```

`SyncHost` for `HeadlessHost` (trait in `core/src/sync/engine.rs`):
- `lock_store`: the shared mutex.
- `saving_keys`: an empty set (saves happen under the store lock).
- `status_changed`: store the status and log its phase.
- `conflict`: log the two file names (they are file names, not contents).
- `projects_reloaded` and `project_list_changed`: lock the store and `save_dirty` (the engine calls them after releasing the lock). Log errors.
- `project_archived`: log.
- The rest keep their defaults.

`run(config)`, in this order:
1. `install_crypto_provider()`.
2. Refuse a non-loopback `config.listen`: 「認証がまだ無いので、ループバックのアドレスでしか待ち受けません: {addr}」.
3. Create `state_dir` if missing.
4. Note whether `data_dir` has any `*.xlsx`.
5. `ProjectStore::open(Paths::new(data_dir), now, true)`, then `save_dirty`.
6. `SyncEngine::new(state_dir)`, `HeadlessHost`. If `config.nas` is set:
   - `resolve_nas_url(url, resolve_host)`;
   - `WebDavBackend::new(resolved, user, password, proxy)`;
   - if `needs_initial_mirror(...)`, `engine.run_mirror(&host, PlanMode::MirrorRemote).await` first. Log the report counts; on failure stop with the error;
   - `engine.set_backend(Some(Arc::new(backend)), BackendKind::Nas, &url)`;
   - `tokio::spawn(engine.clone().run_loop(host.clone()))`.

   Without NAS, log 「NAS が未設定なので同期しません」.
7. Build the `Service` with a `SyncRequester` that calls `engine.request(SyncReason::AfterSave)` (a no-op without NAS).
8. Serve the router from Task 5 on `config.listen` until Ctrl-C or SIGTERM.

Before relying on them, check in `core/src/sync/engine.rs` whether `run_mirror` needs any preparation (the app's `run_mirror_confirmed` passes a generation) and whether `set_backend` already requests a run. Follow what the code requires and note it in the report.

- [ ] **Step 1: Failing tests.**
  - `is_loopback` for `127.0.0.1`, `127.1.2.3`, `[::1]`, `0.0.0.0`, `192.168.1.10`.
  - `needs_initial_mirror` truth table (Review Focus 4).
  - `resolve_host("127.0.0.1")` gives that IP; `resolve_host("localhost")` resolves.
  - `HeadlessHost`: make a project dirty through the store, call `projects_reloaded(&[name])`, and the project is saved (clean, file updated).
  - `save_dirty` holds a project whose file changed on disk and returns the Locked error.
- [ ] **Step 2:** See them fail.
- [ ] **Step 3:** Implement. Move the save loop of Task 3's helper into `host::save_dirty` and call it from `service` too, so there is one copy.
- [ ] **Step 4:** `cargo test -p powertodo-mcp`, `cargo build -p powertodo-mcp`. Then run the binary by hand against a temp folder without NAS:

  ```bash
  POWERTODO_MCP_DATA_DIR=$(mktemp -d) POWERTODO_MCP_STATE_DIR=$(mktemp -d) cargo run -p powertodo-mcp
  ```

  It starts (the router may be a placeholder until Task 5) and stops on Ctrl-C. With `POWERTODO_MCP_LISTEN=0.0.0.0:8787` it refuses to start with the Japanese message.
- [ ] **Step 5: Commit** `feat(mcp): headless sync host and server startup`.

---

### Task 5: MCP tools over Streamable HTTP

**Files:**
- Create: `src-tauri/mcp/src/tools.rs`, `src-tauri/mcp/tests/http.rs`
- Modify: `src-tauri/mcp/src/server.rs` (router), `src-tauri/mcp/Cargo.toml` (`rmcp = { version = "=3.11.0", features = ["server", "macros", "transport-streamable-http-server"] }`, `axum` pinned 0.8.x; dev: `reqwest` with `json`, the workspace's version)

**Interfaces:**
- Produces: `pub struct PowerToDoTools { service: Arc<Service> }` with a `#[tool_router]`, a `ServerHandler`, and `pub fn router(service: Arc<Service>) -> axum::Router` in `server.rs`. It serves `/mcp` with `StreamableHttpService::new(move || Ok(PowerToDoTools::new(service.clone())), LocalSessionManager::default().into(), StreamableHttpServerConfig::default().with_json_response(true))`.

Before writing, read rmcp 3.11.0's own source and README in `~/.cargo/registry/src/*/rmcp-3.11.0/` and `rmcp-macros-3.11.0/` (after `cargo fetch`). Use them for the exact names:
- `tool_router`, `tool`, `tool_handler`;
- `Parameters`;
- `CallToolResult`, `Content`;
- `ErrorData` / `McpError`;
- `ServerInfo`, `Implementation`;
- the `annotations(...)` keys (`title`, `read_only_hint`, `destructive_hint`, `idempotent_hint`, `open_world_hint`);
- the stateless and JSON-response config.

Do not guess an API; adjust this task's sketch to what 3.11.0 has and note each difference in the report.

Tools (names exactly as below, description in Japanese, `title` in Japanese):

| Tool | Title | Annotations | Parameters (all `#[serde(default)]` unless required) | Service call |
|---|---|---|---|---|
| `list_projects` | プロジェクトの一覧 | read_only | none | `list_projects` |
| `list_tasks` | タスクの一覧 | read_only | `view` (`today` \| `overdue` \| `upcoming` \| `all`, default `today`), `project`, `section`, `label`, `include_done` (false), `limit` (100) | `list_tasks` |
| `search_tasks` | タスクを探す | read_only | `query` (required), `include_done` (false), `limit` (50) | `search_tasks` |
| `get_task` | タスクの詳細 | read_only | `project`, `no` (required) | `get_task` |
| `add_task` | タスクを足す | destructive=false, read_only=false | `text` (required, クイック追加の書き方), `project`, `section`, `parent_no`, `note` | `add_task` |
| `update_task` | タスクを直す | destructive | `project`, `no` (required), `title`, `due`, `due_time`, `start`, `priority`, `labels`, `note`, `rrule`, `clear` | `update_task` |
| `complete_task` | タスクを完了にする | destructive | `project`, `no` (required), `done` (default true) | `complete_task` |
| `add_comment` | コメントを足す | destructive=false, read_only=false | `project`, `no`, `text` (required) | `add_comment` |
| `list_docs` | ドキュメントの一覧 | read_only | `project` (required), `section` | `list_docs` |
| `read_doc` | ドキュメントを読む | read_only | `project`, `id` (required) | `read_doc` |
| `create_doc` | ドキュメントを作る | destructive=false, read_only=false | `project`, `title`, `body` (required), `section` | `create_doc` |
| `update_doc` | ドキュメントを直す | destructive | `project`, `id` (required), `title`, `body` (at least one) | `update_doc` |

- Every tool runs its service call in `tokio::task::spawn_blocking`, because the store uses a std mutex and file I/O.
- On `Ok`, it returns `CallToolResult::success(vec![Content::text(serde_json::to_string(&value))])`. Add structured content too if 3.11.0 supports it simply.
- On `Err(AppError)`, it returns a tool error result (`is_error: true`) whose text is the Japanese message, not a protocol error.
- Log one line per call: `tool=<name> ok|err=<kind> ms=<n>`.
- Server info:
  - name `powertodo`, the crate's version;
  - instructions (Japanese, short): 「PowerToDo のタスクとドキュメントを読み書きします。日付は YYYY-MM-DD、時刻は HH:MM。タスクは project と no で指します。」

- [ ] **Step 1: Failing HTTP test** `tests/http.rs`:
  - Build a temp data folder with a project and a task.
  - `Service` with a recorder, `router(service)` served on `127.0.0.1:0` (tokio listener).
  - With `reqwest`, POST JSON-RPC to `/mcp`: `initialize` (send the protocol version 3.11.0 expects; read it from rmcp's README or tests), then `tools/list`. Check:
    - the 12 names;
    - each tool has a `title`;
    - read tools have `readOnlyHint: true`, and `update_task`, `complete_task` and `update_doc` have `destructiveHint: true`.
  - `tools/call` `list_projects`: contains the project.
  - `tools/call` `add_task` `{"text": "テスト 明日"}`: the result text parses as a task due tomorrow, and the recorder saw `after_save`.
  - `tools/call` `get_task` with an unknown No gives `isError: true` with 「見つかりません」.
  - Use the session header if 3.11.0 requires it (stateless by default per its README).
- [ ] **Step 2:** See it fail.
- [ ] **Step 3:** Implement `tools.rs` and wire `router` into `server::run`.
- [ ] **Step 4:** `cargo test -p powertodo-mcp`, `cargo test --workspace`. Then by hand:
  - run the binary against a temp folder;
  - run `npx @modelcontextprotocol/inspector` (Streamable HTTP, `http://127.0.0.1:8787/mcp`) if Node is available, list tools and call `list_projects`.

  Record what you saw. If the Inspector cannot run here, say so.
- [ ] **Step 5: Commit** `feat(mcp): MCP tools over Streamable HTTP`.

---

### Task 6: Guard, CI and docs

**Files:**
- Modify: `scripts/check-core-deps.sh`, `.github/workflows/ci.yml`, `CLAUDE.md`, `docs/internal/architecture.md`, `docs/internal/README.md`
- Create: `docs/internal/duet-mcp.md`

- [ ] **Step 1: Guard.** Make `scripts/check-core-deps.sh` check both `powertodo-core` and `powertodo-mcp`: loop over the two package names and print one line per package. Check that it still fails when `tauri = "2"` is added to `mcp/Cargo.toml`, then remove the line again.
- [ ] **Step 2: CI.** On Linux only, after the core build step, add `cargo build --manifest-path src-tauri/Cargo.toml -p powertodo-mcp`. `cargo test --workspace` already covers the crate.
- [ ] **Step 3: Docs** (Japanese, short):
  - `docs/internal/duet-mcp.md`:
    - what `powertodo-mcp` is (link the spec);
    - the environment variables (a table);
    - how to run it locally without and with NAS;
    - how to try it with MCP Inspector;
    - the tools (a table: name, read/write, what it does);
    - what it writes and where (data folder vs state folder);
    - the loopback-only rule until plan 3;
    - the first-start mirror of an empty folder.
  - `docs/internal/README.md`: link it.
  - `docs/internal/architecture.md`: one paragraph on `src-tauri/mcp`.
  - `CLAUDE.md` 構成: a line `  mcp/              Claude Duet 用の MCP サーバー (powertodo-mcp)。core だけを使う`.
- [ ] **Step 4: Checks.** `cargo test --workspace`, `cargo build`, `scripts/check-core-deps.sh`, `npm run test:docs` (run `npm ci` first if needed).
- [ ] **Step 5: Commit** `docs(mcp): run and try the Duet MCP server; CI builds and guards it`.

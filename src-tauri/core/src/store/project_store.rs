//! In-memory project store: the common workbook plus every project workbook, edited in memory
//! and written back on request.
//!
//! The store never writes task changes by itself. Mutations mark the project dirty
//! (`dirty_projects`); the caller (the debounce in `commands`) decides when to call `save`.
//! A failed `save` keeps the project dirty and the in-memory data untouched, so the next
//! attempt writes everything again. Structural changes (create / rename / delete a project)
//! touch files immediately; the matching update of the common workbook is attempted at once
//! and, if it fails, left to `save_common` (`common_dirty`).
//!
//! Task numbers: the next No. is max + 1 over the tasks and the invalid rows of the project,
//! and never goes below the highest No. seen in this session (`high_water`), so a number is
//! not reused even after its task was deleted, nor after a `reload`. The workbook has no memory
//! of deleted rows, so after a restart the highest deleted No. can be handed out again.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use chrono::{Datelike, NaiveDate, NaiveDateTime, NaiveTime};
use serde::Serialize;

use super::activity;
use super::comments;
use super::common_book::{
    COMMON_FILE, CommonBook, ProductivitySettings, Settings, read_common_book, write_common_book,
};
use super::external::{Fingerprint, Verdict, fingerprint, verdict};
pub(crate) use super::paths::CONFLICT_MARK;
use super::paths::{Paths, validate_project_name};
use super::project_book::{
    ProjectBook, created_at_sentinel, read_project_book, write_project_book,
};
use crate::domain::dates::business_days;
use crate::domain::ids::next_no;
use crate::domain::{
    INBOX, InvalidRow, Label, Placement, Position, Project, Section, TODAY_ORDER, Task, TaskInput,
    TaskPatch,
};
use crate::domain::{recurrence, reminders};
use crate::error::{AppError, AppResult};

pub(super) const DEFAULT_COLOR: &str = "var(--color-text-muted)";

#[derive(Debug, Clone)]
pub enum LoadedProject {
    Ok(ProjectBook),
    /// The file could not be read; the message is shown to the user. The file is never
    /// overwritten while in this state.
    Failed(String),
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectSummary {
    pub name: String,
    pub color: String,
    pub order: u32,
    pub favorite: bool,
    pub inbox: bool,
    pub archived: bool,
    /// Tasks that are not finished (progress < 100); 0 when the project failed to load.
    pub task_count: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub load_error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectView {
    pub project: Project,
    pub sections: Vec<Section>,
    pub tasks: Vec<Task>,
    pub invalid_rows: Vec<InvalidRow>,
    /// Messages for the UI about the operation that produced this view (e.g. a recurrence that
    /// could not be read when completing a task).
    #[serde(default)]
    pub warnings: Vec<String>,
}

pub struct ProjectStore {
    paths: Paths,
    pub(super) common: CommonBook,
    pub(super) books: BTreeMap<String, LoadedProject>,
    pub(super) dirty: BTreeSet<String>,
    pub(super) common_dirty: bool,
    high_water: BTreeMap<String, u32>,
    /// What each workbook looked like on disk right after we last wrote or read it, keyed by
    /// project name or `"_common"`. A watcher event whose file still matches is our own write.
    last_written: BTreeMap<String, Fingerprint>,
    /// The subtasks that completing a recurring parent reset (spec §12), keyed by project and
    /// parent No., with their previous completion time. The undo of that completion reads them
    /// back, so it re-completes exactly those. In memory only; the next recurring completion of
    /// the same parent replaces it.
    recurring_resets: BTreeMap<(String, u32), Vec<(u32, Option<NaiveDateTime>)>>,
    /// Projects (or `"_common"`) whose file changed on disk while they had unsaved edits. Not
    /// written until the user chooses to reload or overwrite.
    held: BTreeSet<String>,
    /// The device id completions are logged under (`_activity/<device>.jsonl`). `None` records
    /// nothing (tests and callers that do not take part in the log).
    activity_device: Option<String>,
    /// The `done` line this run wrote last for each open task, so a reopening finds it without
    /// reading the log.
    last_done: BTreeMap<(String, u32), activity::Entry>,
    clock: Box<dyn Fn() -> NaiveDateTime + Send>,
}

/// Key of the common workbook in `last_written` / `held` (same as the saver's key).
const COMMON_KEY: &str = "_common";

/// What one edit completed (the tasks as they are now) and reopened (task Nos.).
struct Changes {
    now: NaiveDateTime,
    completed: Vec<Task>,
    reopened: Vec<u32>,
}

/// Values a mutation needs besides the book itself.
struct Ctx {
    now: NaiveDateTime,
    display_name: String,
    settings: Settings,
    high_water: u32,
}

pub(super) fn invalid(message: impl Into<String>) -> AppError {
    AppError::Invalid {
        message: message.into(),
    }
}

/// The error for any operation on a project whose workbook failed to load.
fn load_failed(name: &str, message: &str) -> AppError {
    AppError::Corrupt {
        message: format!("「{name}」は読み込めていません: {message}"),
    }
}

fn not_found(message: impl Into<String>) -> AppError {
    AppError::NotFound {
        message: message.into(),
    }
}

fn all_nos(book: &ProjectBook) -> impl Iterator<Item = u32> + '_ {
    book.tasks
        .iter()
        .map(|t| t.no)
        .chain(book.invalid_rows.iter().filter_map(|r| r.no))
}

fn next_no_for(book: &ProjectBook, high_water: u32) -> u32 {
    next_no(all_nos(book).chain(std::iter::once(high_water)))
}

/// `due_time` only means something with a `due`, and a 00:00 time cannot be told from a
/// date-only value after a round trip through Excel, so it is stored as "no time".
fn normalize_due(t: &mut Task) {
    if t.due.is_none() || t.due_time == Some(NaiveTime::MIN) {
        t.due_time = None;
    }
}

pub(super) fn recompute_days(book: &mut ProjectBook, holidays: &[NaiveDate]) {
    for t in &mut book.tasks {
        t.days = match (t.start, t.due) {
            (Some(s), Some(d)) => Some(business_days(s, d, holidays)),
            _ => None,
        };
    }
}

/// Adds the default reminder to a task that has a due date and time but no reminder.
fn apply_default_reminder(t: &mut Task, settings: &Settings) {
    if t.due.is_some()
        && t.due_time.is_some()
        && t.reminders.is_empty()
        && let Some(code) = &settings.default_reminder
    {
        t.reminders.push(code.clone());
    }
}

/// Fills `rrule_label` (display text) for tasks that repeat. Never stored.
fn label_recurrence(t: &mut Task) {
    t.rrule_label = t
        .rrule
        .as_ref()
        .map(|r| recurrence::summarize(r).unwrap_or_else(|| r.clone()));
}

fn non_empty(s: &str) -> Option<String> {
    let t = s.trim();
    (!t.is_empty()).then(|| t.to_string())
}

/// Frees the place right before / after sibling `anchor` (same section and parent) and returns
/// its 並び順. The siblings are first numbered 1, 2, ... in their shown order (並び順, then book
/// order), so tied orders (two PCs appending offline, a hand-edited book) still put the new
/// task next to the anchor. Only 並び順 changes, which the task-level sync does not treat as an edit.
fn make_room(
    book: &mut ProjectBook,
    category: &Option<String>,
    parent: Option<u32>,
    anchor: u32,
    after: bool,
) -> u32 {
    let mut sibs: Vec<usize> = (0..book.tasks.len())
        .filter(|&i| &book.tasks[i].category == category && book.tasks[i].parent_no == parent)
        .collect();
    sibs.sort_by_key(|&i| (book.tasks[i].order, i));
    let pos = sibs
        .iter()
        .position(|&i| book.tasks[i].no == anchor)
        .unwrap_or(sibs.len());
    let at = pos + usize::from(after);
    for (k, &i) in sibs.iter().enumerate() {
        let n = k + 1 + usize::from(k >= at);
        book.tasks[i].order = u32::try_from(n).unwrap_or(u32::MAX);
    }
    u32::try_from(at + 1).unwrap_or(u32::MAX)
}

/// Indices (in book order) of the task `no` and all of its descendants.
fn subtree(book: &ProjectBook, no: u32) -> Vec<usize> {
    let mut set = BTreeSet::from([no]);
    loop {
        let before = set.len();
        for t in &book.tasks {
            if t.parent_no.is_some_and(|p| set.contains(&p)) {
                set.insert(t.no);
            }
        }
        if set.len() == before {
            break;
        }
    }
    book.tasks
        .iter()
        .enumerate()
        .filter(|(_, t)| set.contains(&t.no))
        .map(|(i, _)| i)
        .collect()
}

fn sections_of(book: &ProjectBook) -> Vec<Section> {
    book.sections
        .iter()
        .enumerate()
        .map(|(i, name)| Section {
            project: book.project.clone(),
            name: name.clone(),
            order: i as u32,
        })
        .collect()
}

fn find_task(book: &ProjectBook, no: u32) -> AppResult<usize> {
    book.tasks
        .iter()
        .position(|t| t.no == no)
        .ok_or_else(|| not_found(format!("タスク No.{no} が見つかりません")))
}

fn check_section(book: &ProjectBook, name: &str) -> AppResult<()> {
    if book.sections.iter().any(|s| s == name) {
        Ok(())
    } else {
        Err(not_found(format!("セクション「{name}」がありません")))
    }
}

fn same_file(a: &Path, b: &Path) -> bool {
    matches!((a.canonicalize(), b.canonicalize()), (Ok(x), Ok(y)) if x == y)
}

/// Files that are not project workbooks: Excel lock files (`~$`), our temp files (`.`), the
/// common workbook / other reserved names (`_`), and sync conflict copies (`CONFLICT_MARK` is
/// not a valid project name: the copies stay in the folder for the user to open in Excel;
/// listing them would put a project into the common workbook whose file never reaches the
/// other PCs). Only the exact extension `.xlsx` counts, as in `is_sync_target`.
pub(crate) fn adoptable_stem(path: &Path) -> Option<String> {
    let ext = path.extension()?.to_str()?;
    if ext != "xlsx" {
        return None;
    }
    let stem = path.file_stem()?.to_str()?;
    if stem.starts_with(['.', '~', '_']) || validate_project_name(stem).is_err() {
        return None;
    }
    Some(stem.to_string())
}

/// The key of a data-folder file name in `last_written` / `held` / the saver: the project name,
/// or `"_common"` for the common workbook. `None` for any other file (not ours to load).
pub fn file_key(name: &str) -> Option<String> {
    if name.contains(['/', '\\']) {
        return None;
    }
    if name == COMMON_FILE {
        return Some(COMMON_KEY.to_string());
    }
    adoptable_stem(Path::new(name))
}

/// A downloaded workbook, written to a temp file next to its place and read back successfully.
/// [`ProjectStore::install_download`] renames it into place; dropping it removes the temp file.
pub struct StagedDownload {
    name: String,
    tmp: tempfile::NamedTempFile,
}

/// Writes `bytes` (the downloaded `name`) to a temp file in `data_dir` and reads it as a
/// project workbook (or the common workbook) before anything is replaced. A file this version
/// cannot read (another PC on a newer app version, a broken upload) is `Corrupt`
/// 「「name」を同期先から読み込めません」, and the local file stays as it is.
pub fn stage_download(data_dir: &Path, name: &str, bytes: &[u8]) -> AppResult<StagedDownload> {
    use std::io::Write as _;
    let mut tmp = tempfile::Builder::new()
        .prefix(".powertodo-")
        .suffix(".tmp")
        .tempfile_in(data_dir)?;
    tmp.write_all(bytes)?;
    tmp.as_file().sync_all()?;
    let read = if name == COMMON_FILE {
        read_common_book(tmp.path()).map(|_| ())
    } else {
        read_project_book(tmp.path()).map(|_| ())
    };
    if let Err(e) = read {
        return Err(AppError::Corrupt {
            message: format!("「{name}」を同期先から読み込めません ({e})"),
        });
    }
    Ok(StagedDownload {
        name: name.to_string(),
        tmp,
    })
}

/// Comment files follow a task or project change after that change happened (spec ① §3.5). A failure must not undo
/// the change: the comment file stays where it is (it can be moved back by hand) and the failure is logged.
fn comments_follow(result: AppResult<()>) {
    if let Err(e) = result {
        eprintln!("comment files did not follow: {e}");
    }
}

/// Document files (`_docs/`) follow a project or section change the same way as comment files.
fn docs_follow(result: AppResult<()>) {
    if let Err(e) = result {
        eprintln!("document files did not follow: {e}");
    }
}

/// `<dir>/<stem> (<tag>).xlsx`, or `<stem> (<tag>-2).xlsx`, `-3`, … when that name is taken.
fn free_archive_path(dir: &Path, stem: &str, tag: &str) -> PathBuf {
    let mut n = 1;
    loop {
        let dest = dir.join(archive_file_name(stem, tag, n));
        if !dest.exists() {
            return dest;
        }
        n += 1;
    }
}

/// The `n`th candidate name in an archive folder (local or on the NAS): `<stem> (<tag>).xlsx`,
/// then `<stem> (<tag>-2).xlsx`, `-3`, ….
pub fn archive_file_name(stem: &str, tag: &str, n: u32) -> String {
    if n <= 1 {
        format!("{stem} ({tag}).xlsx")
    } else {
        format!("{stem} ({tag}-{n}).xlsx")
    }
}

impl ProjectStore {
    /// Opens the data folder. With `create` the folder is created when missing; without it a
    /// missing folder is `NotFound` and nothing is created (e.g. a drive that is not mounted).
    /// The common workbook and the inbox are created when missing. Then it reads the common
    /// workbook and every project workbook. A workbook that cannot be read
    /// becomes `LoadedProject::Failed` and does not stop the others. `.xlsx` files in the
    /// folder that the common workbook does not list are adopted as projects.
    /// Projects normalized while loading come back dirty (see `load_from_disk`); the caller
    /// should schedule saves for `dirty_projects` (and the common workbook if `common_dirty`).
    pub fn open(
        paths: Paths,
        clock: impl Fn() -> NaiveDateTime + Send + 'static,
        create: bool,
    ) -> AppResult<Self> {
        if !create && !paths.data_dir.is_dir() {
            return Err(not_found(format!(
                "データフォルダが見つかりません: {}",
                paths.data_dir.display()
            )));
        }
        std::fs::create_dir_all(&paths.data_dir)?;
        let common_path = paths.common();
        let is_new = !common_path.exists();
        let common = if is_new {
            CommonBook::new_default()
        } else {
            read_common_book(&common_path)?
        };
        let mut store = ProjectStore {
            paths,
            common,
            books: BTreeMap::new(),
            dirty: BTreeSet::new(),
            common_dirty: is_new,
            high_water: BTreeMap::new(),
            last_written: BTreeMap::new(),
            recurring_resets: BTreeMap::new(),
            held: BTreeSet::new(),
            activity_device: None,
            last_done: BTreeMap::new(),
            clock: Box::new(clock),
        };
        if !is_new {
            store.record_written(COMMON_KEY, &common_path);
        }

        if !store.common.projects.iter().any(|p| p.name == INBOX) {
            store.common.projects.insert(
                0,
                Project {
                    name: INBOX.into(),
                    color: DEFAULT_COLOR.into(),
                    order: 0,
                    favorite: false,
                    inbox: true,
                    archived: false,
                },
            );
            store.common_dirty = true;
        }
        store.adopt_unlisted();
        if is_new {
            store.save_common()?;
        } else if store.common_dirty {
            let _ = store.save_common();
        }

        let names: Vec<String> = store
            .common
            .projects
            .iter()
            .map(|p| p.name.clone())
            .collect();
        for name in names {
            let loaded = store.load_from_disk(&name);
            store.books.insert(name, loaded);
        }
        store.prune_view_options(true);
        Ok(store)
    }

    pub fn paths(&self) -> &Paths {
        &self.paths
    }

    fn now(&self) -> NaiveDateTime {
        (self.clock)()
    }

    /// Today by the store clock (the one the activity log uses).
    pub fn today(&self) -> NaiveDate {
        self.now().date()
    }

    fn adopt_unlisted(&mut self) {
        let Ok(entries) = std::fs::read_dir(&self.paths.data_dir) else {
            return;
        };
        let mut names: Vec<String> = entries
            .filter_map(Result::ok)
            .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
            .filter_map(|e| adoptable_stem(&e.path()))
            .filter(|n| !self.common.projects.iter().any(|p| &p.name == n))
            .collect();
        names.sort();
        for name in names {
            let order = self.next_project_order();
            self.common.projects.push(Project {
                name,
                color: DEFAULT_COLOR.into(),
                order,
                favorite: false,
                inbox: false,
                archived: false,
            });
            self.common_dirty = true;
        }
    }

    fn next_project_order(&self) -> u32 {
        self.common
            .projects
            .iter()
            .map(|p| p.order)
            .max()
            .map_or(0, |m| m.saturating_add(1))
    }

    /// Reads `<name>.xlsx` (creating an empty inbox when it is missing) and normalizes what
    /// the file may not have: the project column, a missing 作成日時, categories that are not
    /// in the section list. Sets the dirty flag when it changed anything, so a project can be
    /// dirty right after `open` / `reload` without any user edit. Callers that open or reload
    /// should schedule a save for whatever `dirty_projects` reports, so the normalized file is
    /// written and the project does not look like it has unsaved edits (the `commands` layer
    /// does this).
    fn load_from_disk(&mut self, name: &str) -> LoadedProject {
        self.dirty.remove(name);
        match self.read_normalized(name) {
            Ok((book, changed)) => {
                if changed {
                    self.dirty.insert(name.to_string());
                }
                LoadedProject::Ok(book)
            }
            Err(message) => LoadedProject::Failed(message),
        }
    }

    /// The reading half of `load_from_disk`: the normalized book and whether normalization
    /// changed anything. Leaves the store's books and dirty flags alone, so a failure can be
    /// ignored by the caller. On success it records the file's fingerprint and raises the
    /// high-water mark.
    fn read_normalized(&mut self, name: &str) -> Result<(ProjectBook, bool), String> {
        let path = self.paths.project(name).map_err(|e| e.to_string())?;
        if !path.exists() {
            if name != INBOX {
                return Err(format!("ファイルが見つかりません: {}", path.display()));
            }
            let book = self.empty_book(name);
            write_project_book(&path, &book, self.now().date(), &self.common.holidays)
                .map_err(|e| e.to_string())?;
        }
        let mut book = read_project_book(&path).map_err(|e| e.to_string())?;
        // What we just read is the state we know about.
        self.record_written(name, &path);

        let now = self.now();
        let mut changed = book.project != name;
        book.project = name.to_string();
        for t in &mut book.tasks {
            if t.project != name {
                t.project = name.to_string();
                changed = true;
            }
            if t.created_at == created_at_sentinel() {
                t.created_at = now;
                changed = true;
            }
            if let Some(c) = &t.category
                && !book.sections.contains(c)
            {
                book.sections.push(c.clone());
                changed = true;
            }
        }
        recompute_days(&mut book, &self.common.holidays);
        if let Some(max) = all_nos(&book).max() {
            let h = self.high_water.entry(name.to_string()).or_insert(0);
            *h = (*h).max(max);
        }
        Ok((book, changed))
    }

    fn empty_book(&self, name: &str) -> ProjectBook {
        ProjectBook {
            project: name.to_string(),
            assignees: vec![self.common.settings.display_name.clone()],
            ..Default::default()
        }
    }

    fn ok_book(&self, name: &str) -> AppResult<&ProjectBook> {
        match self.books.get(name) {
            Some(LoadedProject::Ok(b)) => Ok(b),
            Some(LoadedProject::Failed(m)) => Err(load_failed(name, m)),
            None => Err(not_found(format!("プロジェクト「{name}」がありません"))),
        }
    }

    fn summary(&self, p: &Project) -> ProjectSummary {
        let (task_count, load_error) = match self.books.get(&p.name) {
            Some(LoadedProject::Ok(b)) => {
                // The rows the list shows: open, under open ancestors only.
                (
                    crate::domain::views::visible_open(&b.tasks)
                        .into_iter()
                        .filter(|v| *v)
                        .count(),
                    None,
                )
            }
            Some(LoadedProject::Failed(m)) => (0, Some(m.clone())),
            None => (0, None),
        };
        ProjectSummary {
            name: p.name.clone(),
            color: p.color.clone(),
            order: p.order,
            favorite: p.favorite,
            inbox: p.inbox,
            archived: p.archived,
            task_count: task_count as u32,
            load_error,
        }
    }

    /// All projects, ordered by 並び順 (the inbox first among equals).
    /// The highest No. this session handed out for project `name` (numbers are never reused).
    pub fn high_water(&self, name: &str) -> u32 {
        self.high_water.get(name).copied().unwrap_or(0)
    }

    /// The holidays of the common workbook (to write a project workbook as the store does).
    pub fn holidays(&self) -> Vec<NaiveDate> {
        self.common.holidays.clone()
    }

    pub fn summaries(&self) -> Vec<ProjectSummary> {
        let mut projects: Vec<&Project> = self.common.projects.iter().collect();
        projects.sort_by(|a, b| (a.order, !a.inbox, &a.name).cmp(&(b.order, !b.inbox, &b.name)));
        projects.into_iter().map(|p| self.summary(p)).collect()
    }

    pub fn view(&self, name: &str) -> AppResult<ProjectView> {
        let project = self
            .common
            .projects
            .iter()
            .find(|p| p.name == name)
            .cloned()
            .ok_or_else(|| not_found(format!("プロジェクト「{name}」がありません")))?;
        let book = self.ok_book(name)?;
        Ok(ProjectView {
            project,
            sections: sections_of(book),
            tasks: book
                .tasks
                .iter()
                .cloned()
                .map(|mut t| {
                    label_recurrence(&mut t);
                    t
                })
                .collect(),
            invalid_rows: book.invalid_rows.clone(),
            warnings: Vec::new(),
        })
    }

    /// Re-reads the project's file. Also the way to retry a project that failed to load.
    /// Refuses (`Unsaved`) while the project has unsaved changes, so a reload never drops
    /// edits silently; `reload_discarding` is the explicit "throw them away" variant.
    /// Like `open`, the result can be dirty from load-time normalization; see `load_from_disk`.
    pub fn reload(&mut self, name: &str) -> AppResult<ProjectView> {
        if self.dirty.contains(name) {
            return Err(AppError::Unsaved {
                message: "未保存の変更があります。破棄して読み直す場合は確認してください。".into(),
            });
        }
        self.reload_discarding(name)
    }

    /// Re-reads the project's file, discarding any unsaved changes in memory.
    pub fn reload_discarding(&mut self, name: &str) -> AppResult<ProjectView> {
        if !self.common.projects.iter().any(|p| p.name == name) {
            return Err(not_found(format!("プロジェクト「{name}」がありません")));
        }
        let loaded = self.load_from_disk(name);
        self.books.insert(name.to_string(), loaded);
        self.view(name)
    }

    // ---- projects ----

    pub fn create_project(&mut self, name: &str, color: &str) -> AppResult<ProjectSummary> {
        let path = self.paths.project(name)?;
        if name == INBOX || self.common.projects.iter().any(|p| p.name == name) {
            return Err(invalid(format!("プロジェクト「{name}」は既にあります")));
        }
        if path.exists() {
            return Err(invalid(format!(
                "「{}」という名前のファイルが既にあります",
                path.display()
            )));
        }
        let book = self.empty_book(name);
        write_project_book(&path, &book, self.now().date(), &self.common.holidays)?;
        self.record_written(name, &path);

        let project = Project {
            name: name.to_string(),
            color: non_empty(color).unwrap_or_else(|| DEFAULT_COLOR.to_string()),
            order: self.next_project_order(),
            favorite: false,
            inbox: false,
            archived: false,
        };
        self.common.projects.push(project.clone());
        self.books.insert(name.to_string(), LoadedProject::Ok(book));
        self.common_dirty = true;
        self.save_common_unless_held();
        Ok(self.summary(&project))
    }

    pub fn rename_project(&mut self, name: &str, new_name: &str) -> AppResult<ProjectSummary> {
        if name == INBOX {
            return Err(invalid("受信トレイの名前は変えられません"));
        }
        let idx = self
            .common
            .projects
            .iter()
            .position(|p| p.name == name)
            .ok_or_else(|| not_found(format!("プロジェクト「{name}」がありません")))?;
        if new_name == name {
            return Ok(self.summary(&self.common.projects[idx]));
        }
        let new_path = self.paths.project(new_name)?;
        if new_name == INBOX || self.common.projects.iter().any(|p| p.name == new_name) {
            return Err(invalid(format!("プロジェクト「{new_name}」は既にあります")));
        }
        let old_path = self.paths.project(name)?;
        if new_path.exists() && !same_file(&old_path, &new_path) {
            return Err(invalid(format!(
                "「{}」という名前のファイルが既にあります",
                new_path.display()
            )));
        }
        if old_path.exists() {
            std::fs::rename(&old_path, &new_path)?;
        }
        comments_follow(comments::rename_project(&self.paths, name, new_name));
        docs_follow(crate::store::docs::rename_project(&self.paths, name, new_name));
        // The renamed file is the same file: carry over what we know about it.
        self.last_written.remove(name);
        self.record_written(new_name, &new_path);
        if self.held.remove(name) {
            self.held.insert(new_name.to_string());
        }

        self.common.projects[idx].name = new_name.to_string();
        if let Some(extra) = self.common.project_extra.remove(name) {
            self.common
                .project_extra
                .insert(new_name.to_string(), extra);
        }
        let loaded = match self.books.remove(name) {
            Some(LoadedProject::Ok(mut b)) => {
                b.project = new_name.to_string();
                for t in &mut b.tasks {
                    t.project = new_name.to_string();
                }
                // The project column of every task changed: rewrite the file.
                self.dirty.insert(new_name.to_string());
                LoadedProject::Ok(b)
            }
            Some(failed) => failed,
            None => LoadedProject::Failed("読み込まれていません".into()),
        };
        self.books.insert(new_name.to_string(), loaded);
        self.dirty.remove(name);
        if let Some(h) = self.high_water.remove(name) {
            self.high_water.insert(new_name.to_string(), h);
        }
        // The old name may be reused for a new project whose numbers start again.
        let resets = std::mem::take(&mut self.recurring_resets);
        self.recurring_resets = resets
            .into_iter()
            .map(|((p, n), r)| ((if p == name { new_name.to_string() } else { p }, n), r))
            .collect();
        self.follow_view_option(super::view_options::PROJECT, name, Some(new_name));
        self.follow_view_option(super::calendar_link::PREFIX, name, Some(new_name));
        self.common_dirty = true;
        self.save_common_unless_held();
        Ok(self.summary(&self.common.projects[idx]))
    }

    /// Renames (when `new_name` differs) and recolors a project. A blank color keeps the old one.
    pub fn update_project(
        &mut self,
        name: &str,
        new_name: &str,
        color: &str,
    ) -> AppResult<ProjectSummary> {
        if new_name != name {
            self.rename_project(name, new_name)?;
        }
        let idx = self.project_index(new_name)?;
        if let Some(c) = non_empty(color) {
            self.common.projects[idx].color = c;
            self.common_dirty = true;
            self.save_common_unless_held();
        }
        Ok(self.summary(&self.common.projects[idx]))
    }

    pub fn set_project_favorite(
        &mut self,
        name: &str,
        favorite: bool,
    ) -> AppResult<ProjectSummary> {
        let idx = self.project_index(name)?;
        self.common.projects[idx].favorite = favorite;
        self.common_dirty = true;
        self.save_common_unless_held();
        Ok(self.summary(&self.common.projects[idx]))
    }

    /// Hides (or brings back) a project: only a mark in the common workbook, the file stays.
    /// The inbox cannot be archived.
    pub fn set_project_archived(
        &mut self,
        name: &str,
        archived: bool,
    ) -> AppResult<ProjectSummary> {
        if name == INBOX && archived {
            return Err(invalid("受信トレイはアーカイブできません"));
        }
        let idx = self.project_index(name)?;
        self.common.projects[idx].archived = archived;
        self.common_dirty = true;
        self.save_common_unless_held();
        Ok(self.summary(&self.common.projects[idx]))
    }

    /// The project's workbook path, for "open in Excel" / "show in Finder": only a listed
    /// project whose file exists (the name goes through `Paths::project`'s safe-name check).
    pub fn project_file(&self, name: &str) -> AppResult<PathBuf> {
        self.project_index(name)?;
        let path = self.paths.project(name)?;
        if !path.is_file() {
            return Err(not_found(format!(
                "「{}」のファイルがありません",
                path.display()
            )));
        }
        Ok(path)
    }

    pub fn is_archived(&self, name: &str) -> bool {
        self.common
            .projects
            .iter()
            .any(|p| p.name == name && p.archived)
    }

    fn project_index(&self, name: &str) -> AppResult<usize> {
        self.common
            .projects
            .iter()
            .position(|p| p.name == name)
            .ok_or_else(|| not_found(format!("プロジェクト「{name}」がありません")))
    }

    /// Moves `<name>.xlsx` to `archive/<name> (YYYYMMDD-HHMM).xlsx` (never deletes it) and
    /// removes the project from the common workbook. Unsaved changes are written first so the
    /// archive holds the latest state; if that write fails, its error is returned and the
    /// project is left as it was (still listed, still dirty, file not moved). A project that
    /// is held, or has unsaved edits while its file changed on disk since we read it, is refused
    /// (`Unsaved`) without writing: saving first would overwrite the external change, and
    /// archiving the file would take the external change away before the user chose.
    pub fn delete_project(&mut self, name: &str) -> AppResult<()> {
        if name == INBOX {
            return Err(invalid("受信トレイは削除できません"));
        }
        if !self.common.projects.iter().any(|p| p.name == name) {
            return Err(not_found(format!("プロジェクト「{name}」がありません")));
        }
        // A clean project has nothing of ours to overwrite, and archiving moves the file as it
        // is (a file that failed to load has no recorded fingerprint, so it always reads as
        // "changed": it must stay deletable). Only unsaved edits make the disk state matter.
        if self.is_held(name) || (self.dirty.contains(name) && self.changed_on_disk(name)) {
            return Err(AppError::Unsaved {
                message: format!(
                    "「{name}」は Excel で変更されています。帯の操作で解決してから削除してください"
                ),
            });
        }
        if self.dirty.contains(name) {
            self.save(name)?;
        }
        if let Ok(path) = self.paths.project(name)
            && path.exists()
        {
            self.move_to_archive(&path, name)?;
        }
        comments_follow(comments::archive(&self.paths, name, None, self.now()));
        docs_follow(crate::store::docs::archive(&self.paths, name, None, self.now()));
        self.common.projects.retain(|p| p.name != name);
        self.common.project_extra.remove(name);
        self.books.remove(name);
        self.dirty.remove(name);
        self.high_water.remove(name);
        self.recurring_resets.retain(|(p, _), _| p != name);
        self.last_written.remove(name);
        self.held.remove(name);
        self.follow_view_option(super::view_options::PROJECT, name, None);
        self.follow_view_option(super::calendar_link::PREFIX, name, None);
        self.common_dirty = true;
        self.save_common_unless_held();
        Ok(())
    }

    /// Moves `path` to `archive/<stem> (YYYYMMDD-HHMM).xlsx` (`-2`, `-3`, … when taken).
    fn move_to_archive(&self, path: &Path, stem: &str) -> AppResult<PathBuf> {
        let dir = self.paths.archive_dir();
        std::fs::create_dir_all(&dir)?;
        let stamp = self.now().format("%Y%m%d-%H%M").to_string();
        let dest = free_archive_path(&dir, stem, &stamp);
        std::fs::rename(path, &dest)?;
        Ok(dest)
    }

    // ---- sync (Phase 4 仕様 §3.4) ----

    /// The key and the path of a file the sync may write. `name` must be the exact file name the
    /// store uses (`<project>.xlsx` or the common workbook), so the file read back is this one.
    fn sync_file(&self, name: &str) -> AppResult<(String, PathBuf)> {
        let not_ours = || invalid(format!("「{name}」は同期できるファイル名ではありません"));
        let key = file_key(name).ok_or_else(not_ours)?;
        let path = if key == COMMON_KEY {
            self.paths.common()
        } else {
            self.paths.project(&key)?
        };
        if path.file_name().and_then(|n| n.to_str()) != Some(name) {
            return Err(not_ours());
        }
        Ok((key, path))
    }

    /// Writes a file fetched by the sync: checked first ([`stage_download`]; an unreadable one
    /// changes nothing), then renamed over `<data>/<name>` and its fingerprint recorded as our
    /// own write, so the watcher does not take it for an external change. The caller loads it
    /// next (`reload_external`, `adopt_new_file` or `reload_common`). The caller must have
    /// checked that the key has no unsaved, held or in-flight edits. The engine stages without
    /// the store lock and calls [`ProjectStore::install_download`]; tests use this.
    #[cfg(test)]
    pub fn write_downloaded(&mut self, name: &str, bytes: &[u8]) -> AppResult<()> {
        let staged = stage_download(&self.paths.data_dir, name, bytes)?;
        self.install_download(staged)
    }

    /// Puts a download staged without the store lock ([`stage_download`]) over
    /// `<data>/<name>` and records it as our own write (see `write_downloaded`).
    pub fn install_download(&mut self, staged: StagedDownload) -> AppResult<()> {
        let (key, path) = self.sync_file(&staged.name)?;
        staged
            .tmp
            .persist(&path)
            .map_err(|e| AppError::from(e.error))?;
        self.record_written(&key, &path);
        Ok(())
    }

    /// `key` (a project name or `"_common"`) is still what a fresh data folder starts with, as
    /// in memory and on disk: an inbox without tasks, sections or invalid rows; a common
    /// workbook listing only the inbox, with no labels and default settings (the display name
    /// aside). Unsaved, held or externally changed keys are never pristine. The first sync of a
    /// new PC replaces such files without keeping a conflict copy.
    pub fn is_pristine(&self, key: &str) -> bool {
        if self.is_held(key) || self.changed_on_disk(key) {
            return false;
        }
        if key == COMMON_KEY {
            let c = &self.common;
            let fresh = CommonBook::new_default();
            let settings = Settings {
                display_name: c.settings.display_name.clone(),
                ..fresh.settings.clone()
            };
            return !self.common_dirty
                && c.projects == fresh.projects
                && c.project_columns == fresh.project_columns
                && c.label_columns == fresh.label_columns
                && c.labels.is_empty()
                && c.settings == settings
                && c.holidays == fresh.holidays
                && c.unparsed_holidays.is_empty()
                && c.extra_settings.is_empty()
                && c.project_extra.is_empty()
                && c.label_extra.is_empty();
        }
        if key != INBOX || self.dirty.contains(key) {
            return false;
        }
        matches!(
            self.books.get(key),
            Some(LoadedProject::Ok(b)) if b.tasks.is_empty()
                && (b.assignees.is_empty()
                    || b.assignees == [self.common.settings.display_name.clone()])
                && b.unknown_columns.is_empty()
                && b.sections.is_empty()
                && b.invalid_rows.is_empty()
                && b.invalid_cells.is_empty()
        )
    }

    /// The project's workbook failed to load (the store keeps it as `LoadedProject::Failed`).
    pub fn load_failed(&self, name: &str) -> bool {
        matches!(self.books.get(name), Some(LoadedProject::Failed(_)))
    }

    /// Copies `<data>/<name>` to `archive/<stem> (同期前 yyyy-mm-dd hhmm).xlsx` (`-2`, … when
    /// taken) and returns the copy's path. Used before a one-shot mirror overwrites a local file
    /// whose content differs. A copy (not a move) leaves the file in place if writing the new
    /// content fails afterwards.
    pub fn keep_copy_before_sync(&self, name: &str, now: NaiveDateTime) -> AppResult<PathBuf> {
        let (_, path) = self.sync_file(name)?;
        let stem = name.strip_suffix(".xlsx").unwrap_or(name);
        let dir = self.paths.archive_dir();
        std::fs::create_dir_all(&dir)?;
        let tag = format!("同期前 {}", now.format("%Y-%m-%d %H%M"));
        let dest = free_archive_path(&dir, stem, &tag);
        std::fs::copy(&path, &dest)?;
        Ok(dest)
    }

    /// The sync follows a deletion on the other side: `<data>/<name>` goes to `archive/` like
    /// `delete_project` (a listed project is removed through it). A file the store does not
    /// list is just moved. The inbox and the common workbook are refused.
    pub fn archive_synced(&mut self, name: &str) -> AppResult<()> {
        let (key, path) = self.sync_file(name)?;
        if key == COMMON_KEY || key == INBOX {
            return Err(invalid(format!("「{name}」は archive に移せません")));
        }
        if self.common.projects.iter().any(|p| p.name == key) {
            return self.delete_project(&key);
        }
        if path.exists() {
            self.move_to_archive(&path, &key)?;
        }
        comments_follow(comments::archive(&self.paths, &key, None, self.now()));
        docs_follow(crate::store::docs::archive(&self.paths, &key, None, self.now()));
        Ok(())
    }

    // ---- sections ----

    pub fn add_section(&mut self, project: &str, name: &str) -> AppResult<ProjectView> {
        let name = non_empty(name).ok_or_else(|| invalid("セクション名が空です"))?;
        self.mutate(project, |book, _| {
            if book.sections.contains(&name) {
                return Err(invalid(format!("セクション「{name}」は既にあります")));
            }
            book.sections.push(name);
            Ok(())
        })?;
        self.view(project)
    }

    pub fn rename_section(
        &mut self,
        project: &str,
        name: &str,
        new_name: &str,
    ) -> AppResult<ProjectView> {
        let new_name = non_empty(new_name).ok_or_else(|| invalid("セクション名が空です"))?;
        self.mutate(project, |book, _| {
            let idx = book
                .sections
                .iter()
                .position(|s| s == name)
                .ok_or_else(|| not_found(format!("セクション「{name}」がありません")))?;
            if new_name != name && book.sections.contains(&new_name) {
                return Err(invalid(format!("セクション「{new_name}」は既にあります")));
            }
            book.sections[idx] = new_name.clone();
            for t in &mut book.tasks {
                if t.category.as_deref() == Some(name) {
                    t.category = Some(new_name.clone());
                }
            }
            Ok(())
        })?;
        let now = chrono::Local::now().fixed_offset();
        docs_follow(crate::store::docs::rename_section(&self.paths, project, name, &new_name, now));
        self.view(project)
    }

    /// `names` lists existing sections in the new order; sections not listed keep their
    /// relative order after the listed ones. Unknown names are an error.
    pub fn reorder_sections(&mut self, project: &str, names: &[String]) -> AppResult<ProjectView> {
        self.mutate(project, |book, _| {
            let mut ordered: Vec<String> = Vec::new();
            for n in names {
                check_section(book, n)?;
                if !ordered.contains(n) {
                    ordered.push(n.clone());
                }
            }
            let rest: Vec<String> = book
                .sections
                .iter()
                .filter(|s| !ordered.contains(s))
                .cloned()
                .collect();
            ordered.extend(rest);
            book.sections = ordered;
            Ok(())
        })?;
        self.view(project)
    }

    // ---- tasks ----

    /// Runs `f` on a loaded project, then marks it dirty. `f` must validate before it
    /// mutates: an `Err` leaves the project clean.
    fn mutate<R>(
        &mut self,
        name: &str,
        f: impl FnOnce(&mut ProjectBook, &Ctx) -> AppResult<R>,
    ) -> AppResult<R> {
        let (r, changes) = self.mutate_tracked(name, f)?;
        self.record_activity(name, changes, None, None);
        Ok(r)
    }

    /// [`Self::mutate`] without writing the activity log: it returns what the edit completed and
    /// reopened, for a caller that adds to it (a recurring completion).
    fn mutate_tracked<R>(
        &mut self,
        name: &str,
        f: impl FnOnce(&mut ProjectBook, &Ctx) -> AppResult<R>,
    ) -> AppResult<(R, Changes)> {
        let ctx = Ctx {
            now: self.now(),
            display_name: self.common.settings.display_name.clone(),
            settings: self.common.settings.clone(),
            high_water: self.high_water.get(name).copied().unwrap_or(0),
        };
        let book = match self.books.get_mut(name) {
            Some(LoadedProject::Ok(b)) => b,
            Some(LoadedProject::Failed(m)) => return Err(load_failed(name, m)),
            None => return Err(not_found(format!("プロジェクト「{name}」がありません"))),
        };
        let before: BTreeMap<u32, bool> = book
            .tasks
            .iter()
            .map(|t| (t.no, t.progress == 100))
            .collect();
        let r = f(book, &ctx)?;
        let mut completed = Vec::new();
        let mut reopened = Vec::new();
        for t in &book.tasks {
            match (before.get(&t.no), t.progress == 100) {
                (Some(false), true) => completed.push(t.clone()),
                (Some(true), false) => reopened.push(t.no),
                _ => {}
            }
        }
        self.touch(name);
        Ok((
            r,
            Changes {
                now: ctx.now,
                completed,
                reopened,
            },
        ))
    }

    /// Writes the log lines of one finished edit. A failure is logged and never fails the edit.
    fn record_activity(
        &mut self,
        project: &str,
        changes: Changes,
        recurring: Option<Task>,
        recurring_undo: Option<u32>,
    ) {
        let Changes {
            now,
            completed,
            reopened,
        } = changes;
        let Some(device) = self.activity_device.clone() else {
            return;
        };
        let now_ms = now.and_utc().timestamp_millis().max(0) as u64;
        let mut lines = Vec::new();
        for t in &completed {
            let e = activity::done_entry(comments::new_id(now_ms), now, &device, project, t, false);
            self.last_done
                .insert((project.to_string(), t.no), e.clone());
            lines.push(e);
        }
        if let Some(t) = &recurring {
            let e = activity::done_entry(comments::new_id(now_ms), now, &device, project, t, true);
            self.last_done
                .insert((project.to_string(), t.no), e.clone());
            lines.push(e);
        }
        // A recurring parent's reset subtasks go back to open, but they were done: no undo.
        let undone: Vec<u32> = if recurring.is_some() {
            Vec::new()
        } else {
            reopened.into_iter().chain(recurring_undo).collect()
        };
        for no in undone {
            let key = (project.to_string(), no);
            let of = self
                .last_done
                .remove(&key)
                .or_else(|| self.latest_open_done(project, no));
            if let Some(of) = of {
                let id = comments::new_id(now_ms);
                lines.push(activity::Entry::undo(id, now, &device, &of));
            }
        }
        if let Err(e) = activity::append(&self.paths, &device, &lines) {
            eprintln!("activity log not written: {e}");
        }
    }

    /// The latest `done` line of the task that no `undo` cancels, read from the log.
    fn latest_open_done(&self, project: &str, no: u32) -> Option<activity::Entry> {
        let all = activity::read_all(&self.paths).ok()?;
        let cancelled: BTreeSet<&str> = all
            .iter()
            .filter(|e| e.op == activity::Op::Undo)
            .filter_map(|e| e.of.as_deref())
            .collect();
        let minute = |e: &activity::Entry| e.at.format("%Y-%m-%dT%H:%M").to_string();
        let is_done = |e: &&activity::Entry| {
            e.op == activity::Op::Done
                && e.project.as_deref() == Some(project)
                && e.no == Some(no)
        };
        // An import line with a normal twin (same minute) is never the one to cancel.
        let normal_minutes: BTreeSet<String> = all
            .iter()
            .filter(is_done)
            .filter(|e| !e.id.starts_with("import-"))
            .map(minute)
            .collect();
        all.iter()
            .rev()
            .find(|e| {
                is_done(e)
                    && !cancelled.contains(e.id.as_str())
                    && !(e.id.starts_with("import-") && normal_minutes.contains(&minute(e)))
            })
            .cloned()
    }

    /// `None` records nothing (the default).
    pub fn set_activity_device(&mut self, device: Option<String>) {
        self.activity_device = device;
    }

    /// The one-time import of the completions the workbooks already hold. `false` when the log
    /// exists already or there is no device.
    pub fn import_activity_once(&self) -> AppResult<bool> {
        let Some(device) = &self.activity_device else {
            return Ok(false);
        };
        let books: Vec<(String, &ProjectBook)> = self
            .books
            .iter()
            .filter_map(|(n, p)| match p {
                LoadedProject::Ok(b) => Some((n.clone(), b)),
                LoadedProject::Failed(_) => None,
            })
            .collect();
        activity::import_once(&self.paths, device, &books)
    }

    /// Bookkeeping after a change: derived 日数, number high-water mark, dirty flag.
    fn touch(&mut self, name: &str) {
        if let Some(LoadedProject::Ok(book)) = self.books.get_mut(name) {
            recompute_days(book, &self.common.holidays);
            if let Some(max) = all_nos(book).max() {
                let h = self.high_water.entry(name.to_string()).or_insert(0);
                *h = (*h).max(max);
            }
        }
        self.dirty.insert(name.to_string());
    }

    pub fn add_task(&mut self, project: &str, input: TaskInput) -> AppResult<ProjectView> {
        self.add_task_at(project, input, None)
    }

    /// `position`: right before / after that task, which must be a sibling (same section and
    /// parent); the later siblings move down one. `None` appends to the section.
    pub fn add_task_at(
        &mut self,
        project: &str,
        input: TaskInput,
        position: Option<Position>,
    ) -> AppResult<ProjectView> {
        let name = project.to_string();
        self.mutate(project, move |book, ctx| {
            let title = non_empty(&input.title).ok_or_else(|| invalid("タスク名が空です"))?;
            let parent_category = match input.parent_no {
                Some(p) => book.tasks[find_task(book, p)?].category.clone(),
                None => None,
            };
            let category = match input.section.as_deref().and_then(non_empty) {
                Some(s) => {
                    check_section(book, &s)?;
                    Some(s)
                }
                None => parent_category,
            };
            let no = next_no_for(book, ctx.high_water);
            let order = match position {
                None => book
                    .tasks
                    .iter()
                    .filter(|t| t.category == category)
                    .map(|t| t.order)
                    .max()
                    .map_or(1, |m| m.saturating_add(1)),
                Some(pos) => {
                    let (anchor_no, after) = match pos {
                        Position::Before(n) => (n, false),
                        Position::After(n) => (n, true),
                    };
                    let anchor = &book.tasks[find_task(book, anchor_no)?];
                    if anchor.category != category || anchor.parent_no != input.parent_no {
                        return Err(invalid(
                            "位置のタスクと同じセクション・親にしか追加できません",
                        ));
                    }
                    make_room(book, &category, input.parent_no, anchor_no, after)
                }
            };
            if !ctx.display_name.is_empty() && !book.assignees.contains(&ctx.display_name) {
                book.assignees.push(ctx.display_name.clone());
            }
            let mut task = Task {
                no,
                project: name,
                category,
                title,
                assignee: ctx.display_name.clone(),
                priority: input.priority.unwrap_or_default(),
                progress: 0,
                start: None,
                due: input.due,
                due_time: input.due_time,
                days: None,
                note: input.note.as_deref().and_then(non_empty),
                parent_no: input.parent_no,
                labels: input.labels.iter().filter_map(|l| non_empty(l)).collect(),
                rrule: input.rrule.as_deref().and_then(non_empty),
                rrule_label: None,
                reminders: input
                    .reminders
                    .iter()
                    .filter_map(|c| non_empty(c))
                    .collect(),
                order,
                created_at: ctx.now,
                completed_at: None,
                extra: BTreeMap::new(),
                weight: input.weight.filter(|w| (1..=5).contains(w)),
                estimate_minutes: input.estimate_minutes.filter(|m| (1..=1440).contains(m)),
                kept_cells: BTreeMap::new(),
            };
            normalize_due(&mut task);
            apply_default_reminder(&mut task, &ctx.settings);
            book.tasks.push(task);
            Ok(())
        })?;
        self.view(project)
    }

    pub fn update_task(
        &mut self,
        project: &str,
        no: u32,
        patch: TaskPatch,
    ) -> AppResult<ProjectView> {
        self.mutate(project, move |book, ctx| {
            let idx = find_task(book, no)?;
            let title = match &patch.title {
                Some(t) => Some(non_empty(t).ok_or_else(|| invalid("タスク名が空です"))?),
                None => None,
            };
            if patch.progress.is_some_and(|p| p > 100) {
                return Err(invalid("進捗は 0〜100 です"));
            }
            if let Some(Some(c)) = &patch.category {
                check_section(book, c)?;
            }
            if let Some(Some(p)) = patch.parent_no {
                if p == no {
                    return Err(invalid("自分自身を親にはできません"));
                }
                find_task(book, p)?;
                // Walking up from the new parent must not reach this task.
                let mut cur = Some(p);
                for _ in 0..=book.tasks.len() {
                    let Some(c) = cur else { break };
                    if c == no {
                        return Err(invalid("子孫を親にはできません"));
                    }
                    cur = book
                        .tasks
                        .iter()
                        .find(|t| t.no == c)
                        .and_then(|t| t.parent_no);
                }
            }

            if let Some(a) = &patch.assignee
                && !a.is_empty()
                && !book.assignees.contains(a)
            {
                book.assignees.push(a.clone());
            }
            let t = &mut book.tasks[idx];
            let had_time = t.due_time.is_some();
            let sets_reminders = patch.reminders.is_some();
            if let Some(v) = title {
                t.title = v;
            }
            if let Some(v) = patch.category {
                t.category = v.as_deref().and_then(non_empty);
            }
            if let Some(v) = patch.assignee {
                t.assignee = v;
            }
            if let Some(v) = patch.priority {
                t.priority = v;
            }
            if let Some(v) = patch.progress {
                t.progress = v;
                if v == 100 {
                    t.completed_at.get_or_insert(ctx.now);
                } else {
                    t.completed_at = None;
                }
            }
            if let Some(v) = patch.start {
                t.start = v;
            }
            if let Some(v) = patch.due {
                t.due = v;
            }
            if let Some(v) = patch.due_time {
                t.due_time = v;
            }
            if let Some(v) = patch.note {
                t.note = v.as_deref().and_then(non_empty);
            }
            if let Some(v) = patch.parent_no {
                t.parent_no = v;
            }
            if let Some(v) = patch.labels {
                t.labels = v.iter().filter_map(|l| non_empty(l)).collect();
            }
            if let Some(v) = patch.rrule {
                t.rrule = v.as_deref().and_then(non_empty);
            }
            if let Some(v) = patch.reminders {
                t.reminders = v.iter().filter_map(|l| non_empty(l)).collect();
            }
            if let Some(v) = patch.order {
                t.order = v;
            }
            if let Some(v) = patch.weight {
                t.weight = v.filter(|w| (1..=5).contains(w));
                t.kept_cells.remove("重さ");
            }
            if let Some(v) = patch.estimate_minutes {
                t.estimate_minutes = v.filter(|m| (1..=1440).contains(m));
                t.kept_cells.remove("見積もり(分)");
            }
            normalize_due(t);
            // A time was just added: give the task the default reminder (only when it has none
            // and this patch did not set the reminders itself).
            if !had_time && t.due_time.is_some() && !sets_reminders {
                apply_default_reminder(t, &ctx.settings);
            }
            Ok(())
        })?;
        self.view(project)
    }

    /// Completes (or reopens) a task. A repeating task is not finished: its due date moves to
    /// the next occurrence and it starts over. A recurrence that has run out is dropped and the
    /// task completes normally; one that cannot be read completes normally with a warning.
    /// Finishing a task also finishes its open descendants at the same time. Reopening leaves
    /// the subtasks alone, unless `with_subtasks` (the undo of a completion): then the
    /// descendants completed at the parent's completion time are reopened too. Completing a
    /// repeating parent reopens its done descendants (spec §12); its undo re-completes exactly
    /// those, with their previous completion times.
    pub fn complete_task(&mut self, project: &str, no: u32, done: bool) -> AppResult<ProjectView> {
        self.complete_task_with(project, no, done, false)
    }

    pub fn complete_task_with(
        &mut self,
        project: &str,
        no: u32,
        done: bool,
        with_subtasks: bool,
    ) -> AppResult<ProjectView> {
        let mut warning: Option<String> = None;
        let key = (project.to_string(), no);
        let undo_resets = if !done && with_subtasks {
            self.recurring_resets.remove(&key).unwrap_or_default()
        } else {
            Vec::new()
        };
        let mut new_resets: Option<Vec<(u32, Option<NaiveDateTime>)>> = None;
        let mut recurring_done: Option<Task> = None;
        // Undoing a recurring completion changes no progress, so the diff in `mutate` cannot see
        // it. This run knows it wrote the line when it is a recurring one.
        let recurring_undo = !done
            && with_subtasks
            && self
                .last_done
                .get(&key)
                .is_some_and(|e| e.recurring == Some(true));
        let (_, changes) = self.mutate_tracked(project, |book, ctx| {
            let idx = find_task(book, no)?;
            if !done {
                // The undo of a recurring completion: put back the subtasks it reopened.
                for (n, at) in &undo_resets {
                    if let Some(s) = book.tasks.iter_mut().find(|t| t.no == *n) {
                        if s.progress == 0 && s.completed_at.is_none() {
                            s.progress = 100;
                            s.completed_at = *at;
                        }
                    }
                }
                let stamp = book.tasks[idx].completed_at;
                book.tasks[idx].progress = 0;
                book.tasks[idx].completed_at = None;
                if with_subtasks && stamp.is_some() {
                    for i in subtree(book, no) {
                        let s = &mut book.tasks[i];
                        if s.progress == 100 && s.completed_at == stamp {
                            s.progress = 0;
                            s.completed_at = None;
                        }
                    }
                }
                return Ok(());
            }
            let t = &mut book.tasks[idx];
            if let Some(rrule) = t.rrule.clone() {
                let before_move = t.clone();
                let today = ctx.now.date();
                let base = if recurrence::split(&rrule).from_completed {
                    today
                } else {
                    t.due.unwrap_or(today)
                };
                match recurrence::next_due(&rrule, t.due, t.due_time, base) {
                    Ok(Some(next)) => {
                        t.due = Some(next);
                        t.progress = 0;
                        t.completed_at = None;
                        t.reminders.retain(|c| !reminders::is_absolute(c));
                        // Start the routine fresh: done descendants become open again.
                        let mut reset = Vec::new();
                        for i in subtree(book, no) {
                            let s = &mut book.tasks[i];
                            if s.no != no && s.progress == 100 {
                                reset.push((s.no, s.completed_at));
                                s.progress = 0;
                                s.completed_at = None;
                            }
                        }
                        new_resets = Some(reset);
                        recurring_done = Some(before_move);
                        return Ok(());
                    }
                    Ok(None) => t.rrule = None,
                    Err(e) => warning = Some(e.to_string()),
                }
            }
            if t.progress != 100 {
                t.completed_at = None;
            }
            t.progress = 100;
            let stamp = *t.completed_at.get_or_insert(ctx.now);
            for i in subtree(book, no) {
                let s = &mut book.tasks[i];
                if s.progress < 100 {
                    s.progress = 100;
                    s.completed_at = Some(stamp);
                }
            }
            Ok(())
        })?;
        let mut changes = changes;
        if recurring_done.is_some() {
            // The reset subtasks were done before: reopening them is not an undo.
            changes.reopened.clear();
        }
        if recurring_undo {
            // Re-completing the reset subtasks does not complete them a second time.
            changes.completed.clear();
        }
        self.record_activity(
            project,
            changes,
            recurring_done,
            recurring_undo.then_some(no),
        );
        if done {
            match new_resets.filter(|r| !r.is_empty()) {
                Some(r) => self.recurring_resets.insert(key, r),
                None => self.recurring_resets.remove(&key),
            };
        }
        let mut view = self.view(project)?;
        view.warnings.extend(warning);
        Ok(view)
    }

    /// Deletes the task and all of its descendants.
    pub fn delete_task(&mut self, project: &str, no: u32) -> AppResult<ProjectView> {
        let mut removed = BTreeSet::new();
        self.mutate(project, |book, _| {
            find_task(book, no)?;
            let gone: BTreeSet<u32> = subtree(book, no)
                .into_iter()
                .map(|i| book.tasks[i].no)
                .collect();
            book.tasks.retain(|t| !gone.contains(&t.no));
            removed = gone;
            Ok(())
        })?;
        for n in removed {
            comments_follow(comments::archive(&self.paths, project, Some(n), self.now()));
        }
        self.view(project)
    }

    /// Copies the task and its descendants right below it (spec ② §4.2): new numbers, now as
    /// the creation time, everything else as it is. Comments are not copied. Returns the copy's No.
    pub fn duplicate_task(&mut self, project: &str, no: u32) -> AppResult<(ProjectView, u32)> {
        let mut copy_no = 0;
        self.mutate(project, |book, ctx| {
            find_task(book, no)?;
            let originals: Vec<Task> = subtree(book, no)
                .into_iter()
                .map(|i| book.tasks[i].clone())
                .collect();
            let top = originals
                .iter()
                .find(|t| t.no == no)
                .cloned()
                .expect("the task is in its own subtree");
            let at = make_room(book, &top.category, top.parent_no, top.no, true);
            let mut renumber: BTreeMap<u32, u32> = BTreeMap::new();
            // Parents before children, so each child finds its parent's new No.
            let mut queue = vec![top.no];
            while let Some(old) = queue.pop() {
                let src = originals
                    .iter()
                    .find(|t| t.no == old)
                    .expect("in the subtree");
                let new = next_no_for(book, ctx.high_water);
                renumber.insert(old, new);
                let mut t = src.clone();
                t.no = new;
                t.created_at = ctx.now;
                if old == top.no {
                    t.order = at;
                } else {
                    t.parent_no = t.parent_no.map(|p| renumber[&p]);
                }
                book.tasks.push(t);
                let mut kids: Vec<u32> = originals
                    .iter()
                    .filter(|c| c.parent_no == Some(old))
                    .map(|c| c.no)
                    .collect();
                kids.sort_unstable_by(|a, b| b.cmp(a));
                queue.extend(kids);
            }
            copy_no = renumber[&top.no];
            Ok(())
        })?;
        Ok((self.view(project)?, copy_no))
    }

    /// Moves the task and its descendants. In another project they get new numbers (appended
    /// after the target's highest), the moved task is detached from its old parent, the rest
    /// keep their tree, and their assignees join the target's assignee list. Within the same
    /// project only the section changes. Also returns the moved task's No. in the target.
    pub fn move_task(
        &mut self,
        project: &str,
        no: u32,
        to_project: &str,
        to_section: Option<&str>,
    ) -> AppResult<(ProjectView, ProjectView, u32)> {
        let to_section = to_section.and_then(non_empty);
        let source = self.ok_book(project)?;
        let target = self.ok_book(to_project)?;
        find_task(source, no)?;
        if let Some(s) = &to_section {
            check_section(target, s)?;
        }

        if project == to_project {
            self.mutate(project, |book, _| {
                let mut order = book
                    .tasks
                    .iter()
                    .filter(|t| t.category == to_section)
                    .map(|t| t.order)
                    .max()
                    .unwrap_or(0);
                for i in subtree(book, no) {
                    order = order.saturating_add(1);
                    book.tasks[i].category = to_section.clone();
                    book.tasks[i].order = order;
                }
                Ok(())
            })?;
            let v = self.view(project)?;
            return Ok((v.clone(), v, no));
        }

        let indices = subtree(source, no);
        let base = next_no_for(
            target,
            self.high_water.get(to_project).copied().unwrap_or(0),
        );
        let order_base = target
            .tasks
            .iter()
            .filter(|t| t.category == to_section)
            .map(|t| t.order)
            .max()
            .unwrap_or(0);
        let renumber: BTreeMap<u32, u32> = indices
            .iter()
            .enumerate()
            .map(|(i, &ix)| (source.tasks[ix].no, base + i as u32))
            .collect();
        let moved: Vec<Task> = indices
            .iter()
            .enumerate()
            .map(|(i, &ix)| {
                let mut t = source.tasks[ix].clone();
                let old_no = t.no;
                t.no = renumber[&old_no];
                t.parent_no = if old_no == no {
                    None
                } else {
                    t.parent_no.and_then(|p| renumber.get(&p).copied())
                };
                t.project = to_project.to_string();
                t.category = to_section.clone();
                t.order = order_base.saturating_add(1 + i as u32);
                t
            })
            .collect();
        let gone: BTreeSet<u32> = renumber.keys().copied().collect();

        if let Some(LoadedProject::Ok(b)) = self.books.get_mut(project) {
            b.tasks.retain(|t| !gone.contains(&t.no));
        }
        if let Some(LoadedProject::Ok(b)) = self.books.get_mut(to_project) {
            for t in &moved {
                if !t.assignee.is_empty() && !b.assignees.contains(&t.assignee) {
                    b.assignees.push(t.assignee.clone());
                }
            }
            b.tasks.extend(moved);
        }
        self.touch(project);
        self.touch(to_project);
        for (old, new) in &renumber {
            comments_follow(comments::move_task(
                &self.paths,
                (project, *old),
                (to_project, *new),
            ));
        }
        Ok((self.view(project)?, self.view(to_project)?, renumber[&no]))
    }

    /// Spec ③ §8: moves the task and its subtree to `to` in the same project. The new siblings
    /// are numbered 1, 2, ... in their shown order (only 並び順 changes for them); the subtree
    /// takes the new section. The parent must not be in the subtree, must sit in that section,
    /// and the subtree must stay within three levels.
    pub fn move_within(&mut self, project: &str, no: u32, to: Placement) -> AppResult<ProjectView> {
        let section = to.section.as_deref().and_then(non_empty);
        self.mutate(project, |book, _| {
            if let Some(s) = &section {
                check_section(book, s)?;
            }
            find_task(book, no)?;
            // A カテゴリ typed in Excel that is no section shows among the unsectioned rows:
            // it counts as unsectioned here too (the moved subtree then takes `section`).
            let section_of = |c: &Option<String>| c.clone().filter(|c| book.sections.contains(c));
            let moved: BTreeSet<u32> = subtree(book, no)
                .into_iter()
                .map(|i| book.tasks[i].no)
                .collect();
            let depth_of = |book: &ProjectBook, mut n: u32| {
                let mut d = 0usize;
                while let Some(p) = book
                    .tasks
                    .iter()
                    .find(|t| t.no == n)
                    .and_then(|t| t.parent_no)
                {
                    d += 1;
                    n = p;
                }
                d
            };
            let base = depth_of(book, no);
            let height = moved
                .iter()
                .map(|&n| depth_of(book, n) - base)
                .max()
                .unwrap_or(0);
            if let Some(p) = to.parent {
                if moved.contains(&p) {
                    return Err(invalid("自分のサブタスクの下には動かせません"));
                }
                let parent = &book.tasks[find_task(book, p)?];
                if section_of(&parent.category) != section {
                    return Err(invalid("親と同じセクションにしか動かせません"));
                }
                if depth_of(book, p) + 1 + height > 2 {
                    return Err(invalid("これ以上深くできません (3 段まで)"));
                }
            }
            let i = find_task(book, no)?;
            let mut sibs: Vec<usize> = (0..book.tasks.len())
                .filter(|&k| {
                    k != i
                        && !moved.contains(&book.tasks[k].no)
                        && section_of(&book.tasks[k].category) == section
                        && book.tasks[k].parent_no == to.parent
                })
                .collect();
            sibs.sort_by_key(|&k| (book.tasks[k].order, k));
            let at = match to.before {
                Some(b) => sibs
                    .iter()
                    .position(|&k| book.tasks[k].no == b)
                    .ok_or_else(|| invalid("位置のタスクが同じ並びにありません"))?,
                None => sibs.len(),
            };
            for k in subtree(book, no) {
                book.tasks[k].category = section.clone();
            }
            book.tasks[i].parent_no = to.parent;
            sibs.insert(at, i);
            for (n, &k) in sibs.iter().enumerate() {
                book.tasks[k].order = u32::try_from(n + 1).unwrap_or(u32::MAX);
            }
            Ok(())
        })?;
        self.view(project)
    }

    /// Spec ③ §4.1: the projects in this order after the inbox (which stays first). Projects
    /// not listed keep their relative order after the listed ones.
    pub fn reorder_projects(&mut self, names: &[String]) -> AppResult<Vec<ProjectSummary>> {
        for n in names {
            if !self.common.projects.iter().any(|p| &p.name == n) {
                return Err(not_found(format!("プロジェクト「{n}」が見つかりません")));
            }
        }
        let mut ordered: Vec<String> = Vec::new();
        for n in names {
            if n != INBOX && !ordered.contains(n) {
                ordered.push(n.clone());
            }
        }
        for s in self.summaries() {
            if s.name != INBOX && !ordered.contains(&s.name) {
                ordered.push(s.name);
            }
        }
        for p in &mut self.common.projects {
            p.order = if p.inbox {
                0
            } else {
                ordered
                    .iter()
                    .position(|n| n == &p.name)
                    .map_or(u32::MAX, |i| u32::try_from(i + 1).unwrap_or(u32::MAX))
            };
        }
        self.common_dirty = true;
        Ok(self.summaries())
    }

    /// Spec ③ §6.2: writes `<today>:<n>` into each task's 今日の並び, in this order. Returns the
    /// projects it changed (to save).
    pub fn set_today_order(
        &mut self,
        today: NaiveDate,
        keys: &[(String, u32)],
    ) -> AppResult<Vec<String>> {
        let mut by_project: BTreeMap<String, Vec<(u32, usize)>> = BTreeMap::new();
        for (i, (p, no)) in keys.iter().enumerate() {
            by_project.entry(p.clone()).or_default().push((*no, i + 1));
        }
        // Validate every key in every project before writing any, so a bad key leaves
        // no project half-ordered.
        for (p, list) in &by_project {
            let book = self.ok_book(p)?;
            for (no, _) in list {
                find_task(book, *no)?;
            }
        }
        let stamp = today.format("%Y-%m-%d").to_string();
        for (p, list) in &by_project {
            self.mutate(p, |book, _| {
                for (no, n) in list {
                    let i = find_task(book, *no)?;
                    book.tasks[i]
                        .extra
                        .insert(TODAY_ORDER.to_string(), format!("{stamp}:{n}"));
                }
                Ok(())
            })?;
        }
        Ok(by_project.into_keys().collect())
    }

    /// Sets 並び順 of the tasks in `section` (None = no category): the listed tasks get
    /// 1..=n in the given sequence, unlisted ones follow in their old order.
    pub fn reorder_tasks(
        &mut self,
        project: &str,
        section: Option<&str>,
        order: &[u32],
    ) -> AppResult<ProjectView> {
        let section = section.and_then(non_empty);
        self.mutate(project, |book, _| {
            if let Some(s) = &section {
                check_section(book, s)?;
            }
            let mut seen = BTreeSet::new();
            for &n in order {
                let t = &book.tasks[find_task(book, n)?];
                if t.category != section {
                    return Err(invalid(format!(
                        "タスク No.{n} はこのセクションにありません"
                    )));
                }
                if !seen.insert(n) {
                    return Err(invalid(format!("タスク No.{n} が重複しています")));
                }
            }
            let mut rest: Vec<(u32, u32)> = book
                .tasks
                .iter()
                .filter(|t| t.category == section && !seen.contains(&t.no))
                .map(|t| (t.order, t.no))
                .collect();
            rest.sort();
            let sequence: Vec<u32> = order
                .iter()
                .copied()
                .chain(rest.into_iter().map(|(_, n)| n))
                .collect();
            for (i, n) in sequence.into_iter().enumerate() {
                if let Some(t) = book.tasks.iter_mut().find(|t| t.no == n) {
                    t.order = i as u32 + 1;
                }
            }
            Ok(())
        })?;
        self.view(project)
    }

    // ---- common workbook ----

    pub fn settings(&self) -> Settings {
        self.common.settings.clone()
    }

    pub fn update_settings(&mut self, s: Settings) -> AppResult<Settings> {
        let display_name = non_empty(&s.display_name).ok_or_else(|| invalid("表示名が空です"))?;
        if !matches!(s.week_start.as_str(), "mon" | "sun") {
            return Err(invalid("週の開始は mon か sun です"));
        }
        let timezone = non_empty(&s.timezone).ok_or_else(|| invalid("タイムゾーンが空です"))?;
        let default_reminder = match s.default_reminder.as_deref().map(str::trim) {
            None => None,
            Some(code)
                if reminders::parse_code(code).is_some() && !reminders::is_absolute(code) =>
            {
                Some(code.to_string())
            }
            Some(_) => return Err(invalid("既定リマインダーの指定が正しくありません")),
        };
        self.common.settings = Settings {
            display_name,
            week_start: s.week_start,
            timezone,
            default_reminder,
            notify_time: s.notify_time,
            keep_in_tray: s.keep_in_tray,
            notifications: s.notifications,
        };
        self.common_dirty = true;
        Ok(self.common.settings.clone())
    }

    pub fn productivity_settings(&self) -> ProductivitySettings {
        self.common.productivity.clone()
    }

    /// Stores the shared karma and goal settings. A change of `vacation` also writes a dated
    /// vacation line to the activity log (when a device is set), so past days keep their rules.
    pub fn set_productivity_settings(&mut self, s: ProductivitySettings) -> AppResult<()> {
        let mut s = s;
        s.days_off.retain(|d| (1..=7).contains(d));
        s.days_off.sort_unstable();
        s.days_off.dedup();
        let vacation_changed = s.vacation != self.common.productivity.vacation;
        self.common.productivity = s.clone();
        self.common_dirty = true;
        if vacation_changed && let Some(device) = self.activity_device.clone() {
            let now = self.now();
            let now_ms = now.and_utc().timestamp_millis().max(0) as u64;
            let line =
                activity::Entry::vacation(comments::new_id(now_ms), now, &device, s.vacation);
            if let Err(e) = activity::append(&self.paths, &device, &[line]) {
                eprintln!("activity log not written: {e}");
            }
        }
        Ok(())
    }

    /// The daily late-task penalty: appends `Entry::penalty` when karma is on, today is no day
    /// off, vacation is off, a device is set, an open task is 4 or more days past due and
    /// today's line (`penalty-<date>`) is not in the log yet. `true` when a line was written.
    pub fn record_penalty_if_due(&self) -> AppResult<bool> {
        let s = &self.common.productivity;
        let Some(device) = &self.activity_device else {
            return Ok(false);
        };
        let now = self.now();
        let today = now.date();
        let day = today.weekday().number_from_monday() as u8;
        if !s.karma || s.vacation || s.days_off.contains(&day) {
            return Ok(false);
        }
        let late = self.all_tasks().iter().any(|t| {
            t.progress < 100 && t.due.is_some_and(|d| (today - d).num_days() >= 4)
        });
        if !late {
            return Ok(false);
        }
        let line = activity::Entry::penalty(now, device);
        if activity::read_all(&self.paths)?.iter().any(|e| e.id == line.id) {
            return Ok(false);
        }
        activity::append(&self.paths, device, &[line])?;
        Ok(true)
    }

    pub fn labels(&self) -> Vec<Label> {
        let mut labels = self.common.labels.clone();
        labels.sort_by(|a, b| (a.order, &a.name).cmp(&(b.order, &b.name)));
        labels
    }

    /// Tasks of every project that loaded, in project order (仕様 §2). Failed and archived
    /// projects are left out: this feeds every cross view, search, counts and reminders.
    pub fn all_tasks(&self) -> Vec<Task> {
        self.summaries()
            .iter()
            .filter(|p| !p.archived)
            .filter_map(|p| match self.books.get(&p.name) {
                Some(LoadedProject::Ok(b)) => Some(b.tasks.iter().cloned()),
                _ => None,
            })
            .flatten()
            .map(|mut t| {
                label_recurrence(&mut t);
                t
            })
            .collect()
    }

    /// Names of the projects whose workbook loaded, in project order.
    pub fn loaded_names(&self) -> Vec<String> {
        self.summaries()
            .into_iter()
            .filter(|p| p.load_error.is_none())
            .map(|p| p.name)
            .collect()
    }

    // ---- saving ----

    pub fn dirty_projects(&self) -> Vec<String> {
        self.dirty.iter().cloned().collect()
    }

    pub fn common_dirty(&self) -> bool {
        self.common_dirty
    }

    /// Writes the project's workbook. On success the project is clean and the invalid rows'
    /// Excel row numbers are refreshed from the new file. On failure nothing changes: the
    /// project stays dirty and the in-memory tasks are intact.
    pub fn save(&mut self, name: &str) -> AppResult<()> {
        let path: PathBuf = self.paths.project(name)?;
        let today = self.now().date();
        match self.books.get(name) {
            Some(LoadedProject::Ok(book)) => {
                write_project_book(&path, book, today, &self.common.holidays)?;
            }
            Some(LoadedProject::Failed(m)) => return Err(load_failed(name, m)),
            None => return Err(not_found(format!("プロジェクト「{name}」がありません"))),
        }
        self.record_written(name, &path);
        self.dirty.remove(name);
        // Invalid rows are written after the valid tasks, so their row numbers moved.
        if let Ok(fresh) = read_project_book(&path)
            && let Some(LoadedProject::Ok(book)) = self.books.get_mut(name)
        {
            book.invalid_rows = fresh.invalid_rows;
            book.invalid_cells = fresh.invalid_cells;
            book.unknown_columns = fresh.unknown_columns;
        }
        Ok(())
    }

    pub fn save_common(&mut self) -> AppResult<()> {
        let path = self.paths.common();
        write_common_book(&path, &self.common)?;
        self.record_written(COMMON_KEY, &path);
        self.common_dirty = false;
        Ok(())
    }

    // ---- external changes (仕様 §5) ----

    /// The immediate write of the common workbook after create / rename / delete. While the
    /// common workbook is held (Excel changed it and the user has not chosen) it is not
    /// written: the dirty flag stays and the banner's choice decides. When the file changed on
    /// disk since we last wrote or read it (an external save the watcher has not reported yet),
    /// it is not written either but held, like `TauriSink::save` does; the caller sees the new
    /// hold through `is_held("_common")` and tells the UI.
    fn save_common_unless_held(&mut self) {
        if self.is_held(COMMON_KEY) {
            return;
        }
        if self.changed_on_disk(COMMON_KEY) {
            self.hold(COMMON_KEY);
            return;
        }
        let _ = self.save_common();
    }

    /// Keys (project names and `"_common"`) whose in-memory edits cannot be written to their own
    /// file on quit: held ones, and dirty ones whose file changed on disk since our last write
    /// or read. `write_recovery_copy` keeps them.
    pub fn unsavable_keys(&self) -> Vec<String> {
        let mut keys: BTreeSet<String> = self.held.clone();
        if self.common_dirty && self.changed_on_disk(COMMON_KEY) {
            keys.insert(COMMON_KEY.to_string());
        }
        for name in &self.dirty {
            if self.changed_on_disk(name) {
                keys.insert(name.clone());
            }
        }
        keys.into_iter().collect()
    }

    /// Writes the in-memory workbook of `key` (a project name or `"_common"`) to
    /// `archive/<name> (未保存 YYYYMMDD-HHMM).xlsx` (`archive/_PowerToDo (未保存 …).xlsx` for the
    /// common workbook; `-2`, `-3`, … when the name is taken) and returns its path. Used on quit
    /// for edits that cannot go to their own file without overwriting an external change: the
    /// file is left as it is and the edits are kept next to it. Nothing in the store changes.
    ///
    /// When `archive/` cannot be written (the folder cannot be created, the drive is gone or
    /// read-only), the copy goes to `fallback_dir` under the same file name instead; the
    /// returned path tells which one was used. The error of the `archive/` attempt is returned
    /// only when the fallback fails too.
    pub fn write_recovery_copy(
        &self,
        key: &str,
        now: NaiveDateTime,
        fallback_dir: &Path,
    ) -> AppResult<PathBuf> {
        let stem = if key == COMMON_KEY {
            COMMON_FILE.trim_end_matches(".xlsx").to_string()
        } else {
            validate_project_name(key)?;
            match self.books.get(key) {
                Some(LoadedProject::Ok(_)) => {}
                Some(LoadedProject::Failed(m)) => return Err(load_failed(key, m)),
                None => return Err(not_found(format!("プロジェクト「{key}」がありません"))),
            }
            key.to_string()
        };
        match self.write_recovery_copy_in(key, &stem, now, &self.paths.archive_dir()) {
            Ok(path) => Ok(path),
            Err(first) => self
                .write_recovery_copy_in(key, &stem, now, fallback_dir)
                .map_err(|second| {
                    eprintln!(
                        "recovery copy of {key}: fallback {} failed too: {second}",
                        fallback_dir.display()
                    );
                    first
                }),
        }
    }

    /// One attempt of `write_recovery_copy`: creates `dir` if needed and writes the copy there.
    fn write_recovery_copy_in(
        &self,
        key: &str,
        stem: &str,
        now: NaiveDateTime,
        dir: &Path,
    ) -> AppResult<PathBuf> {
        std::fs::create_dir_all(dir)?;
        let tag = format!("未保存 {}", now.format("%Y%m%d-%H%M"));
        let dest = free_archive_path(dir, stem, &tag);
        // Both writers go through a temp file next to the copy and rename it into place.
        if key == COMMON_KEY {
            write_common_book(&dest, &self.common)?;
        } else if let Some(LoadedProject::Ok(book)) = self.books.get(key) {
            write_project_book(&dest, book, now.date(), &self.common.holidays)?;
        }
        Ok(dest)
    }

    /// The file for `key` (a project name or `"_common"`) differs from what we last wrote or
    /// read. Check this right before writing: the file may have been replaced by an external
    /// save that the watcher has not reported yet, and writing would overwrite it. A missing
    /// file is not a conflict (writing recreates it).
    pub fn changed_on_disk(&self, key: &str) -> bool {
        let path = if key == COMMON_KEY {
            self.paths.common()
        } else {
            match self.paths.project(key) {
                Ok(p) => p,
                Err(_) => return false,
            }
        };
        verdict(self.recorded(key), fingerprint(&path)) == Verdict::Changed
    }

    /// Accepts the file's current state as known without reading it, so the next write goes
    /// through (the user chose to overwrite the external change).
    pub fn accept_disk_state(&mut self, key: &str) {
        let path = if key == COMMON_KEY {
            self.paths.common()
        } else {
            match self.paths.project(key) {
                Ok(p) => p,
                Err(_) => return,
            }
        };
        self.record_written(key, &path);
    }

    /// Re-reads a project after an external change. Unlike `reload_discarding`, a file that
    /// cannot be read (Excel mid-save, a broken file) changes nothing: the old book, its
    /// unsaved-changes flag and its fingerprint stay, and the error is returned. On success
    /// unsaved edits are dropped (the caller decided that).
    pub fn reload_external(&mut self, name: &str) -> AppResult<()> {
        if !self.common.projects.iter().any(|p| p.name == name) {
            return Err(not_found(format!("プロジェクト「{name}」がありません")));
        }
        let (book, changed) = self
            .read_normalized(name)
            .map_err(|message| AppError::Corrupt { message })?;
        self.books.insert(name.to_string(), LoadedProject::Ok(book));
        self.dirty.remove(name);
        if changed {
            self.dirty.insert(name.to_string());
        }
        Ok(())
    }

    /// The data folder itself is gone: every project is missing and nothing can be held.
    pub fn mark_all_missing(&mut self) {
        let names: Vec<String> = self.books.keys().cloned().collect();
        for name in names {
            self.mark_missing(&name);
        }
        self.held.clear();
    }

    /// `path` is the file of a listed project, reached under another spelling (the case of the
    /// name after a case-only rename, a different Unicode normalization). Not a new file.
    pub fn is_listed_project_file(&self, path: &Path) -> bool {
        self.common.projects.iter().any(|p| {
            self.paths
                .project(&p.name)
                .is_ok_and(|listed| same_file(&listed, path))
        })
    }

    /// Remembers the file's current size and modification time as "our" state. Call right after
    /// writing or reading a workbook (`key` is the project name or `"_common"`). A file that
    /// cannot be inspected clears the record.
    pub fn record_written(&mut self, key: &str, path: &Path) {
        match fingerprint(path) {
            Some(f) => {
                self.last_written.insert(key.to_string(), f);
            }
            None => {
                self.last_written.remove(key);
            }
        }
    }

    pub fn recorded(&self, key: &str) -> Option<&Fingerprint> {
        self.last_written.get(key)
    }

    pub fn is_held(&self, name: &str) -> bool {
        self.held.contains(name)
    }

    pub fn hold(&mut self, name: &str) {
        self.held.insert(name.to_string());
    }

    pub fn release(&mut self, name: &str) {
        self.held.remove(name);
    }

    pub fn held_projects(&self) -> Vec<String> {
        self.held.iter().cloned().collect()
    }

    /// The file disappeared under us (deleted, or moved away by hand). Unsaved edits are
    /// dropped with it; the project shows as failed to load until the file comes back.
    pub fn mark_missing(&mut self, name: &str) {
        if self.books.contains_key(name) {
            self.dirty.remove(name);
            self.held.remove(name);
            self.last_written.remove(name);
            self.books.insert(
                name.to_string(),
                LoadedProject::Failed("ファイルが見つかりません".into()),
            );
        }
    }

    /// A new `<name>.xlsx` appeared: list it in the common workbook (which becomes dirty) and
    /// load it.
    pub fn adopt_new_file(&mut self, name: &str) -> AppResult<ProjectSummary> {
        if !self.common.projects.iter().any(|p| p.name == name) {
            let order = self.next_project_order();
            self.common.projects.push(Project {
                name: name.into(),
                color: DEFAULT_COLOR.into(),
                order,
                favorite: false,
                inbox: false,
                archived: false,
            });
            self.common_dirty = true;
        }
        let loaded = self.load_from_disk(name);
        self.books.insert(name.to_string(), loaded);
        let p = self
            .common
            .projects
            .iter()
            .find(|p| p.name == name)
            .cloned()
            .expect("listed above");
        Ok(self.summary(&p))
    }

    /// Re-reads the common workbook (labels, colors, holidays, settings), discarding unsaved
    /// edits to it. Projects loaded here but no longer listed in the file are kept and
    /// re-listed (so the common workbook comes back dirty); `.xlsx` files that are listed or
    /// new but not loaded yet are loaded. The common workbook is clean afterwards unless that
    /// re-listing happened or orphan 表示 project rows were pruned (`prune_view_options`;
    /// label rows are pruned at open only).
    pub fn reload_common(&mut self) -> AppResult<()> {
        let path = self.paths.common();
        let fresh = read_common_book(&path)?;
        let unlisted: Vec<Project> = self
            .common
            .projects
            .iter()
            .filter(|p| !fresh.projects.iter().any(|f| f.name == p.name))
            .cloned()
            .collect();
        self.common = fresh;
        self.common_dirty = false;
        self.record_written(COMMON_KEY, &path);
        if !unlisted.is_empty() {
            self.common.projects.extend(unlisted);
            self.common_dirty = true;
        }
        self.adopt_unlisted();
        let to_load: Vec<String> = self
            .common
            .projects
            .iter()
            .map(|p| p.name.clone())
            .filter(|n| !self.books.contains_key(n))
            .collect();
        for name in to_load {
            let loaded = self.load_from_disk(&name);
            self.books.insert(name, loaded);
        }
        let holidays = self.common.holidays.clone();
        for b in self.books.values_mut() {
            if let LoadedProject::Ok(book) = b {
                recompute_days(book, &holidays);
            }
        }
        // Project rows only: in a sync the project books arrive after this book.
        self.prune_view_options(false);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{INBOX, Priority};
    use crate::error::AppError;
    use crate::store::cells::RawCell;
    use crate::store::project_book::{
        ProjectBook, created_at_sentinel, read_project_book, write_project_book,
    };
    use chrono::NaiveTime;
    use std::path::Path;
    use std::sync::{Arc, Mutex};

    fn dt(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M").unwrap()
    }

    type Clock = Arc<Mutex<NaiveDateTime>>;

    struct Env {
        dir: tempfile::TempDir,
        clock: Clock,
        store: ProjectStore,
    }

    fn open_at(dir: &Path, clock: &Clock) -> ProjectStore {
        let c = Arc::clone(clock);
        ProjectStore::open(Paths::new(dir), move || *c.lock().unwrap(), true).unwrap()
    }

    fn env() -> Env {
        let dir = tempfile::tempdir().unwrap();
        let clock: Clock = Arc::new(Mutex::new(dt("2026-10-14T09:30")));
        let store = open_at(&dir.path().join("data"), &clock);
        Env { dir, clock, store }
    }

    impl Env {
        fn data(&self) -> std::path::PathBuf {
            self.dir.path().join("data")
        }
        fn reopen(&self) -> ProjectStore {
            open_at(&self.data(), &self.clock)
        }
    }

    fn input(title: &str) -> TaskInput {
        TaskInput {
            title: title.into(),
            section: None,
            priority: None,
            due: None,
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

    fn child_of(title: &str, parent: u32) -> TaskInput {
        TaskInput {
            parent_no: Some(parent),
            ..input(title)
        }
    }

    fn nos(v: &ProjectView) -> Vec<u32> {
        v.tasks.iter().map(|t| t.no).collect()
    }

    fn task(v: &ProjectView, no: u32) -> &Task {
        v.tasks.iter().find(|t| t.no == no).unwrap()
    }

    #[test]
    fn open_creates_common_and_inbox() {
        let e = env();
        assert!(e.data().join("_PowerToDo.xlsx").exists());
        assert!(e.data().join("受信トレイ.xlsx").exists());
        let s = e.store.summaries();
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].name, INBOX);
        assert!(s[0].inbox);
        assert_eq!(s[0].task_count, 0);
        assert!(s[0].load_error.is_none());
        assert!(e.store.dirty_projects().is_empty());
        assert!(!e.store.common_dirty());
        // Reopening reads the same files back.
        let again = e.reopen();
        assert_eq!(again.summaries().len(), 1);
    }

    #[test]
    fn add_task_numbers_and_saves() {
        let mut e = env();
        e.store
            .create_project("仕事", "var(--color-priority-2)")
            .unwrap();
        let v = e.store.add_task("仕事", input("資料を作る")).unwrap();
        assert_eq!(nos(&v), vec![1]);
        let v = e.store.add_task("仕事", input("表を作る")).unwrap();
        assert_eq!(nos(&v), vec![1, 2]);
        let t = task(&v, 2);
        assert_eq!(t.project, "仕事");
        assert_eq!(t.assignee, e.store.settings().display_name);
        assert_eq!(t.created_at, dt("2026-10-14T09:30"));
        assert_eq!(t.priority, Priority(4));
        assert_eq!(t.progress, 0);
        assert!(task(&v, 1).order < t.order);
        assert_eq!(e.store.dirty_projects(), vec!["仕事".to_string()]);

        e.store.save("仕事").unwrap();
        assert!(e.store.dirty_projects().is_empty());
        let on_disk = read_project_book(&e.data().join("仕事.xlsx")).unwrap();
        assert_eq!(on_disk.tasks.len(), 2);
        assert_eq!(on_disk.tasks[1].title, "表を作る");
    }

    fn titles_in_order(v: &ProjectView, parent: Option<u32>) -> Vec<String> {
        let mut ts: Vec<&Task> = v
            .tasks
            .iter()
            .filter(|t| t.parent_no == parent && t.category.is_none())
            .collect();
        ts.sort_by_key(|t| (t.order, t.no));
        ts.iter().map(|t| t.title.clone()).collect()
    }

    #[test]
    fn add_task_stores_weight_and_estimate() {
        let mut e = env();
        let v = e
            .store
            .add_task(
                INBOX,
                TaskInput {
                    weight: Some(2),
                    estimate_minutes: Some(15),
                    ..input("あ")
                },
            )
            .unwrap();
        assert_eq!(task(&v, 1).weight, Some(2));
        assert_eq!(task(&v, 1).estimate_minutes, Some(15));
    }

    #[test]
    fn update_task_sets_and_clears_weight_and_estimate() {
        let mut e = env();
        e.store.add_task(INBOX, input("あ")).unwrap();
        let patch = TaskPatch {
            weight: Some(Some(5)),
            estimate_minutes: Some(Some(60)),
            ..Default::default()
        };
        let v = e.store.update_task(INBOX, 1, patch).unwrap();
        assert_eq!(task(&v, 1).weight, Some(5));
        assert_eq!(task(&v, 1).estimate_minutes, Some(60));
        let patch = TaskPatch {
            weight: Some(None),
            estimate_minutes: Some(None),
            ..Default::default()
        };
        let v = e.store.update_task(INBOX, 1, patch).unwrap();
        assert_eq!(task(&v, 1).weight, None);
        assert_eq!(task(&v, 1).estimate_minutes, None);
    }

    #[test]
    fn clearing_weight_drops_the_kept_cell() {
        let mut e = env();
        e.store.add_task(INBOX, input("あ")).unwrap();
        e.store
            .mutate(INBOX, |book, _| {
                book.tasks[0].kept_cells.insert("重さ".into(), "6".into());
                Ok(())
            })
            .unwrap();
        let patch = TaskPatch {
            weight: Some(None),
            ..Default::default()
        };
        let v = e.store.update_task(INBOX, 1, patch).unwrap();
        assert!(task(&v, 1).kept_cells.is_empty());
    }

    #[test]
    fn add_task_after_and_before_a_row() {
        let mut e = env();
        e.store.add_task(INBOX, input("A")).unwrap();
        e.store.add_task(INBOX, input("B")).unwrap();
        e.store.add_task(INBOX, input("C")).unwrap();
        let v = e
            .store
            .add_task_at(INBOX, input("A2"), Some(Position::After(1)))
            .unwrap();
        assert_eq!(titles_in_order(&v, None), ["A", "A2", "B", "C"]);
        let v = e
            .store
            .add_task_at(INBOX, input("B0"), Some(Position::Before(2)))
            .unwrap();
        assert_eq!(titles_in_order(&v, None), ["A", "A2", "B0", "B", "C"]);
    }

    #[test]
    fn add_task_before_the_first_row() {
        let mut e = env();
        e.store.add_task(INBOX, input("A")).unwrap();
        let v = e
            .store
            .add_task_at(INBOX, input("Z"), Some(Position::Before(1)))
            .unwrap();
        assert_eq!(titles_in_order(&v, None), ["Z", "A"]);
        assert!(v.tasks.iter().all(|t| t.order >= 1));
    }

    #[test]
    fn add_task_next_to_a_subtask_stays_under_its_parent() {
        let mut e = env();
        e.store.add_task(INBOX, input("親")).unwrap();
        e.store.add_task(INBOX, child_of("子1", 1)).unwrap();
        e.store.add_task(INBOX, child_of("子2", 1)).unwrap();
        let v = e
            .store
            .add_task_at(INBOX, child_of("子1b", 1), Some(Position::After(2)))
            .unwrap();
        assert_eq!(titles_in_order(&v, Some(1)), ["子1", "子1b", "子2"]);
    }

    #[test]
    fn add_task_at_another_parent_is_refused() {
        let mut e = env();
        e.store.add_task(INBOX, input("親")).unwrap();
        e.store.add_task(INBOX, child_of("子", 1)).unwrap();
        let err = e
            .store
            .add_task_at(INBOX, input("外"), Some(Position::After(2)))
            .unwrap_err();
        assert!(matches!(err, AppError::Invalid { .. }), "{err:?}");
    }

    /// Two siblings with the same 並び順 (two PCs appended offline, or a hand-edited book): the
    /// new task still goes right next to the one it was asked for.
    fn tied_pair(e: &mut Env) {
        e.store.add_task(INBOX, input("A")).unwrap();
        e.store.add_task(INBOX, input("B")).unwrap();
        let order = e.store.view(INBOX).unwrap().tasks[0].order;
        e.store
            .update_task(
                INBOX,
                2,
                TaskPatch {
                    order: Some(order),
                    ..Default::default()
                },
            )
            .unwrap();
    }

    #[test]
    fn add_task_next_to_a_tied_sibling() {
        let mut e = env();
        tied_pair(&mut e);
        let v = e
            .store
            .add_task_at(INBOX, input("A2"), Some(Position::After(1)))
            .unwrap();
        assert_eq!(titles_in_order(&v, None), ["A", "A2", "B"]);
        let v = e
            .store
            .add_task_at(INBOX, input("B0"), Some(Position::Before(2)))
            .unwrap();
        assert_eq!(titles_in_order(&v, None), ["A", "A2", "B0", "B"]);
    }

    #[test]
    fn duplicate_next_to_a_tied_sibling() {
        let mut e = env();
        tied_pair(&mut e);
        let (v, _) = e.store.duplicate_task(INBOX, 1).unwrap();
        assert_eq!(titles_in_order(&v, None), ["A", "A", "B"]);
    }

    #[test]
    fn duplicate_copies_the_subtree_right_below() {
        let mut e = env();
        e.store.add_task(INBOX, input("A")).unwrap();
        e.store.add_task(INBOX, child_of("A-子", 1)).unwrap();
        e.store.add_task(INBOX, input("B")).unwrap();
        let (v, copy) = e.store.duplicate_task(INBOX, 1).unwrap();
        assert_eq!(copy, 4);
        assert_eq!(titles_in_order(&v, None), ["A", "A", "B"]);
        let kids: Vec<&Task> = v
            .tasks
            .iter()
            .filter(|t| t.parent_no == Some(copy))
            .collect();
        assert_eq!(kids.len(), 1);
        assert_eq!(kids[0].title, "A-子");
        assert_eq!(kids[0].no, 5);
    }

    #[test]
    fn duplicate_of_a_subtask_keeps_the_parent() {
        let mut e = env();
        e.store.add_task(INBOX, input("親")).unwrap();
        e.store.add_task(INBOX, child_of("子1", 1)).unwrap();
        e.store.add_task(INBOX, child_of("子2", 1)).unwrap();
        let (v, copy) = e.store.duplicate_task(INBOX, 2).unwrap();
        assert_eq!(task(&v, copy).parent_no, Some(1));
        assert_eq!(titles_in_order(&v, Some(1)), ["子1", "子1", "子2"]);
    }

    #[test]
    fn delete_parent_removes_descendants_and_keeps_numbering() {
        let mut e = env();
        e.store.add_task(INBOX, input("親")).unwrap(); // 1
        e.store.add_task(INBOX, child_of("子", 1)).unwrap(); // 2
        e.store.add_task(INBOX, child_of("孫", 2)).unwrap(); // 3
        e.store.add_task(INBOX, input("他")).unwrap(); // 4
        let v = e.store.delete_task(INBOX, 1).unwrap();
        assert_eq!(nos(&v), vec![4]);
        let v = e.store.add_task(INBOX, input("次")).unwrap();
        assert_eq!(nos(&v), vec![4, 5]);
    }

    #[test]
    fn move_task_renumbers_and_keeps_tree() {
        let mut e = env();
        e.store.create_project("A", "c").unwrap();
        e.store.create_project("B", "c").unwrap();
        e.store.add_section("A", "今週").unwrap();
        e.store.add_section("B", "来週").unwrap();
        e.store.add_task("B", input("b1")).unwrap(); // B1
        e.store.add_task("B", input("b2")).unwrap(); // B2
        e.store.add_task("A", input("a1")).unwrap(); // A1
        e.store.add_task("A", child_of("a2", 1)).unwrap(); // A2 (child of A1, stays behind)
        e.store.add_task("A", child_of("a3", 2)).unwrap(); // A3 (child of A2)
        e.store.add_task("A", child_of("a4", 3)).unwrap(); // A4 (grandchild)
        e.store.save("A").unwrap();
        e.store.save("B").unwrap();

        let (from, to, new_no) = e.store.move_task("A", 2, "B", Some("来週")).unwrap();
        assert_eq!(new_no, 3, "the moved root's No. in B");
        assert_eq!(nos(&from), vec![1]);
        assert_eq!(nos(&to), vec![1, 2, 3, 4, 5]);
        let root = task(&to, 3);
        assert_eq!(root.title, "a2");
        assert_eq!(root.parent_no, None, "detached from its old parent");
        assert_eq!(task(&to, 4).title, "a3");
        assert_eq!(task(&to, 4).parent_no, Some(3));
        assert_eq!(task(&to, 5).title, "a4");
        assert_eq!(task(&to, 5).parent_no, Some(4));
        for n in [3, 4, 5] {
            assert_eq!(task(&to, n).project, "B");
            assert_eq!(task(&to, n).category.as_deref(), Some("来週"));
        }
        let mut dirty = e.store.dirty_projects();
        dirty.sort();
        assert_eq!(dirty, vec!["A".to_string(), "B".to_string()]);

        // Unknown target / section: nothing moves.
        assert!(matches!(
            e.store.move_task("B", 1, "Z", None),
            Err(AppError::NotFound { .. })
        ));
        assert!(e.store.move_task("B", 1, "A", Some("無い")).is_err());
        assert_eq!(nos(&e.store.view("B").unwrap()), vec![1, 2, 3, 4, 5]);
    }

    #[test]
    fn save_failure_keeps_dirty_state() {
        let mut e = env();
        e.store.create_project("仕事", "c").unwrap();
        e.store.add_task("仕事", input("残る")).unwrap();
        // Make the target path a directory so the final rename fails.
        let path = e.data().join("仕事.xlsx");
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();

        let err = e.store.save("仕事").unwrap_err();
        // Unix reports the rename over a directory as a plain I/O error; Windows returns
        // ERROR_ACCESS_DENIED (os error 5), which maps to `Locked`. Either way the save fails.
        assert!(
            matches!(err, AppError::Io { .. } | AppError::Locked { .. }),
            "{err:?}"
        );
        assert_eq!(e.store.dirty_projects(), vec!["仕事".to_string()]);
        assert_eq!(nos(&e.store.view("仕事").unwrap()), vec![1]);

        // Once the obstacle is gone, the next save succeeds and clears the flag.
        std::fs::remove_dir(&path).unwrap();
        e.store.save("仕事").unwrap();
        assert!(e.store.dirty_projects().is_empty());
        assert_eq!(read_project_book(&path).unwrap().tasks.len(), 1);
    }

    #[test]
    fn delete_project_archives_file() {
        let mut e = env();
        e.store.create_project("仕事", "c").unwrap();
        e.store.add_task("仕事", input("x")).unwrap();
        e.store.delete_project("仕事").unwrap();
        assert!(!e.data().join("仕事.xlsx").exists());
        let archived = e.data().join("archive").join("仕事 (20261014-0930).xlsx");
        assert!(archived.exists(), "archived file missing");
        // The unsaved task was written before archiving.
        assert_eq!(read_project_book(&archived).unwrap().tasks.len(), 1);
        assert!(e.store.summaries().iter().all(|s| s.name != "仕事"));
        assert!(e.store.dirty_projects().is_empty());
        assert!(matches!(
            e.store.view("仕事"),
            Err(AppError::NotFound { .. })
        ));
        assert!(!e.reopen().summaries().iter().any(|s| s.name == "仕事"));

        assert!(matches!(
            e.store.delete_project(INBOX),
            Err(AppError::Invalid { .. })
        ));
        assert!(e.data().join("受信トレイ.xlsx").exists());
        assert!(matches!(
            e.store.delete_project("無い"),
            Err(AppError::NotFound { .. })
        ));

        // Same name, same minute: the second archive does not overwrite the first.
        e.store.create_project("仕事", "c").unwrap();
        e.store.delete_project("仕事").unwrap();
        let n = std::fs::read_dir(e.data().join("archive")).unwrap().count();
        assert_eq!(n, 2);
    }

    #[test]
    fn held_edits_are_kept_in_a_recovery_copy() {
        use crate::store::common_book::read_common_book;

        let mut e = env();
        e.store.create_project("仕事", "c").unwrap();
        e.store.save("仕事").unwrap();
        e.store.add_task("仕事", input("未保存の作業")).unwrap();
        e.store.hold("仕事");
        assert_eq!(e.store.unsavable_keys(), vec!["仕事".to_string()]);

        let now = dt("2026-10-14T18:05");
        let fb = e.dir.path().join("app").join("recovery");
        let path = e.store.write_recovery_copy("仕事", now, &fb).unwrap();
        assert_eq!(
            path,
            e.data()
                .join("archive")
                .join("仕事 (未保存 20261014-1805).xlsx")
        );
        let copy = read_project_book(&path).unwrap();
        assert_eq!(copy.tasks.len(), 1);
        assert_eq!(copy.tasks[0].title, "未保存の作業");
        // The project's own file is untouched and the store still holds the edits.
        assert!(
            read_project_book(&e.data().join("仕事.xlsx"))
                .unwrap()
                .tasks
                .is_empty()
        );
        assert!(e.store.is_held("仕事"));
        assert_eq!(e.store.dirty_projects(), vec!["仕事".to_string()]);

        // Same minute again: a second copy, not an overwrite.
        let again = e.store.write_recovery_copy("仕事", now, &fb).unwrap();
        assert_eq!(
            again,
            e.data()
                .join("archive")
                .join("仕事 (未保存 20261014-1805-2).xlsx")
        );

        // The common workbook is copied under the common file's name.
        let mut settings = e.store.settings();
        settings.display_name = "回復".into();
        e.store.update_settings(settings).unwrap();
        let common = e.store.write_recovery_copy("_common", now, &fb).unwrap();
        assert_eq!(
            common,
            e.data()
                .join("archive")
                .join("_PowerToDo (未保存 20261014-1805).xlsx")
        );
        assert_eq!(
            read_common_book(&common).unwrap().settings.display_name,
            "回復"
        );
        assert!(matches!(
            e.store.write_recovery_copy("無い", now, &fb),
            Err(AppError::NotFound { .. })
        ));
    }

    #[test]
    fn complete_sets_progress_and_timestamp() {
        let mut e = env();
        e.store.add_task(INBOX, input("やる")).unwrap();
        let v = e.store.complete_task(INBOX, 1, true).unwrap();
        assert_eq!(task(&v, 1).progress, 100);
        assert_eq!(task(&v, 1).completed_at, Some(dt("2026-10-14T09:30")));

        // Completing again keeps the original timestamp.
        *e.clock.lock().unwrap() = dt("2026-10-15T10:00");
        let v = e.store.complete_task(INBOX, 1, true).unwrap();
        assert_eq!(task(&v, 1).completed_at, Some(dt("2026-10-14T09:30")));

        let v = e.store.complete_task(INBOX, 1, false).unwrap();
        assert_eq!(task(&v, 1).progress, 0);
        assert_eq!(task(&v, 1).completed_at, None);
        assert!(matches!(
            e.store.complete_task(INBOX, 99, true),
            Err(AppError::NotFound { .. })
        ));

        // Setting progress through a patch keeps completed_at consistent.
        let patch = TaskPatch {
            progress: Some(100),
            ..Default::default()
        };
        let v = e.store.update_task(INBOX, 1, patch).unwrap();
        assert_eq!(task(&v, 1).completed_at, Some(dt("2026-10-15T10:00")));
        let patch = TaskPatch {
            progress: Some(40),
            ..Default::default()
        };
        let v = e.store.update_task(INBOX, 1, patch).unwrap();
        assert_eq!(task(&v, 1).completed_at, None);
        assert!(
            e.store
                .update_task(
                    INBOX,
                    1,
                    TaskPatch {
                        progress: Some(101),
                        ..Default::default()
                    }
                )
                .is_err()
        );
    }

    #[test]
    fn failed_load_is_reported_not_fatal() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::write(data.join("壊れ.xlsx"), "ただのテキスト").unwrap();
        let clock: Clock = Arc::new(Mutex::new(dt("2026-10-14T09:30")));
        let mut store = open_at(&data, &clock);

        let s = store.summaries();
        assert_eq!(s.len(), 2);
        let broken = s.iter().find(|s| s.name == "壊れ").unwrap();
        assert!(broken.load_error.is_some());
        assert_eq!(broken.task_count, 0);
        assert!(
            s.iter()
                .find(|s| s.name == INBOX)
                .unwrap()
                .load_error
                .is_none()
        );
        assert!(matches!(store.view("壊れ"), Err(AppError::Corrupt { .. })));
        assert!(store.add_task("壊れ", input("x")).is_err());
        assert!(store.save("壊れ").is_err());
        // The broken file is never overwritten.
        assert_eq!(
            std::fs::read(data.join("壊れ.xlsx")).unwrap(),
            "ただのテキスト".as_bytes()
        );

        // Others keep working, and a reload picks up a repaired file.
        store.add_task(INBOX, input("使える")).unwrap();
        assert!(store.reload("壊れ").is_err());
        write_project_book(
            &data.join("壊れ.xlsx"),
            &ProjectBook {
                project: "壊れ".into(),
                ..Default::default()
            },
            NaiveDate::from_ymd_opt(2026, 10, 14).unwrap(),
            &[],
        )
        .unwrap();
        assert!(store.reload("壊れ").is_ok());
        assert!(store.summaries().iter().all(|s| s.load_error.is_none()));
    }

    #[test]
    fn update_project_renames_and_recolors() {
        let mut e = env();
        e.store.create_project("旧", "red").unwrap();
        let s = e.store.update_project("旧", "新", "blue").unwrap();
        assert_eq!((s.name.as_str(), s.color.as_str()), ("新", "blue"));
        // Same name, blank color: nothing changes.
        let s = e.store.update_project("新", "新", " ").unwrap();
        assert_eq!(s.color, "blue");
        let again = e.reopen();
        let p = again
            .summaries()
            .into_iter()
            .find(|p| p.name == "新")
            .unwrap();
        assert_eq!(p.color, "blue");
        // The inbox can be recolored, not renamed.
        e.store.update_project(INBOX, INBOX, "green").unwrap();
        assert!(e.store.update_project(INBOX, "x", "green").is_err());
    }

    #[test]
    fn favorite_toggle_persists() {
        let mut e = env();
        e.store.create_project("仕事", "c").unwrap();
        assert!(e.store.set_project_favorite("仕事", true).unwrap().favorite);
        let again = e.reopen();
        assert!(
            again
                .summaries()
                .iter()
                .find(|p| p.name == "仕事")
                .unwrap()
                .favorite
        );
        assert!(
            !e.store
                .set_project_favorite("仕事", false)
                .unwrap()
                .favorite
        );
        assert!(matches!(
            e.store.set_project_favorite("無い", true),
            Err(AppError::NotFound { .. })
        ));
    }

    #[test]
    fn archived_projects_leave_every_cross_view() {
        let mut e = env();
        e.store.create_project("古い", "c").unwrap();
        e.store.add_task("古い", input("old task")).unwrap();
        e.store.add_task(INBOX, input("inbox task")).unwrap();
        assert_eq!(e.store.all_tasks().len(), 2);

        assert!(e.store.set_project_archived("古い", true).unwrap().archived);
        let titles: Vec<String> = e.store.all_tasks().into_iter().map(|t| t.title).collect();
        assert_eq!(titles, vec!["inbox task".to_string()]);
        // Still listed (the sidebar shows it in its own group) and still readable.
        assert!(
            e.store
                .summaries()
                .iter()
                .any(|p| p.name == "古い" && p.archived)
        );
        assert_eq!(e.store.view("古い").unwrap().tasks.len(), 1);
        // The mark is in the common workbook; the project file is untouched.
        assert!(e.data().join("古い.xlsx").exists());
        assert!(
            e.reopen()
                .summaries()
                .iter()
                .any(|p| p.name == "古い" && p.archived)
        );

        assert!(matches!(
            e.store.set_project_archived(INBOX, true),
            Err(AppError::Invalid { .. })
        ));
        // Rescheduling overdue tasks leaves an archived project alone.
        let mut overdue = input("late");
        overdue.due = NaiveDate::from_ymd_opt(2026, 10, 1);
        e.store.add_task("古い", overdue).unwrap();
        let today = NaiveDate::from_ymd_opt(2026, 10, 14).unwrap();
        assert!(e.store.reschedule_overdue(today, today).unwrap().is_empty());

        assert!(
            !e.store
                .set_project_archived("古い", false)
                .unwrap()
                .archived
        );
        assert_eq!(e.store.all_tasks().len(), 3);
    }

    #[test]
    fn project_file_is_a_listed_safe_path() {
        let mut e = env();
        e.store.create_project("仕事", "c").unwrap();
        assert_eq!(
            e.store.project_file("仕事").unwrap(),
            e.data().join("仕事.xlsx")
        );
        assert!(matches!(
            e.store.project_file("無い"),
            Err(AppError::NotFound { .. })
        ));
        assert!(e.store.project_file("../x").is_err());
        assert!(
            e.store
                .project_file(COMMON_FILE.trim_end_matches(".xlsx"))
                .is_err()
        );
        std::fs::remove_file(e.data().join("仕事.xlsx")).unwrap();
        assert!(matches!(
            e.store.project_file("仕事"),
            Err(AppError::NotFound { .. })
        ));
    }

    #[test]
    fn rename_project_updates_file_and_tasks() {
        let mut e = env();
        e.store.create_project("旧", "c").unwrap();
        e.store.create_project("既存", "c").unwrap();
        e.store.add_task("旧", input("x")).unwrap();
        e.store.save("旧").unwrap();

        let s = e.store.rename_project("旧", "新").unwrap();
        assert_eq!(s.name, "新");
        assert!(!e.data().join("旧.xlsx").exists());
        assert!(e.data().join("新.xlsx").exists());
        let v = e.store.view("新").unwrap();
        assert_eq!(v.project.name, "新");
        assert_eq!(task(&v, 1).project, "新");
        assert_eq!(e.store.dirty_projects(), vec!["新".to_string()]);
        assert!(matches!(e.store.view("旧"), Err(AppError::NotFound { .. })));
        e.store.save("新").unwrap();

        // Persisted: the common book and the project cell both carry the new name.
        let again = e.reopen();
        assert!(again.summaries().iter().any(|s| s.name == "新"));
        assert!(!again.summaries().iter().any(|s| s.name == "旧"));
        assert_eq!(task(&again.view("新").unwrap(), 1).project, "新");

        assert!(matches!(
            e.store.rename_project("新", "既存"),
            Err(AppError::Invalid { .. })
        ));
        assert!(matches!(
            e.store.rename_project("新", "a/b"),
            Err(AppError::Invalid { .. })
        ));
        assert!(matches!(
            e.store.rename_project(INBOX, "x"),
            Err(AppError::Invalid { .. })
        ));
        assert!(matches!(
            e.store.rename_project("無い", "x"),
            Err(AppError::NotFound { .. })
        ));
        assert!(e.data().join("新.xlsx").exists());
    }

    #[test]
    fn due_time_midnight_is_none() {
        let mut e = env();
        let d = NaiveDate::from_ymd_opt(2026, 10, 20).unwrap();
        let midnight = NaiveTime::MIN;
        let mut i = input("a");
        i.due = Some(d);
        i.due_time = Some(midnight);
        let v = e.store.add_task(INBOX, i).unwrap();
        assert_eq!(task(&v, 1).due, Some(d));
        assert_eq!(task(&v, 1).due_time, None);

        let nine = NaiveTime::from_hms_opt(9, 0, 0).unwrap();
        let patch = TaskPatch {
            due_time: Some(Some(nine)),
            ..Default::default()
        };
        let v = e.store.update_task(INBOX, 1, patch).unwrap();
        assert_eq!(task(&v, 1).due_time, Some(nine));
        let patch = TaskPatch {
            due_time: Some(Some(midnight)),
            ..Default::default()
        };
        let v = e.store.update_task(INBOX, 1, patch).unwrap();
        assert_eq!(task(&v, 1).due_time, None);

        // A time without a date is meaningless and is dropped.
        let mut i = input("b");
        i.due_time = Some(nine);
        let v = e.store.add_task(INBOX, i).unwrap();
        assert_eq!(task(&v, 2).due_time, None);
        let patch = TaskPatch {
            due_time: Some(Some(nine)),
            ..Default::default()
        };
        e.store.update_task(INBOX, 1, patch).unwrap();
        let patch = TaskPatch {
            due: Some(None),
            ..Default::default()
        };
        let v = e.store.update_task(INBOX, 1, patch).unwrap();
        assert_eq!((task(&v, 1).due, task(&v, 1).due_time), (None, None));
    }

    /// A project file with one valid task (No. 1) and one row whose 終了 is text (No. 9).
    fn write_book_with_invalid_row(path: &Path, project: &str) {
        let mut cells = vec![RawCell::Empty; 18];
        cells[0] = RawCell::Number(9.0);
        cells[1] = RawCell::Text(project.into());
        cells[3] = RawCell::Text("謎".into());
        cells[8] = RawCell::Text("来週".into());
        let valid = Task {
            no: 1,
            project: project.into(),
            category: None,
            title: "普通".into(),
            assignee: "x".into(),
            priority: Priority(4),
            progress: 0,
            start: None,
            due: None,
            due_time: None,
            days: None,
            note: None,
            parent_no: None,
            labels: vec![],
            rrule: None,
            rrule_label: None,
            reminders: vec![],
            order: 1,
            created_at: dt("2026-10-01T09:00"),
            completed_at: None,
            extra: BTreeMap::new(),
            weight: None,
            estimate_minutes: None,
            kept_cells: Default::default(),
        };
        let book = ProjectBook {
            project: project.into(),
            tasks: vec![valid],
            invalid_cells: BTreeMap::from([(3, cells)]),
            ..Default::default()
        };
        write_project_book(
            path,
            &book,
            NaiveDate::from_ymd_opt(2026, 10, 14).unwrap(),
            &[],
        )
        .unwrap();
    }

    #[test]
    fn next_no_includes_invalid_rows() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        std::fs::create_dir_all(&data).unwrap();
        write_book_with_invalid_row(&data.join("仕事.xlsx"), "仕事");
        let clock: Clock = Arc::new(Mutex::new(dt("2026-10-14T09:30")));
        let mut store = open_at(&data, &clock);

        let v = store.view("仕事").unwrap();
        assert_eq!(nos(&v), vec![1]);
        assert_eq!(v.invalid_rows.len(), 1);
        assert_eq!(v.invalid_rows[0].no, Some(9));
        assert_eq!(v.invalid_rows[0].row, 3);

        let v = store.add_task("仕事", input("新")).unwrap();
        assert_eq!(nos(&v), vec![1, 10]);

        // Saving moves the invalid row below the tasks; the store refreshes its row numbers.
        store.save("仕事").unwrap();
        let v = store.view("仕事").unwrap();
        assert_eq!(v.invalid_rows.len(), 1);
        assert_eq!(v.invalid_rows[0].row, 4);
        let on_disk = read_project_book(&data.join("仕事.xlsx")).unwrap();
        assert_eq!(on_disk.invalid_rows, v.invalid_rows);
    }

    #[test]
    fn numbers_are_not_reused_after_deleting_the_last_task() {
        let mut e = env();
        e.store.add_task(INBOX, input("1")).unwrap();
        e.store.add_task(INBOX, input("2")).unwrap();
        e.store.delete_task(INBOX, 2).unwrap();
        let v = e.store.add_task(INBOX, input("3")).unwrap();
        assert_eq!(nos(&v), vec![1, 3]);
    }

    #[test]
    fn sections_add_rename_reorder() {
        let mut e = env();
        e.store.create_project("仕事", "c").unwrap();
        e.store.add_section("仕事", "今週").unwrap();
        let v = e.store.add_section("仕事", "来週").unwrap();
        let names: Vec<_> = v
            .sections
            .iter()
            .map(|s| (s.name.as_str(), s.order))
            .collect();
        assert_eq!(names, vec![("今週", 0), ("来週", 1)]);
        assert!(e.store.add_section("仕事", "今週").is_err());
        assert!(e.store.add_section("仕事", "  ").is_err());

        let mut i = input("t");
        i.section = Some("今週".into());
        e.store.add_task("仕事", i).unwrap();
        let mut bad = input("u");
        bad.section = Some("無い".into());
        assert!(e.store.add_task("仕事", bad).is_err());

        let v = e.store.rename_section("仕事", "今週", "今月").unwrap();
        assert_eq!(v.sections[0].name, "今月");
        assert_eq!(task(&v, 1).category.as_deref(), Some("今月"));
        assert!(e.store.rename_section("仕事", "今月", "来週").is_err());
        assert!(matches!(
            e.store.rename_section("仕事", "無い", "x"),
            Err(AppError::NotFound { .. })
        ));

        let v = e
            .store
            .reorder_sections("仕事", &["来週".to_string(), "今月".to_string()])
            .unwrap();
        let names: Vec<_> = v.sections.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, vec!["来週", "今月"]);
        assert!(
            e.store
                .reorder_sections("仕事", &["無い".to_string()])
                .is_err()
        );
    }

    #[test]
    fn update_task_validates_parent() {
        let mut e = env();
        e.store.add_task(INBOX, input("a")).unwrap(); // 1
        e.store.add_task(INBOX, child_of("b", 1)).unwrap(); // 2
        let set_parent = |p: Option<u32>| TaskPatch {
            parent_no: Some(p),
            ..Default::default()
        };
        // Self, descendant (cycle), unknown parent.
        assert!(e.store.update_task(INBOX, 1, set_parent(Some(1))).is_err());
        assert!(e.store.update_task(INBOX, 1, set_parent(Some(2))).is_err());
        assert!(matches!(
            e.store.update_task(INBOX, 1, set_parent(Some(9))),
            Err(AppError::NotFound { .. })
        ));
        let v = e.store.update_task(INBOX, 2, set_parent(None)).unwrap();
        assert_eq!(task(&v, 2).parent_no, None);
        assert!(matches!(
            e.store.add_task(INBOX, child_of("c", 99)),
            Err(AppError::NotFound { .. })
        ));
        // Empty titles are rejected.
        assert!(e.store.add_task(INBOX, input("  ")).is_err());
        let patch = TaskPatch {
            title: Some(" ".into()),
            ..Default::default()
        };
        assert!(e.store.update_task(INBOX, 1, patch).is_err());
    }

    fn titles_under(v: &ProjectView, section: Option<&str>, parent: Option<u32>) -> Vec<String> {
        let mut ts: Vec<&Task> = v
            .tasks
            .iter()
            .filter(|t| t.category.as_deref() == section && t.parent_no == parent)
            .collect();
        ts.sort_by_key(|t| (t.order, t.no));
        ts.iter().map(|t| t.title.clone()).collect()
    }

    fn place(section: Option<&str>, parent: Option<u32>, before: Option<u32>) -> Placement {
        Placement {
            section: section.map(str::to_string),
            parent,
            before,
        }
    }

    #[test]
    fn move_within_reorders_and_crosses_sections() {
        let mut e = env();
        e.store
            .create_project("仕事", "var(--color-priority-2)")
            .unwrap();
        e.store.add_section("仕事", "会議").unwrap();
        for t in ["A", "B", "C"] {
            e.store.add_task("仕事", input(t)).unwrap();
        }
        let v = e
            .store
            .move_within("仕事", 3, place(None, None, Some(1)))
            .unwrap();
        assert_eq!(titles_under(&v, None, None), ["C", "A", "B"]);
        let v = e
            .store
            .move_within("仕事", 1, place(Some("会議"), None, None))
            .unwrap();
        assert_eq!(titles_under(&v, None, None), ["C", "B"]);
        assert_eq!(titles_under(&v, Some("会議"), None), ["A"]);
    }

    #[test]
    fn move_within_makes_and_unmakes_a_subtask_with_its_subtree() {
        let mut e = env();
        e.store.add_task(INBOX, input("親")).unwrap();
        e.store.add_task(INBOX, input("子")).unwrap();
        e.store.add_task(INBOX, child_of("孫", 2)).unwrap();
        let v = e
            .store
            .move_within(INBOX, 2, place(None, Some(1), None))
            .unwrap();
        assert_eq!(titles_under(&v, None, Some(1)), ["子"]);
        assert_eq!(titles_under(&v, None, Some(2)), ["孫"]);
        let v = e
            .store
            .move_within(INBOX, 2, place(None, None, None))
            .unwrap();
        assert_eq!(titles_under(&v, None, None), ["親", "子"]);
    }

    #[test]
    fn move_within_into_own_subtree_is_refused() {
        let mut e = env();
        e.store.add_task(INBOX, input("親")).unwrap();
        e.store.add_task(INBOX, child_of("子", 1)).unwrap();
        let err = e
            .store
            .move_within(INBOX, 1, place(None, Some(2), None))
            .unwrap_err();
        assert!(matches!(err, AppError::Invalid { .. }), "{err:?}");
    }

    #[test]
    fn move_within_beyond_depth_is_refused() {
        let mut e = env();
        e.store.add_task(INBOX, input("1")).unwrap();
        e.store.add_task(INBOX, child_of("2", 1)).unwrap();
        e.store.add_task(INBOX, child_of("3", 2)).unwrap();
        e.store.add_task(INBOX, input("X")).unwrap();
        e.store.add_task(INBOX, child_of("Xの子", 4)).unwrap();
        // X (with a child) under 3 would need levels 3 and 4.
        let err = e
            .store
            .move_within(INBOX, 4, place(None, Some(3), None))
            .unwrap_err();
        assert!(matches!(err, AppError::Invalid { .. }), "{err:?}");
    }

    #[test]
    fn move_within_a_section_moves_the_subtasks_too() {
        let mut e = env();
        e.store.add_section(INBOX, "後で").unwrap();
        e.store.add_task(INBOX, input("親")).unwrap();
        e.store.add_task(INBOX, child_of("子", 1)).unwrap();
        let v = e
            .store
            .move_within(INBOX, 1, place(Some("後で"), None, None))
            .unwrap();
        assert_eq!(task(&v, 2).category.as_deref(), Some("後で"));
    }

    /// A, B, C unsectioned; B's カテゴリ is a name typed in Excel that is no section.
    fn env_with_stray_category() -> Env {
        let mut e = env();
        e.store.add_section(INBOX, "後で").unwrap();
        for t in ["A", "B", "C"] {
            e.store.add_task(INBOX, input(t)).unwrap();
        }
        e.store
            .mutate(INBOX, |book, _| {
                let i = find_task(book, 2)?;
                book.tasks[i].category = Some("迷子".into());
                Ok(())
            })
            .unwrap();
        e
    }

    /// Unsectioned, in screen order: the stray B counts as unsectioned (it is shown there).
    fn unsectioned_titles(v: &ProjectView) -> Vec<String> {
        let mut ts: Vec<&Task> = v
            .tasks
            .iter()
            .filter(|t| {
                t.parent_no.is_none()
                    && t.category
                        .as_deref()
                        .is_none_or(|c| !v.sections.iter().any(|s| s.name == c))
            })
            .collect();
        ts.sort_by_key(|t| (t.order, t.no));
        ts.iter().map(|t| t.title.clone()).collect()
    }

    #[test]
    fn move_within_treats_an_unknown_category_as_unsectioned() {
        // Right before the stray task.
        let mut e = env_with_stray_category();
        let v = e
            .store
            .move_within(INBOX, 3, place(None, None, Some(2)))
            .unwrap();
        assert_eq!(unsectioned_titles(&v), ["A", "C", "B"]);
        // Right after it (at the end, the stray task among the siblings).
        let mut e = env_with_stray_category();
        let v = e
            .store
            .move_within(INBOX, 1, place(None, None, None))
            .unwrap();
        assert_eq!(unsectioned_titles(&v), ["B", "C", "A"]);
        // Onto it: a subtask of the stray task.
        let mut e = env_with_stray_category();
        let v = e
            .store
            .move_within(INBOX, 3, place(None, Some(2), None))
            .unwrap();
        assert_eq!(task(&v, 3).parent_no, Some(2));
        assert_eq!(task(&v, 3).category, None);
        // The stray task itself among the unsectioned: it takes the placement's section.
        let mut e = env_with_stray_category();
        let v = e
            .store
            .move_within(INBOX, 2, place(None, None, Some(1)))
            .unwrap();
        assert_eq!(unsectioned_titles(&v), ["B", "A", "C"]);
        assert_eq!(task(&v, 2).category, None);
    }

    #[test]
    fn reorder_projects_keeps_the_inbox_first() {
        let mut e = env();
        for p in ["仕事", "買い物", "読書"] {
            e.store
                .create_project(p, "var(--color-priority-2)")
                .unwrap();
        }
        let s = e
            .store
            .reorder_projects(&["読書".into(), "仕事".into(), "買い物".into()])
            .unwrap();
        let names: Vec<&str> = s.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, [INBOX, "読書", "仕事", "買い物"]);
    }

    #[test]
    fn set_today_order_writes_dated_numbers() {
        let mut e = env();
        e.store.add_task(INBOX, input("A")).unwrap();
        e.store.add_task(INBOX, input("B")).unwrap();
        let today = NaiveDate::from_ymd_opt(2026, 10, 25).unwrap();
        let changed = e
            .store
            .set_today_order(today, &[(INBOX.to_string(), 2), (INBOX.to_string(), 1)])
            .unwrap();
        assert_eq!(changed, [INBOX]);
        let v = e.store.view(INBOX).unwrap();
        assert_eq!(task(&v, 2).extra[TODAY_ORDER], "2026-10-25:1");
        assert_eq!(task(&v, 1).extra[TODAY_ORDER], "2026-10-25:2");
    }

    #[test]
    fn set_today_order_missing_key_changes_nothing() {
        let mut e = env();
        e.store.add_task(INBOX, input("A")).unwrap();
        e.store.create_project("仕事", "c").unwrap();
        e.store.save(INBOX).unwrap();
        for p in e.store.dirty_projects() {
            e.store.save(&p).unwrap();
        }
        assert!(e.store.dirty_projects().is_empty());
        let today = NaiveDate::from_ymd_opt(2026, 10, 25).unwrap();
        let cases = [
            vec![(INBOX.to_string(), 1), (INBOX.to_string(), 99)],
            vec![(INBOX.to_string(), 1), ("仕事".to_string(), 99)],
            vec![(INBOX.to_string(), 1), ("無い".to_string(), 1)],
        ];
        for keys in cases {
            assert!(e.store.set_today_order(today, &keys).is_err());
            let v = e.store.view(INBOX).unwrap();
            assert!(!task(&v, 1).extra.contains_key(TODAY_ORDER), "{keys:?}");
            assert!(e.store.dirty_projects().is_empty(), "{keys:?}");
        }
    }

    #[test]
    fn reorder_tasks_sets_order() {
        let mut e = env();
        for t in ["a", "b", "c"] {
            e.store.add_task(INBOX, input(t)).unwrap();
        }
        let v = e.store.reorder_tasks(INBOX, None, &[3, 1, 2]).unwrap();
        let mut by_order: Vec<_> = v.tasks.iter().map(|t| (t.order, t.no)).collect();
        by_order.sort();
        assert_eq!(
            by_order.iter().map(|(_, n)| *n).collect::<Vec<_>>(),
            vec![3, 1, 2]
        );
        assert!(e.store.reorder_tasks(INBOX, None, &[9]).is_err());
        assert!(e.store.reorder_tasks(INBOX, Some("無い"), &[1]).is_err());
    }

    #[test]
    fn create_project_validates() {
        let mut e = env();
        let s = e
            .store
            .create_project("仕事", "var(--color-priority-2)")
            .unwrap();
        assert_eq!(
            (s.name.as_str(), s.inbox, s.favorite),
            ("仕事", false, false)
        );
        assert_eq!(s.order, 1);
        assert!(e.data().join("仕事.xlsx").exists());
        assert!(matches!(
            e.store.create_project("仕事", "c"),
            Err(AppError::Invalid { .. })
        ));
        assert!(matches!(
            e.store.create_project("a/b", "c"),
            Err(AppError::Invalid { .. })
        ));
        assert!(matches!(
            e.store.create_project(INBOX, "c"),
            Err(AppError::Invalid { .. })
        ));
        // A stray file with that name also blocks creation instead of being overwritten.
        std::fs::write(e.data().join("既に.xlsx"), "x").unwrap();
        assert!(e.store.create_project("既に", "c").is_err());
        assert_eq!(std::fs::read(e.data().join("既に.xlsx")).unwrap(), b"x");
    }

    #[test]
    fn unlisted_workbooks_are_adopted_and_legacy_rows_normalized() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        std::fs::create_dir_all(&data).unwrap();
        // A workbook dropped into the folder: tasks lack a created_at and name another project.
        let mut t = Task {
            no: 1,
            project: "別名".into(),
            category: Some("未登録".into()),
            title: "x".into(),
            assignee: "a".into(),
            priority: Priority(4),
            progress: 0,
            start: None,
            due: None,
            due_time: None,
            days: None,
            note: None,
            parent_no: None,
            labels: vec![],
            rrule: None,
            rrule_label: None,
            reminders: vec![],
            order: 1,
            created_at: created_at_sentinel(),
            completed_at: None,
            extra: BTreeMap::new(),
            weight: None,
            estimate_minutes: None,
            kept_cells: Default::default(),
        };
        t.order = 1;
        write_project_book(
            &data.join("外部.xlsx"),
            &ProjectBook {
                project: "外部".into(),
                tasks: vec![t],
                ..Default::default()
            },
            NaiveDate::from_ymd_opt(2026, 10, 14).unwrap(),
            &[],
        )
        .unwrap();
        // Excel lock / temp / hidden files are ignored.
        std::fs::write(data.join("~$外部.xlsx"), "x").unwrap();
        std::fs::write(data.join(".powertodo-abc.xlsx"), "x").unwrap();

        let clock: Clock = Arc::new(Mutex::new(dt("2026-10-14T09:30")));
        let store = open_at(&data, &clock);
        let names: Vec<_> = store.summaries().into_iter().map(|s| s.name).collect();
        assert_eq!(names, vec![INBOX.to_string(), "外部".to_string()]);
        let v = store.view("外部").unwrap();
        assert_eq!(task(&v, 1).project, "外部");
        assert_eq!(task(&v, 1).created_at, dt("2026-10-14T09:30"));
        assert_eq!(
            v.sections
                .iter()
                .map(|s| s.name.as_str())
                .collect::<Vec<_>>(),
            vec!["未登録"]
        );
        assert_eq!(store.dirty_projects(), vec!["外部".to_string()]);
        // The adoption is persisted in the common book.
        drop(store);
        let again = open_at(&data, &clock);
        assert_eq!(again.summaries().len(), 2);
    }

    #[test]
    fn settings_update_validates_and_marks_common_dirty() {
        let mut e = env();
        let mut s = e.store.settings();
        s.display_name = "はなこ".into();
        s.week_start = "sun".into();
        let back = e.store.update_settings(s.clone()).unwrap();
        assert_eq!(back, s);
        assert!(e.store.common_dirty());
        e.store.save_common().unwrap();
        assert!(!e.store.common_dirty());
        assert_eq!(e.reopen().settings(), s);

        let mut bad = s.clone();
        bad.week_start = "fri".into();
        assert!(matches!(
            e.store.update_settings(bad),
            Err(AppError::Invalid { .. })
        ));
        let mut bad = s;
        bad.display_name = " ".into();
        assert!(e.store.update_settings(bad).is_err());

        // New tasks use the display name.
        let v = e.store.add_task(INBOX, input("x")).unwrap();
        assert_eq!(task(&v, 1).assignee, "はなこ");
    }

    #[test]
    fn days_follow_holidays_and_dates() {
        let mut e = env();
        let mut i = input("x");
        i.due = Some(NaiveDate::from_ymd_opt(2026, 10, 16).unwrap());
        e.store.add_task(INBOX, i).unwrap();
        let patch = TaskPatch {
            start: Some(Some(NaiveDate::from_ymd_opt(2026, 10, 14).unwrap())),
            ..Default::default()
        };
        let v = e.store.update_task(INBOX, 1, patch).unwrap();
        assert_eq!(task(&v, 1).days, Some(3)); // Wed, Thu, Fri
    }

    #[test]
    fn reload_keeps_high_water_mark() {
        let mut e = env();
        for i in 1..=5 {
            e.store.add_task(INBOX, input(&i.to_string())).unwrap();
        }
        e.store.delete_task(INBOX, 5).unwrap();
        e.store.save(INBOX).unwrap();
        e.store.reload(INBOX).unwrap();
        let v = e.store.add_task(INBOX, input("next")).unwrap();
        assert_eq!(nos(&v), vec![1, 2, 3, 4, 6]);
    }

    #[test]
    fn reload_refuses_unsaved_changes_unless_discarding() {
        let mut e = env();
        e.store.add_task(INBOX, input("保存済み")).unwrap();
        e.store.save(INBOX).unwrap();
        e.store.add_task(INBOX, input("未保存")).unwrap();
        assert_eq!(e.store.dirty_projects(), vec![INBOX.to_string()]);

        let err = e.store.reload(INBOX).unwrap_err();
        assert!(matches!(err, AppError::Unsaved { .. }), "{err:?}");
        // Nothing was dropped.
        assert_eq!(e.store.view(INBOX).unwrap().tasks.len(), 2);
        assert_eq!(e.store.dirty_projects(), vec![INBOX.to_string()]);

        let v = e.store.reload_discarding(INBOX).unwrap();
        assert_eq!(nos(&v), vec![1]);
        assert!(e.store.dirty_projects().is_empty());
        // Clean again, so a plain reload works.
        assert!(e.store.reload(INBOX).is_ok());
    }

    #[test]
    fn delete_project_keeps_project_when_save_fails() {
        let mut e = env();
        e.store.create_project("仕事", "c").unwrap();
        e.store.add_task("仕事", input("未保存")).unwrap();
        // The pre-archive save fails: the target path is a directory.
        let path = e.data().join("仕事.xlsx");
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        // The directory is what we "know" now: this is a failed write, not an external change.
        e.store.accept_disk_state("仕事");

        let err = e.store.delete_project("仕事").unwrap_err();
        // Unix reports the rename over a directory as a plain I/O error; Windows returns
        // ERROR_ACCESS_DENIED (os error 5), which maps to `Locked`. Either way the save fails.
        assert!(
            matches!(err, AppError::Io { .. } | AppError::Locked { .. }),
            "{err:?}"
        );
        assert!(e.store.summaries().iter().any(|s| s.name == "仕事"));
        assert_eq!(e.store.dirty_projects(), vec!["仕事".to_string()]);
        assert_eq!(nos(&e.store.view("仕事").unwrap()), vec![1]);
        assert!(path.is_dir(), "nothing was moved");
        assert!(!e.data().join("archive").exists());
    }

    #[test]
    fn delete_project_refuses_a_held_or_externally_changed_project() {
        let mut e = env();
        e.store.create_project("仕事", "c").unwrap();
        e.store.save("仕事").unwrap();
        e.store.add_task("仕事", input("未保存")).unwrap();
        e.store.hold("仕事");
        let message = |err: AppError| match err {
            AppError::Unsaved { message } => message,
            other => panic!("expected Unsaved, got {other:?}"),
        };
        let held = message(e.store.delete_project("仕事").unwrap_err());
        assert_eq!(
            held,
            "「仕事」は Excel で変更されています。帯の操作で解決してから削除してください"
        );
        // Nothing was written or moved: the file is as it was, the edit is still ours.
        assert!(
            read_project_book(&e.data().join("仕事.xlsx"))
                .unwrap()
                .tasks
                .is_empty()
        );
        assert!(!e.data().join("archive").exists());
        assert_eq!(e.store.dirty_projects(), vec!["仕事".to_string()]);
        assert!(e.store.summaries().iter().any(|s| s.name == "仕事"));

        // Not held yet, but Excel saved the file and the watcher has not reported it.
        e.store.release("仕事");
        let mut other = e.reopen();
        other.add_task("仕事", input("Excel の作業")).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        other.save("仕事").unwrap();
        assert!(e.store.changed_on_disk("仕事"));
        let changed = message(e.store.delete_project("仕事").unwrap_err());
        assert_eq!(changed, held);
        assert_eq!(
            read_project_book(&e.data().join("仕事.xlsx"))
                .unwrap()
                .tasks[0]
                .title,
            "Excel の作業"
        );
        assert!(!e.data().join("archive").exists());
        assert!(e.store.summaries().iter().any(|s| s.name == "仕事"));
    }

    #[test]
    fn delete_project_archives_a_file_that_failed_to_load() {
        let mut e = env();
        e.store.create_project("壊れた", "c").unwrap();
        e.store.save("壊れた").unwrap();
        let path = e.data().join("壊れた.xlsx");
        std::fs::write(&path, b"not a workbook").unwrap();
        assert!(e.store.reload_discarding("壊れた").is_err());
        assert!(e.store.dirty_projects().is_empty());

        e.store.delete_project("壊れた").unwrap();
        assert!(!path.exists());
        let n = std::fs::read_dir(e.data().join("archive")).unwrap().count();
        assert_eq!(n, 1, "the broken file was moved to archive/");
        assert!(e.store.summaries().iter().all(|s| s.name != "壊れた"));
    }

    #[test]
    fn recovery_copy_falls_back_when_archive_cannot_be_written() {
        let mut e = env();
        e.store.create_project("仕事", "c").unwrap();
        e.store.save("仕事").unwrap();
        e.store.add_task("仕事", input("未保存の作業")).unwrap();
        // A file named `archive` keeps the folder from being created.
        std::fs::write(e.data().join("archive"), b"not a folder").unwrap();
        let fallback = e.dir.path().join("app").join("recovery");

        let now = dt("2026-10-14T18:05");
        let path = e.store.write_recovery_copy("仕事", now, &fallback).unwrap();
        assert_eq!(path, fallback.join("仕事 (未保存 20261014-1805).xlsx"));
        assert_eq!(
            read_project_book(&path).unwrap().tasks[0].title,
            "未保存の作業"
        );
        // A second copy in the same minute does not overwrite the first.
        let again = e.store.write_recovery_copy("仕事", now, &fallback).unwrap();
        assert_eq!(again, fallback.join("仕事 (未保存 20261014-1805-2).xlsx"));

        // When the fallback cannot be written either, the archive error is returned.
        std::fs::write(e.dir.path().join("blocked"), b"x").unwrap();
        let err = e
            .store
            .write_recovery_copy("仕事", now, &e.dir.path().join("blocked").join("recovery"))
            .unwrap_err();
        assert!(matches!(err, AppError::Io { .. }), "{err:?}");

        // A writable archive/ is preferred and the fallback stays unused.
        std::fs::remove_file(e.data().join("archive")).unwrap();
        let other_fallback = e.dir.path().join("unused");
        let normal = e
            .store
            .write_recovery_copy("仕事", now, &other_fallback)
            .unwrap();
        assert!(normal.starts_with(e.data().join("archive")));
        assert!(!other_fallback.exists());
    }

    #[test]
    fn open_without_create_requires_existing_folder() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("missing");
        let clock: Clock = Arc::new(Mutex::new(dt("2026-10-14T09:30")));
        let c = Arc::clone(&clock);
        let r = ProjectStore::open(Paths::new(&data), move || *c.lock().unwrap(), false);
        assert!(matches!(r, Err(AppError::NotFound { .. })));
        assert!(!data.exists(), "no folder is created");

        // An existing folder opens without `create`.
        std::fs::create_dir_all(&data).unwrap();
        let c = Arc::clone(&clock);
        let s = ProjectStore::open(Paths::new(&data), move || *c.lock().unwrap(), false).unwrap();
        assert_eq!(s.summaries().len(), 1);
    }

    fn is_corrupt<T>(r: AppResult<T>) -> bool {
        matches!(r, Err(AppError::Corrupt { .. }))
    }

    #[test]
    fn failed_project_is_corrupt_everywhere() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::write(data.join("壊れ.xlsx"), "ただのテキスト").unwrap();
        let clock: Clock = Arc::new(Mutex::new(dt("2026-10-14T09:30")));
        let mut s = open_at(&data, &clock);
        s.add_task(INBOX, input("x")).unwrap();
        let b = "壊れ";

        assert!(is_corrupt(s.view(b)));
        assert!(is_corrupt(s.add_task(b, input("x"))));
        assert!(is_corrupt(s.update_task(b, 1, TaskPatch::default())));
        assert!(is_corrupt(s.complete_task(b, 1, true)));
        assert!(is_corrupt(s.delete_task(b, 1)));
        assert!(is_corrupt(s.add_section(b, "s")));
        assert!(is_corrupt(s.rename_section(b, "s", "t")));
        assert!(is_corrupt(s.reorder_sections(b, &[])));
        assert!(is_corrupt(s.reorder_tasks(b, None, &[])));
        assert!(is_corrupt(s.move_task(b, 1, INBOX, None)));
        assert!(is_corrupt(s.move_task(INBOX, 1, b, None)));
        assert!(is_corrupt(s.save(b)));
        // A missing task in a loaded project stays NotFound.
        assert!(matches!(
            s.complete_task(INBOX, 99, true),
            Err(AppError::NotFound { .. })
        ));
    }

    #[test]
    fn move_task_adds_assignees_to_target() {
        let mut e = env();
        e.store.create_project("A", "c").unwrap();
        e.store.create_project("B", "c").unwrap();
        e.store.add_task("A", input("親")).unwrap();
        e.store.add_task("A", child_of("子", 1)).unwrap();
        let patch = TaskPatch {
            assignee: Some("佐藤".into()),
            ..Default::default()
        };
        e.store.update_task("A", 2, patch).unwrap();
        e.store.move_task("A", 1, "B", None).unwrap();
        e.store.save("B").unwrap();

        let b = read_project_book(&e.data().join("B.xlsx")).unwrap();
        let me = e.store.settings().display_name;
        assert!(
            b.assignees.contains(&"佐藤".to_string()),
            "{:?}",
            b.assignees
        );
        assert_eq!(b.assignees.iter().filter(|a| **a == me).count(), 1);
    }

    fn ymd(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    fn hm(h: u32, m: u32) -> NaiveTime {
        NaiveTime::from_hms_opt(h, m, 0).unwrap()
    }

    #[test]
    fn completing_a_recurring_task_moves_the_due_date() {
        let mut e = env(); // clock = 2026-10-14 (Wednesday) 09:30
        let mut i = input("ゴミ出し");
        i.due = Some(ymd(2026, 10, 13)); // a Tuesday
        i.due_time = Some(hm(8, 0));
        i.rrule = Some("FREQ=WEEKLY;BYDAY=TU".into());
        let v = e.store.add_task(INBOX, i).unwrap();
        let no = v.tasks[0].no;
        assert_eq!(v.tasks[0].reminders, vec!["-0m".to_string()]); // default reminder
        let v = e.store.complete_task(INBOX, no, true).unwrap();
        let t = &v.tasks[0];
        assert_eq!(t.progress, 0);
        assert_eq!(t.completed_at, None);
        assert_eq!(t.due, Some(ymd(2026, 10, 20)));
        assert_eq!(t.due_time, Some(hm(8, 0)));
        assert_eq!(t.rrule_label.as_deref(), Some("毎週火曜"));
        assert!(v.warnings.is_empty());
        assert_eq!(e.store.dirty_projects(), vec![INBOX.to_string()]);
    }

    fn open_count(e: &Env) -> u32 {
        e.store
            .summaries()
            .iter()
            .find(|p| p.name == INBOX)
            .unwrap()
            .task_count
    }

    /// Parent 1 with child 2 and grandchild 3 (plus an unrelated top-level 4).
    fn family(e: &mut Env) {
        e.store.add_task(INBOX, input("p")).unwrap();
        e.store.add_task(INBOX, child_of("c", 1)).unwrap();
        e.store.add_task(INBOX, child_of("g", 2)).unwrap();
        e.store.add_task(INBOX, input("other")).unwrap();
    }

    #[test]
    fn completing_a_parent_completes_its_open_descendants() {
        let mut e = env();
        family(&mut e);
        assert_eq!(open_count(&e), 4);
        e.store.complete_task(INBOX, 2, true).unwrap(); // the child alone: grandchild follows
        let v = e.store.complete_task(INBOX, 1, true).unwrap();
        let by = |n: u32| v.tasks.iter().find(|t| t.no == n).unwrap().clone();
        assert!(by(1).progress == 100 && by(2).progress == 100 && by(3).progress == 100);
        assert_eq!(by(1).completed_at, by(3).completed_at);
        assert_eq!(by(4).progress, 0);
        assert_eq!(open_count(&e), 1);
    }

    #[test]
    fn counts_skip_rows_under_a_completed_parent() {
        let mut e = env();
        family(&mut e);
        // Finish the child (grandchild follows), reopen only the child: the grandchild stays done.
        e.store.complete_task(INBOX, 2, true).unwrap();
        e.store.complete_task(INBOX, 2, false).unwrap();
        assert_eq!(open_count(&e), 3); // p, c, other (g stays done)
    }

    #[test]
    fn reopening_a_parent_leaves_subtasks_and_undo_restores_them() {
        let mut e = env();
        family(&mut e);
        e.store.complete_task(INBOX, 1, true).unwrap();
        let v = e.store.complete_task(INBOX, 1, false).unwrap();
        assert_eq!(v.tasks.iter().find(|t| t.no == 2).unwrap().progress, 100);
        e.store.complete_task(INBOX, 1, true).unwrap();
        let v = e.store.complete_task_with(INBOX, 1, false, true).unwrap();
        assert!(
            v.tasks
                .iter()
                .filter(|t| t.no <= 3)
                .all(|t| t.progress == 0)
        );
    }

    #[test]
    fn undo_keeps_subtasks_finished_earlier() {
        let mut e = env();
        family(&mut e);
        e.store.complete_task(INBOX, 3, true).unwrap();
        *e.clock.lock().unwrap() = dt("2026-10-14T10:30");
        e.store.complete_task(INBOX, 1, true).unwrap();
        let v = e.store.complete_task_with(INBOX, 1, false, true).unwrap();
        let by = |n: u32| v.tasks.iter().find(|t| t.no == n).unwrap().progress;
        assert_eq!((by(1), by(2), by(3)), (0, 0, 100));
    }

    #[test]
    fn a_recurring_parent_moves_on_and_leaves_subtasks() {
        let mut e = env();
        let mut i = input("p");
        i.due = Some(ymd(2026, 10, 13));
        i.rrule = Some("FREQ=WEEKLY;BYDAY=TU".into());
        e.store.add_task(INBOX, i).unwrap();
        e.store.add_task(INBOX, child_of("c", 1)).unwrap();
        let v = e.store.complete_task(INBOX, 1, true).unwrap();
        assert_eq!(v.tasks.iter().find(|t| t.no == 1).unwrap().progress, 0);
        assert_eq!(v.tasks.iter().find(|t| t.no == 2).unwrap().progress, 0);
    }

    /// Recurring parent 1 with done child 2, its done grandchild 3, open child 4, and an
    /// unrelated done 5. Returns after finishing 2 (so 3 follows) and 5.
    fn recurring_family(e: &mut Env) {
        let mut i = input("p");
        i.due = Some(ymd(2026, 10, 13));
        i.rrule = Some("FREQ=WEEKLY;BYDAY=TU".into());
        e.store.add_task(INBOX, i).unwrap();
        e.store.add_task(INBOX, child_of("c", 1)).unwrap();
        e.store.add_task(INBOX, child_of("g", 2)).unwrap();
        e.store.add_task(INBOX, child_of("open", 1)).unwrap();
        e.store.add_task(INBOX, input("other")).unwrap();
        e.store.complete_task(INBOX, 2, true).unwrap();
        e.store.complete_task(INBOX, 5, true).unwrap();
    }

    #[test]
    fn completing_a_recurring_parent_reopens_done_descendants() {
        let mut e = env();
        recurring_family(&mut e);
        let v = e.store.complete_task(INBOX, 1, true).unwrap();
        let by = |n: u32| v.tasks.iter().find(|t| t.no == n).unwrap().clone();
        assert_eq!(by(1).due, Some(ymd(2026, 10, 20)));
        for n in [1, 2, 3, 4] {
            assert_eq!((by(n).progress, by(n).completed_at), (0, None), "task {n}");
        }
        assert_eq!(by(5).progress, 100); // not a descendant
    }

    #[test]
    fn undo_of_a_recurring_completion_recompletes_exactly_the_reset_ones() {
        let mut e = env();
        recurring_family(&mut e);
        let before = |v: &ProjectView, n: u32| {
            let t = v.tasks.iter().find(|t| t.no == n).unwrap();
            (t.progress, t.completed_at)
        };
        let v0 = e.store.view(INBOX).unwrap();
        let (c0, g0) = (before(&v0, 2), before(&v0, 3));
        assert_eq!(c0.0, 100);
        *e.clock.lock().unwrap() = dt("2026-10-14T10:30");
        e.store.complete_task(INBOX, 1, true).unwrap();
        let v = e.store.complete_task_with(INBOX, 1, false, true).unwrap();
        assert_eq!(before(&v, 2), c0);
        assert_eq!(before(&v, 3), g0);
        assert_eq!(before(&v, 4).0, 0); // was open, stays open
        assert_eq!(before(&v, 1).0, 0);
        // The log is used up: a second undo changes nothing more.
        let v = e.store.complete_task_with(INBOX, 1, false, true).unwrap();
        assert_eq!(before(&v, 2), c0);
    }

    #[test]
    fn recurring_resets_follow_a_rename_and_go_with_a_delete() {
        let mut e = env();
        e.store.create_project("旧", "c").unwrap();
        let mut i = input("p");
        i.due = Some(ymd(2026, 10, 13));
        i.rrule = Some("FREQ=WEEKLY;BYDAY=TU".into());
        e.store.add_task("旧", i).unwrap();
        e.store.add_task("旧", child_of("c", 1)).unwrap();
        e.store.complete_task("旧", 2, true).unwrap();
        e.store.complete_task("旧", 1, true).unwrap();
        e.store.save("旧").unwrap();
        e.store.rename_project("旧", "新").unwrap();
        assert!(e.store.recurring_resets.keys().all(|(p, _)| p == "新"));
        let v = e.store.complete_task_with("新", 1, false, true).unwrap();
        assert_eq!(task(&v, 2).progress, 100);
        e.store.complete_task("新", 1, true).unwrap();
        assert!(!e.store.recurring_resets.is_empty());
        e.store.save("新").unwrap();
        e.store.delete_project("新").unwrap();
        assert!(e.store.recurring_resets.is_empty());
    }

    #[test]
    fn undo_does_not_touch_a_subtask_the_user_changed_meanwhile() {
        let mut e = env();
        recurring_family(&mut e);
        e.store.complete_task(INBOX, 1, true).unwrap();
        e.store.complete_task(INBOX, 2, true).unwrap(); // finished again by hand
        let at = e
            .store
            .view(INBOX)
            .unwrap()
            .tasks
            .iter()
            .find(|t| t.no == 2)
            .unwrap()
            .completed_at;
        let v = e.store.complete_task_with(INBOX, 1, false, true).unwrap();
        let c = v.tasks.iter().find(|t| t.no == 2).unwrap();
        assert_eq!((c.progress, c.completed_at), (100, at));
    }

    #[test]
    fn completion_based_recurrence_counts_from_today() {
        let mut e = env();
        let mut i = input("水やり");
        i.due = Some(ymd(2026, 10, 1));
        i.rrule = Some("FREQ=DAILY;INTERVAL=3;X-FROM=COMPLETED".into());
        let v = e.store.add_task(INBOX, i).unwrap();
        let v = e.store.complete_task(INBOX, v.tasks[0].no, true).unwrap();
        assert_eq!(v.tasks[0].due, Some(ymd(2026, 10, 17)));
    }

    #[test]
    fn unreadable_rrule_completes_normally_with_a_warning() {
        let mut e = env();
        let mut i = input("x");
        i.rrule = Some("FREQ=SOMETIMES".into());
        let v = e.store.add_task(INBOX, i).unwrap();
        let v = e.store.complete_task(INBOX, v.tasks[0].no, true).unwrap();
        assert_eq!(v.tasks[0].progress, 100);
        assert_eq!(v.warnings.len(), 1);
        assert!(v.warnings[0].contains("FREQ=SOMETIMES"));
        // The label falls back to the raw string.
        assert_eq!(v.tasks[0].rrule_label.as_deref(), Some("FREQ=SOMETIMES"));
    }

    #[test]
    fn exhausted_recurrence_is_removed() {
        let mut e = env();
        let mut i = input("最後");
        i.due = Some(ymd(2026, 10, 13));
        i.rrule = Some("FREQ=DAILY;COUNT=1".into());
        let v = e.store.add_task(INBOX, i).unwrap();
        let v = e.store.complete_task(INBOX, v.tasks[0].no, true).unwrap();
        assert_eq!(v.tasks[0].progress, 100);
        assert_eq!(v.tasks[0].rrule, None);
        assert_eq!(v.tasks[0].rrule_label, None);
    }

    #[test]
    fn reopening_a_task_does_not_touch_the_recurrence() {
        let mut e = env();
        let mut i = input("z");
        i.due = Some(ymd(2026, 10, 13));
        i.rrule = Some("FREQ=DAILY;COUNT=1".into());
        let v = e.store.add_task(INBOX, i).unwrap();
        let no = v.tasks[0].no;
        e.store.complete_task(INBOX, no, true).unwrap();
        let v = e.store.complete_task(INBOX, no, false).unwrap();
        assert_eq!(v.tasks[0].progress, 0);
        assert_eq!(v.tasks[0].due, Some(ymd(2026, 10, 13)));
    }

    #[test]
    fn default_reminder_only_when_a_time_is_set_and_none_exist() {
        let mut e = env();
        let mut i = input("時刻なし");
        i.due = Some(ymd(2026, 10, 13));
        let v = e.store.add_task(INBOX, i).unwrap();
        let no = v.tasks[0].no;
        assert!(v.tasks[0].reminders.is_empty());
        let v = e
            .store
            .update_task(
                INBOX,
                no,
                TaskPatch {
                    due_time: Some(Some(hm(10, 0))),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(v.tasks[0].reminders, vec!["-0m".to_string()]);
        // Already has one: untouched when the time changes again.
        let v = e
            .store
            .update_task(
                INBOX,
                no,
                TaskPatch {
                    reminders: Some(vec!["-30m".into()]),
                    ..Default::default()
                },
            )
            .unwrap();
        let v2 = e
            .store
            .update_task(
                INBOX,
                no,
                TaskPatch {
                    due_time: Some(Some(hm(11, 0))),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(v2.tasks[0].reminders, v.tasks[0].reminders);
        // Setting 「なし」 disables it.
        let mut s = e.store.settings();
        s.default_reminder = None;
        e.store.update_settings(s).unwrap();
        let mut i = input("なし設定");
        i.due = Some(ymd(2026, 10, 13));
        i.due_time = Some(hm(10, 0));
        let v = e.store.add_task(INBOX, i).unwrap();
        assert!(v.tasks[1].reminders.is_empty());
    }

    #[test]
    fn a_patch_that_sets_reminders_wins_over_the_default() {
        let mut e = env();
        let mut i = input("a");
        i.due = Some(ymd(2026, 10, 13));
        let v = e.store.add_task(INBOX, i).unwrap();
        let v = e
            .store
            .update_task(
                INBOX,
                v.tasks[0].no,
                TaskPatch {
                    due_time: Some(Some(hm(10, 0))),
                    reminders: Some(vec![]),
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(v.tasks[0].reminders.is_empty());
    }

    #[test]
    fn recurring_completion_drops_absolute_reminders() {
        let mut e = env();
        let mut i = input("y");
        i.due = Some(ymd(2026, 10, 13));
        i.due_time = Some(hm(8, 0));
        i.rrule = Some("FREQ=DAILY".into());
        i.reminders = vec!["-30m".into(), "2026-10-13T07:00".into()];
        let v = e.store.add_task(INBOX, i).unwrap();
        let v = e.store.complete_task(INBOX, v.tasks[0].no, true).unwrap();
        assert_eq!(v.tasks[0].reminders, vec!["-30m".to_string()]);
    }

    #[test]
    fn update_settings_validates_the_new_keys() {
        let mut e = env();
        let mut s = e.store.settings();
        s.default_reminder = Some("-5m".into());
        assert!(e.store.update_settings(s.clone()).is_err());
        s.default_reminder = Some("2026-10-13T07:00".into());
        assert!(e.store.update_settings(s.clone()).is_err());
        s.default_reminder = Some(" -30m ".into());
        s.notify_time = hm(8, 15);
        s.keep_in_tray = false;
        s.notifications = false;
        let back = e.store.update_settings(s.clone()).unwrap();
        s.default_reminder = Some("-30m".into()); // stored trimmed
        assert_eq!(back, s);
    }

    #[test]
    fn rrule_label_is_not_written_to_the_workbook() {
        let mut e = env();
        let mut i = input("w");
        i.rrule = Some("FREQ=DAILY".into());
        let v = e.store.add_task(INBOX, i).unwrap();
        assert!(v.tasks[0].rrule_label.is_some());
        assert!(e.store.all_tasks()[0].rrule_label.is_some());
        e.store.save(INBOX).unwrap();
        let again = e.reopen();
        let t = again.view(INBOX).unwrap().tasks.remove(0);
        assert_eq!(t.rrule.as_deref(), Some("FREQ=DAILY"));
        assert!(t.rrule_label.is_some()); // recomputed from rrule on view
    }

    // ---- sync helpers (Phase 4) ----

    #[test]
    fn conflict_copies_are_not_adopted() {
        let e = env();
        std::fs::copy(
            e.data().join("受信トレイ.xlsx"),
            e.data().join("受信トレイ (競合 2026-10-16 0930).xlsx"),
        )
        .unwrap();
        let again = e.reopen();
        assert_eq!(again.summaries().len(), 1);
        assert_eq!(file_key("a (競合 2026-10-16 0930).xlsx"), None);
    }

    #[test]
    fn file_key_maps_names_to_store_keys() {
        assert_eq!(file_key("仕事.xlsx").as_deref(), Some("仕事"));
        assert_eq!(file_key(COMMON_FILE).as_deref(), Some(COMMON_KEY));
        for name in [
            "~$a.xlsx",
            ".powertodo-1.tmp",
            "a.txt",
            "sub/a.xlsx",
            "a\\b.xlsx",
        ] {
            assert_eq!(file_key(name), None, "{name}");
        }
    }

    #[test]
    fn write_downloaded_is_recorded_as_our_own_write() {
        let mut e = env();
        e.store.create_project("仕事", DEFAULT_COLOR).unwrap();
        let other = env();
        let bytes = std::fs::read(other.data().join("受信トレイ.xlsx")).unwrap();
        e.store.write_downloaded("仕事.xlsx", &bytes).unwrap();
        assert_eq!(std::fs::read(e.data().join("仕事.xlsx")).unwrap(), bytes);
        assert!(!e.store.changed_on_disk("仕事"));
        // Only the exact file name of a store file is written.
        assert!(e.store.write_downloaded("仕事.XLSX", &bytes).is_err());
        assert!(e.store.write_downloaded("a.txt", &bytes).is_err());
        assert!(e.store.write_downloaded("../x.xlsx", &bytes).is_err());
    }

    #[test]
    fn keep_copy_before_sync_copies_into_archive() {
        let e = env();
        let original = std::fs::read(e.data().join("受信トレイ.xlsx")).unwrap();
        let at = dt("2026-10-16T09:30");
        let first = e
            .store
            .keep_copy_before_sync("受信トレイ.xlsx", at)
            .unwrap();
        let second = e
            .store
            .keep_copy_before_sync("受信トレイ.xlsx", at)
            .unwrap();
        assert_eq!(
            first,
            e.data()
                .join("archive/受信トレイ (同期前 2026-10-16 0930).xlsx")
        );
        assert_eq!(
            second,
            e.data()
                .join("archive/受信トレイ (同期前 2026-10-16 0930-2).xlsx")
        );
        assert_eq!(std::fs::read(&first).unwrap(), original);
        // The file itself stays.
        assert!(e.data().join("受信トレイ.xlsx").exists());
        let common = e.store.keep_copy_before_sync(COMMON_FILE, at).unwrap();
        assert!(common.ends_with("archive/_PowerToDo (同期前 2026-10-16 0930).xlsx"));
    }

    #[test]
    fn archive_synced_moves_listed_and_unlisted_files() {
        let mut e = env();
        e.store.create_project("仕事", DEFAULT_COLOR).unwrap();
        e.store.archive_synced("仕事.xlsx").unwrap();
        assert!(!e.data().join("仕事.xlsx").exists());
        assert!(e.data().join("archive/仕事 (20261014-0930).xlsx").exists());
        assert!(e.store.summaries().iter().all(|p| p.name != "仕事"));
        // A file the store does not list (it appeared after opening) is just moved.
        std::fs::copy(e.data().join("受信トレイ.xlsx"), e.data().join("外.xlsx")).unwrap();
        e.store.archive_synced("外.xlsx").unwrap();
        assert!(!e.data().join("外.xlsx").exists());
        assert!(e.data().join("archive/外 (20261014-0930).xlsx").exists());
        assert!(e.store.archive_synced("受信トレイ.xlsx").is_err());
        assert!(e.store.archive_synced(COMMON_FILE).is_err());
    }

    #[test]
    fn project_names_cannot_look_like_conflict_copies() {
        let mut e = env();
        assert!(
            e.store
                .create_project("a (競合 2026-10-16 0930)", DEFAULT_COLOR)
                .is_err()
        );
        e.store.create_project("a", DEFAULT_COLOR).unwrap();
        assert!(
            e.store
                .rename_project("a", "a (競合 2026-10-16 0930)")
                .is_err()
        );
    }

    #[test]
    fn a_corrupt_download_is_not_written() {
        let mut e = env();
        let before = std::fs::read(e.data().join("受信トレイ.xlsx")).unwrap();
        let err = e
            .store
            .write_downloaded("受信トレイ.xlsx", b"nope")
            .unwrap_err();
        assert!(matches!(err, AppError::Corrupt { .. }));
        assert_eq!(
            std::fs::read(e.data().join("受信トレイ.xlsx")).unwrap(),
            before
        );
        assert!(e.store.write_downloaded(COMMON_FILE, b"nope").is_err());
    }

    #[test]
    fn pristine_inbox_and_common() {
        let mut e = env();
        assert!(e.store.is_pristine(INBOX));
        assert!(e.store.is_pristine(COMMON_KEY));
        e.store.add_task(INBOX, input("a")).unwrap();
        assert!(!e.store.is_pristine(INBOX));
        e.store.save(INBOX).unwrap();
        assert!(!e.store.is_pristine(INBOX));
        // Another display name is still pristine; another setting is not.
        let mut s = e.store.settings();
        s.display_name = "たろう".into();
        e.store.update_settings(s.clone()).unwrap();
        e.store.save_common().unwrap();
        assert!(e.store.is_pristine(COMMON_KEY));
        s.week_start = "sun".into();
        e.store.update_settings(s).unwrap();
        e.store.save_common().unwrap();
        assert!(!e.store.is_pristine(COMMON_KEY));
        let mut f = env();
        f.store.create_project("仕事", DEFAULT_COLOR).unwrap();
        assert!(!f.store.is_pristine(COMMON_KEY));
        assert!(!f.store.is_pristine("仕事"));
    }

    #[test]
    fn pristine_inbox_needs_default_assignees_and_no_unknown_columns() {
        let mut e = env();
        let name = e.store.settings().display_name;
        let set = |e: &mut Env, f: &dyn Fn(&mut ProjectBook)| {
            let Some(LoadedProject::Ok(b)) = e.store.books.get_mut(INBOX) else {
                panic!("inbox not loaded");
            };
            f(b);
        };
        set(&mut e, &|b| b.assignees = vec![]);
        assert!(e.store.is_pristine(INBOX));
        set(&mut e, &|b| b.assignees = vec![name.clone()]);
        assert!(e.store.is_pristine(INBOX));
        set(&mut e, &|b| b.assignees = vec![name.clone(), "佐藤".into()]);
        assert!(!e.store.is_pristine(INBOX));
        set(&mut e, &|b| b.assignees = vec!["佐藤".into()]);
        assert!(!e.store.is_pristine(INBOX));
        set(&mut e, &|b| b.assignees = vec![name.clone()]);
        set(&mut e, &|b| b.unknown_columns = vec!["予備".into()]);
        assert!(!e.store.is_pristine(INBOX));
    }

    #[test]
    fn pristine_common_needs_the_default_inbox_row_and_no_unknown_columns() {
        let tweak = |f: &dyn Fn(&mut CommonBook)| {
            let mut e = env();
            assert!(e.store.is_pristine(COMMON_KEY));
            f(&mut e.store.common);
            e.store.is_pristine(COMMON_KEY)
        };
        assert!(!tweak(&|c| c.projects[0].color = "var(--color-red)".into()));
        assert!(!tweak(&|c| c.projects[0].favorite = true));
        assert!(!tweak(&|c| c.projects[0].order = 3));
        assert!(!tweak(&|c| c.projects[0].inbox = false));
        assert!(!tweak(&|c| c.project_columns = vec!["メモ".into()]));
        assert!(!tweak(&|c| c.label_columns = vec!["メモ".into()]));
        assert!(tweak(&|_| {}));
    }

    #[test]
    fn only_a_lower_case_xlsx_extension_is_adopted() {
        assert_eq!(
            adoptable_stem(Path::new("仕事.xlsx")).as_deref(),
            Some("仕事")
        );
        for name in ["仕事.XLSX", "仕事.Xlsx", "仕事.xlsm", "仕事"] {
            assert_eq!(adoptable_stem(Path::new(name)), None, "{name}");
        }
        assert_eq!(file_key("仕事.XLSX"), None);
    }

    // ---- comments follow tasks and projects (spec ① §3.5) ----

    fn comment(e: &Env, project: &str, no: u32) {
        let line = crate::store::comments::Line {
            id: crate::store::comments::new_id(1),
            op: crate::store::comments::Op::Add,
            target: None,
            at: "2026-10-25T21:00:00+09:00".into(),
            author: "たろう".into(),
            text: Some("メモ".into()),
            files: None,
        };
        crate::store::comments::append(&Paths::new(e.data()), project, no, &line).unwrap();
    }

    fn has_comments(e: &Env, project: &str, no: u32) -> bool {
        Paths::new(e.data())
            .comments_dir()
            .join(crate::store::comments::file_name(project, no))
            .exists()
    }

    fn archived_comments(e: &Env) -> usize {
        std::fs::read_dir(Paths::new(e.data()).archive_dir())
            .map(|d| {
                d.flatten()
                    .filter(|x| x.file_name().to_string_lossy().ends_with(".jsonl"))
                    .count()
            })
            .unwrap_or(0)
    }

    #[test]
    fn rename_project_renames_comment_files() {
        let mut e = env();
        e.store.create_project("仕事", "c").unwrap();
        e.store.add_task("仕事", input("a")).unwrap();
        comment(&e, "仕事", 1);
        e.store.rename_project("仕事", "業務").unwrap();
        assert!(has_comments(&e, "業務", 1));
        assert!(!has_comments(&e, "仕事", 1));
    }

    #[test]
    fn rename_and_delete_project_carry_its_documents() {
        let mut e = env();
        e.store.create_project("仕事", "c").unwrap();
        e.store.add_task("仕事", input("a")).unwrap();
        e.store.save("仕事").unwrap();
        let paths = Paths::new(e.data());
        let at = chrono::DateTime::parse_from_rfc3339("2026-11-28T10:00:00+09:00").unwrap();
        crate::store::docs::create(&paths, "仕事", None, "a", "", "", at, 1).unwrap();
        e.store.rename_project("仕事", "業務").unwrap();
        assert_eq!(crate::store::docs::list(&paths, "業務").unwrap().len(), 1);
        e.store.delete_project("業務").unwrap();
        assert!(crate::store::docs::list(&paths, "業務").unwrap().is_empty());
    }

    #[test]
    fn rename_section_carries_its_documents() {
        let mut e = env();
        e.store.create_project("仕事", "c").unwrap();
        e.store.add_section("仕事", "旧").unwrap();
        let paths = Paths::new(e.data());
        let at = chrono::DateTime::parse_from_rfc3339("2026-11-28T10:00:00+09:00").unwrap();
        let d = crate::store::docs::create(&paths, "仕事", Some("旧"), "a", "", "", at, 1).unwrap();
        e.store.rename_section("仕事", "旧", "新").unwrap();
        assert_eq!(
            crate::store::docs::read(&paths, "仕事", &d.id).unwrap().section.as_deref(),
            Some("新")
        );
    }

    #[test]
    fn delete_project_archives_comment_files() {
        let mut e = env();
        e.store.create_project("仕事", "c").unwrap();
        e.store.add_task("仕事", input("a")).unwrap();
        e.store.save("仕事").unwrap();
        comment(&e, "仕事", 1);
        e.store.delete_project("仕事").unwrap();
        assert!(!has_comments(&e, "仕事", 1));
        assert_eq!(archived_comments(&e), 1);
    }

    #[test]
    fn delete_task_archives_comments() {
        let mut e = env();
        e.store.create_project("仕事", "c").unwrap();
        e.store.add_task("仕事", input("a")).unwrap();
        e.store.add_task("仕事", child_of("b", 1)).unwrap();
        e.store.add_task("仕事", input("c")).unwrap();
        for no in [1, 2, 3] {
            comment(&e, "仕事", no);
        }
        e.store.delete_task("仕事", 1).unwrap();
        assert!(!has_comments(&e, "仕事", 1));
        assert!(
            !has_comments(&e, "仕事", 2),
            "the subtask's comments go too"
        );
        assert!(has_comments(&e, "仕事", 3));
        assert_eq!(archived_comments(&e), 2);
    }

    #[test]
    fn move_task_moves_comments_with_the_new_numbers() {
        let mut e = env();
        e.store.create_project("A", "c").unwrap();
        e.store.create_project("B", "c").unwrap();
        e.store.add_task("B", input("b1")).unwrap();
        e.store.add_task("A", input("a1")).unwrap();
        e.store.add_task("A", child_of("a2", 1)).unwrap();
        comment(&e, "A", 1);
        comment(&e, "A", 2);
        let (_, to, _) = e.store.move_task("A", 1, "B", None).unwrap();
        assert_eq!(nos(&to), vec![1, 2, 3]);
        assert!(has_comments(&e, "B", 2) && has_comments(&e, "B", 3));
        assert!(!has_comments(&e, "A", 1) && !has_comments(&e, "A", 2));
    }
    // ---- activity log (completions and reopenings) ----

    #[test]
    fn productivity_settings_are_stored_and_a_vacation_change_is_logged() {
        use crate::store::activity::Op;
        let mut e = activity_env();
        assert_eq!(
            e.store.productivity_settings(),
            ProductivitySettings::default()
        );
        let mut s = e.store.productivity_settings();
        s.daily_goal = 3;
        s.days_off = vec![7, 7, 9, 1];
        e.store.set_productivity_settings(s.clone()).unwrap();
        assert!(e.store.common_dirty());
        assert!(log_of(&e).is_empty());
        s.days_off = vec![1, 7];
        assert_eq!(e.store.productivity_settings(), s);

        later(&e);
        s.vacation = true;
        e.store.set_productivity_settings(s.clone()).unwrap();
        // Saving the same value again adds no line.
        e.store.set_productivity_settings(s.clone()).unwrap();
        let lines = log_of(&e);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].op, Op::Vacation);
        assert_eq!(lines[0].on, Some(true));
        assert_eq!(lines[0].device, "dev-a");

        e.store.save_common().unwrap();
        assert_eq!(e.reopen().productivity_settings(), s);
    }

    fn late_task(e: &mut Env, due: &str) {
        let mut i = input("遅れ");
        i.due = Some(NaiveDate::parse_from_str(due, "%Y-%m-%d").unwrap());
        e.store.add_task(INBOX, i).unwrap();
    }

    fn penalties(e: &Env) -> usize {
        log_of(e)
            .iter()
            .filter(|l| l.op == crate::store::activity::Op::Penalty)
            .count()
    }

    #[test]
    fn a_task_four_days_late_records_one_penalty_a_day() {
        let mut e = activity_env();
        *e.clock.lock().unwrap() = dt("2026-12-14T09:30"); // Monday
        late_task(&mut e, "2026-12-10");
        assert!(e.store.record_penalty_if_due().unwrap());
        assert!(!e.store.record_penalty_if_due().unwrap());
        assert_eq!(penalties(&e), 1);
        *e.clock.lock().unwrap() = dt("2026-12-15T09:30");
        assert!(e.store.record_penalty_if_due().unwrap());
        assert_eq!(penalties(&e), 2);
    }

    #[test]
    fn three_days_late_records_nothing() {
        let mut e = activity_env();
        *e.clock.lock().unwrap() = dt("2026-12-14T09:30");
        late_task(&mut e, "2026-12-11");
        assert!(!e.store.record_penalty_if_due().unwrap());
        // A finished task does not count, however late.
        let mut i = input("済");
        i.due = Some(NaiveDate::from_ymd_opt(2026, 12, 1).unwrap());
        e.store.add_task(INBOX, i).unwrap();
        e.store.complete_task(INBOX, 2, true).unwrap();
        assert_eq!(penalties(&e), 0);
        assert!(!e.store.record_penalty_if_due().unwrap());
    }

    #[test]
    fn no_penalty_on_a_day_off_or_during_vacation_or_without_karma_or_device() {
        let mut e = activity_env();
        late_task(&mut e, "2026-12-01");
        *e.clock.lock().unwrap() = dt("2026-12-13T09:30"); // Sunday, a day off
        assert!(!e.store.record_penalty_if_due().unwrap());
        *e.clock.lock().unwrap() = dt("2026-12-14T09:30");
        let base = e.store.productivity_settings();
        let mut s = base.clone();
        s.vacation = true;
        e.store.set_productivity_settings(s).unwrap();
        assert!(!e.store.record_penalty_if_due().unwrap());
        let mut s = base.clone();
        s.karma = false;
        e.store.set_productivity_settings(s).unwrap();
        assert!(!e.store.record_penalty_if_due().unwrap());
        e.store.set_productivity_settings(base).unwrap();
        e.store.set_activity_device(None);
        assert!(!e.store.record_penalty_if_due().unwrap());
        e.store.set_activity_device(Some("dev-a".into()));
        assert!(e.store.record_penalty_if_due().unwrap());
        assert_eq!(penalties(&e), 1);
    }

    #[test]
    fn productivity_settings_without_a_device_log_nothing() {
        let mut e = env();
        let mut s = e.store.productivity_settings();
        s.vacation = true;
        e.store.set_productivity_settings(s).unwrap();
        assert!(log_of(&e).is_empty());
    }

    fn activity_env() -> Env {
        let mut e = env();
        e.store.set_activity_device(Some("dev-a".into()));
        e
    }

    fn later(e: &Env) {
        *e.clock.lock().unwrap() += chrono::Duration::minutes(1);
    }

    fn log_of(e: &Env) -> Vec<crate::store::activity::Entry> {
        crate::store::activity::read_all(&Paths::new(e.data())).unwrap()
    }

    #[test]
    fn completing_writes_one_done_line() {
        use crate::store::activity::Op;
        let mut e = activity_env();
        e.store.add_task(INBOX, input("資料")).unwrap();
        e.store.complete_task(INBOX, 1, true).unwrap();
        let all = log_of(&e);
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].op, Op::Done);
        assert_eq!(all[0].project.as_deref(), Some(INBOX));
        assert_eq!(all[0].no, Some(1));
        assert_eq!(all[0].device, "dev-a");
        assert_eq!(all[0].recurring, Some(false));
    }

    #[test]
    fn complete_reopen_complete_leaves_one_open_done() {
        use crate::store::activity::Op;
        let mut e = activity_env();
        e.store.add_task(INBOX, input("資料")).unwrap();
        e.store.complete_task(INBOX, 1, true).unwrap();
        later(&e);
        e.store.complete_task(INBOX, 1, false).unwrap();
        later(&e);
        e.store.complete_task(INBOX, 1, true).unwrap();
        let all = log_of(&e);
        let ops: Vec<_> = all.iter().map(|x| x.op).collect();
        assert_eq!(ops, vec![Op::Done, Op::Undo, Op::Done]);
        assert_eq!(all[1].of.as_deref(), Some(all[0].id.as_str()));
    }

    #[test]
    fn a_reopening_after_restart_finds_the_done_line_in_the_log() {
        use crate::store::activity::Op;
        let mut e = activity_env();
        e.store.add_task(INBOX, input("資料")).unwrap();
        e.store.complete_task(INBOX, 1, true).unwrap();
        e.store.save(INBOX).unwrap();
        later(&e);
        let mut s2 = e.reopen();
        s2.set_activity_device(Some("dev-a".into()));
        s2.complete_task(INBOX, 1, false).unwrap();
        let all = log_of(&e);
        assert_eq!(all.len(), 2);
        assert_eq!(all[1].op, Op::Undo);
        assert_eq!(all[1].of.as_deref(), Some(all[0].id.as_str()));
    }

    #[test]
    fn a_reopening_after_restart_undoes_the_normal_line_not_its_import_twin() {
        use crate::store::activity::{self, Op};
        let mut e = activity_env();
        e.store.add_task(INBOX, input("資料")).unwrap();
        e.store.complete_task(INBOX, 1, true).unwrap();
        e.store.save(INBOX).unwrap();
        let n = log_of(&e).remove(0);
        // The import twin sorts after the numeric id at the same minute.
        let twin = activity::Entry {
            id: "import-twin".into(),
            device: "dev-a".into(),
            ..n.clone()
        };
        activity::append(&Paths::new(e.data()), "dev-a", &[twin]).unwrap();
        later(&e);
        let mut s2 = e.reopen();
        s2.set_activity_device(Some("dev-a".into()));
        s2.complete_task(INBOX, 1, false).unwrap();
        let undo = log_of(&e)
            .into_iter()
            .find(|x| x.op == Op::Undo)
            .expect("an undo line");
        assert_eq!(undo.of.as_deref(), Some(n.id.as_str()));
    }

    #[test]
    fn a_patch_to_100_percent_is_a_completion_too() {
        let mut e = activity_env();
        e.store.add_task(INBOX, input("資料")).unwrap();
        let patch = TaskPatch {
            progress: Some(100),
            ..Default::default()
        };
        e.store.update_task(INBOX, 1, patch).unwrap();
        assert_eq!(log_of(&e).len(), 1);
    }

    #[test]
    fn completing_a_parent_records_its_open_subtasks() {
        let mut e = activity_env();
        e.store.add_task(INBOX, input("親")).unwrap();
        e.store.add_task(INBOX, child_of("子", 1)).unwrap();
        e.store.complete_task(INBOX, 1, true).unwrap();
        assert_eq!(log_of(&e).len(), 2);
    }

    #[test]
    fn a_recurring_completion_is_recorded_as_recurring() {
        let mut e = activity_env();
        let mut i = input("毎日");
        i.due = Some(ymd(2026, 10, 14));
        i.rrule = Some("FREQ=DAILY".into());
        e.store.add_task(INBOX, i).unwrap();
        e.store.complete_task(INBOX, 1, true).unwrap();
        let all = log_of(&e);
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].recurring, Some(true));
        // The due date it was judged against is the one before it moved on.
        assert_eq!(all[0].due, Some(ymd(2026, 10, 14)));
        assert_eq!(all[0].on_time, Some(true));
    }

    #[test]
    fn undoing_a_recurring_completion_in_the_same_run_records_an_undo() {
        use crate::store::activity::Op;
        let mut e = activity_env();
        let mut i = input("毎日");
        i.due = Some(ymd(2026, 10, 14));
        i.rrule = Some("FREQ=DAILY".into());
        e.store.add_task(INBOX, i).unwrap();
        e.store.complete_task(INBOX, 1, true).unwrap();
        later(&e);
        e.store.complete_task_with(INBOX, 1, false, true).unwrap();
        let ops: Vec<_> = log_of(&e).iter().map(|x| x.op).collect();
        assert_eq!(ops, vec![Op::Done, Op::Undo]);
    }

    #[test]
    fn without_a_device_nothing_is_recorded() {
        let mut e = env();
        e.store.add_task(INBOX, input("資料")).unwrap();
        e.store.complete_task(INBOX, 1, true).unwrap();
        assert!(log_of(&e).is_empty());
    }

    #[test]
    fn importing_twice_imports_once() {
        let mut e = env();
        e.store.add_task(INBOX, input("資料")).unwrap();
        e.store.complete_task(INBOX, 1, true).unwrap();
        e.store.set_activity_device(Some("dev-a".into()));
        assert!(e.store.import_activity_once().unwrap());
        assert!(!e.store.import_activity_once().unwrap());
        assert_eq!(log_of(&e).len(), 1);
    }
}

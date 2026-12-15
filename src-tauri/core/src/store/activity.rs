//! The completion log (spec 生産性 §1.1): `_activity/<device>.jsonl`, one JSON object per line.
//! Each device writes only its own file; `import.jsonl` holds the one-time import from the
//! workbooks. Lines are merged by `id` (the same rule as `_comments`), so a line written by two
//! devices with one id is read once.

use std::collections::BTreeMap;
use std::io::{Read, Seek, SeekFrom, Write};

use chrono::{NaiveDate, NaiveDateTime};
use serde::{Deserialize, Serialize};

use crate::domain::Task;
use crate::error::{AppError, AppResult};
use crate::store::paths::Paths;
use crate::store::project_book::ProjectBook;

pub const ACTIVITY_DIR: &str = "_activity";
pub const IMPORT_FILE: &str = "import.jsonl";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Op {
    Done,
    Undo,
    Penalty,
    Vacation,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub id: String,
    pub op: Op,
    #[serde(with = "at_format")]
    pub at: NaiveDateTime,
    pub device: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub no: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimate: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due: Option<NaiveDate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_time: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recurring: Option<bool>,
    /// The id of the `done` line an `undo` cancels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub of: Option<String>,
    /// Vacation mode turned on (`true`) or off (`false`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<bool>,
}

mod at_format {
    use chrono::NaiveDateTime;
    use serde::{Deserialize, Deserializer, Serializer};
    const F: &str = "%Y-%m-%dT%H:%M:%S";
    pub fn serialize<S: Serializer>(v: &NaiveDateTime, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&v.format(F).to_string())
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<NaiveDateTime, D::Error> {
        let s = String::deserialize(d)?;
        NaiveDateTime::parse_from_str(&s, F).map_err(serde::de::Error::custom)
    }
}

impl Entry {
    fn bare(id: String, op: Op, at: NaiveDateTime, device: &str) -> Self {
        Entry {
            id,
            op,
            at,
            device: device.to_string(),
            project: None,
            no: None,
            title: None,
            weight: None,
            estimate: None,
            due: None,
            on_time: None,
            recurring: None,
            of: None,
            on: None,
        }
    }

    /// One per date: the id is the date, so two devices' penalty lines for a day merge to one.
    pub fn penalty(at: NaiveDateTime, device: &str) -> Self {
        Entry::bare(format!("penalty-{}", at.date()), Op::Penalty, at, device)
    }

    pub fn vacation(id: String, at: NaiveDateTime, device: &str, on: bool) -> Self {
        Entry {
            on: Some(on),
            ..Entry::bare(id, Op::Vacation, at, device)
        }
    }

    pub fn undo(id: String, at: NaiveDateTime, device: &str, of: &Entry) -> Self {
        Entry {
            project: of.project.clone(),
            no: of.no,
            of: Some(of.id.clone()),
            ..Entry::bare(id, Op::Undo, at, device)
        }
    }
}

pub fn done_entry(
    id: String,
    at: NaiveDateTime,
    device: &str,
    project: &str,
    t: &Task,
    recurring: bool,
) -> Entry {
    Entry {
        project: Some(project.to_string()),
        no: Some(t.no),
        title: Some(t.title.clone()),
        weight: t.weight,
        estimate: t.estimate_minutes,
        due: t.due,
        on_time: Some(t.due.is_some_and(|d| at.date() <= d)),
        recurring: Some(recurring),
        ..Entry::bare(id, Op::Done, at, device)
    }
}

fn file_of(paths: &Paths, device: &str) -> std::path::PathBuf {
    paths.activity_dir().join(format!("{device}.jsonl"))
}

pub fn append(paths: &Paths, device: &str, entries: &[Entry]) -> AppResult<()> {
    if entries.is_empty() {
        return Ok(());
    }
    std::fs::create_dir_all(paths.activity_dir())?;
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(file_of(paths, device))?;
    let mut buf = String::new();
    // A crash can leave a last line without its newline: start a fresh line.
    let len = f.metadata()?.len();
    if len > 0 {
        let mut last = [0u8; 1];
        let mut r = std::fs::File::open(file_of(paths, device))?;
        r.seek(SeekFrom::Start(len - 1))?;
        r.read_exact(&mut last)?;
        if last[0] != b'\n' {
            buf.push('\n');
        }
    }
    for e in entries {
        buf.push_str(&serde_json::to_string(e).map_err(|e| AppError::Io {
            message: e.to_string(),
        })?);
        buf.push('\n');
    }
    f.write_all(buf.as_bytes())?;
    Ok(())
}

pub fn read_all(paths: &Paths) -> AppResult<Vec<Entry>> {
    let dir = paths.activity_dir();
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut by_id: BTreeMap<String, Entry> = BTreeMap::new();
    for item in std::fs::read_dir(&dir)? {
        let path = item?.path();
        if path.extension().and_then(|e| e.to_str()) != Some("jsonl") {
            continue;
        }
        // Bytes, not text: a line cut in the middle of a multibyte character (a crash while
        // writing) must not hide the lines before it. A file that cannot be read is skipped.
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        for line in bytes.split(|b| *b == b'\n') {
            if let Ok(e) = serde_json::from_slice::<Entry>(line) {
                by_id.entry(e.id.clone()).or_insert(e);
            }
        }
    }
    let mut all: Vec<Entry> = by_id.into_values().collect();
    all.sort_by(|a, b| a.at.cmp(&b.at).then_with(|| a.id.cmp(&b.id)));
    Ok(all)
}

pub fn import_once(
    paths: &Paths,
    device: &str,
    books: &[(String, &ProjectBook)],
) -> AppResult<bool> {
    let dir = paths.activity_dir();
    let has_any = dir.is_dir()
        && std::fs::read_dir(&dir)?
            .filter_map(Result::ok)
            .any(|e| e.path().extension().and_then(|x| x.to_str()) == Some("jsonl"));
    if has_any {
        return Ok(false);
    }
    let mut entries = Vec::new();
    for (project, book) in books {
        for t in &book.tasks {
            if let (100, Some(at)) = (t.progress, t.completed_at) {
                let id = format!(
                    "import-{project}-{}-{}",
                    t.no,
                    at.format("%Y-%m-%dT%H:%M:%S")
                );
                entries.push(done_entry(id, at, device, project, t, false));
            }
        }
    }
    std::fs::create_dir_all(&dir)?;
    let mut text = String::new();
    for e in &entries {
        text.push_str(&serde_json::to_string(e).map_err(|e| AppError::Io {
            message: e.to_string(),
        })?);
        text.push('\n');
    }
    crate::store::paths::write_atomic(&dir.join(IMPORT_FILE), text.as_bytes())?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::Priority;

    fn dt(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M").unwrap()
    }

    fn task(no: u32, title: &str) -> Task {
        Task {
            no,
            project: "仕事".into(),
            category: None,
            title: title.into(),
            assignee: String::new(),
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
            order: no,
            created_at: dt("2026-10-10T09:00"),
            completed_at: None,
            extra: Default::default(),
            weight: None,
            estimate_minutes: None,
            kept_cells: Default::default(),
        }
    }

    #[test]
    fn append_then_read_round_trips_and_sorts_by_time() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(dir.path());
        let a = Entry::penalty(dt("2026-12-10T09:00"), "dev-a");
        let mut b = Entry::penalty(dt("2026-12-09T09:00"), "dev-b");
        b.id = "x".into();
        append(&paths, "dev-a", &[a.clone()]).unwrap();
        append(&paths, "dev-b", &[b.clone()]).unwrap();
        let all = read_all(&paths).unwrap();
        assert_eq!(all, vec![b, a]);
    }

    #[test]
    fn the_same_id_in_two_files_is_read_once() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(dir.path());
        let p = Entry::penalty(dt("2026-12-10T09:00"), "dev-a");
        append(&paths, "dev-a", &[p.clone()]).unwrap();
        append(
            &paths,
            "dev-b",
            &[Entry {
                device: "dev-b".into(),
                ..p.clone()
            }],
        )
        .unwrap();
        assert_eq!(read_all(&paths).unwrap().len(), 1);
    }

    #[test]
    fn unknown_and_broken_lines_are_skipped() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(dir.path());
        std::fs::create_dir_all(paths.activity_dir()).unwrap();
        std::fs::write(
            paths.activity_dir().join("dev-a.jsonl"),
            "not json\n{\"id\":\"1\",\"op\":\"later\",\"at\":\"2026-12-10T09:00:00\",\"device\":\"a\"}\n",
        )
        .unwrap();
        assert!(read_all(&paths).unwrap().is_empty());
    }

    #[test]
    fn import_runs_once_with_ids_that_do_not_depend_on_the_device() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(dir.path());
        let mut book = ProjectBook::default();
        let mut t = task(3, "資料");
        t.progress = 100;
        t.completed_at = Some(dt("2026-12-01T10:00"));
        book.tasks.push(t);
        assert!(import_once(&paths, "dev-a", &[("仕事".into(), &book)]).unwrap());
        assert!(!import_once(&paths, "dev-b", &[("仕事".into(), &book)]).unwrap());
        let all = read_all(&paths).unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].id, "import-仕事-3-2026-12-01T10:00:00");
    }

    #[test]
    fn a_done_entry_serializes_in_camel_case_without_nulls() {
        let mut t = task(3, "資料");
        t.due = NaiveDate::from_ymd_opt(2026, 12, 10);
        let e = done_entry(
            "a".into(),
            dt("2026-12-10T09:30"),
            "dev-a",
            "仕事",
            &t,
            false,
        );
        let json = serde_json::to_string(&e).unwrap();
        assert!(json.contains("\"onTime\":true"), "{json}");
        assert!(!json.contains("on_time"), "{json}");
        assert!(!json.contains("null"), "{json}");
        assert!(json.contains("\"op\":\"done\""), "{json}");
    }

    #[test]
    fn a_truncated_multibyte_last_line_keeps_the_earlier_lines() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(dir.path());
        let e = Entry::penalty(dt("2026-12-10T09:00"), "dev-a");
        append(&paths, "dev-a", &[e.clone()]).unwrap();
        let file = paths.activity_dir().join("dev-a.jsonl");
        let mut bytes = std::fs::read(&file).unwrap();
        bytes.extend_from_slice(b"{\"id\":\"z\",\"title\":\"");
        bytes.extend_from_slice(&"資".as_bytes()[..2]);
        std::fs::write(&file, bytes).unwrap();
        assert_eq!(read_all(&paths).unwrap(), vec![e]);
    }

    #[test]
    fn append_after_a_truncated_last_line_starts_a_new_line() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(dir.path());
        let first = Entry::penalty(dt("2026-12-10T09:00"), "dev-a");
        let second = Entry::penalty(dt("2026-12-11T09:00"), "dev-a");
        append(&paths, "dev-a", &[first.clone()]).unwrap();
        let file = paths.activity_dir().join("dev-a.jsonl");
        let mut bytes = std::fs::read(&file).unwrap();
        bytes.extend_from_slice(b"{\"id\":\"cut");
        std::fs::write(&file, bytes).unwrap();
        append(&paths, "dev-a", &[second.clone()]).unwrap();
        assert_eq!(read_all(&paths).unwrap(), vec![first, second]);
    }

    #[test]
    fn a_missing_folder_reads_as_empty() {
        let dir = tempfile::tempdir().unwrap();
        assert!(read_all(&Paths::new(dir.path())).unwrap().is_empty());
    }
}

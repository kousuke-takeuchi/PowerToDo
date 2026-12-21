//! The daily report's hand-written fields (spec 日報 §4): `_journal/<device>.jsonl`, one JSON
//! object per line and per day. Only the device writes its file. Every field carries its own
//! time in `at`; reading takes, per date and field, the newest value over all devices. A sync
//! conflict merges two copies by `id`, so a day can appear twice in one file; the next save
//! folds them into one line. Unreadable lines and unknown keys are kept.

use std::collections::BTreeMap;

use chrono::{DateTime, FixedOffset, NaiveDate};
use serde::Serialize;
use serde_json::{Map, Value};

use crate::error::{AppError, AppResult};
use crate::store::paths::Paths;

fn invalid(message: impl Into<String>) -> AppError {
    AppError::Invalid { message: message.into() }
}

pub const JOURNAL_DIR: &str = "_journal";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Field {
    Rating,
    Tags,
    Notes,
    Consult,
    Concerns,
    Learned,
    TomorrowNote,
}

impl Field {
    pub const ALL: [Field; 7] = [
        Field::Rating,
        Field::Tags,
        Field::Notes,
        Field::Consult,
        Field::Concerns,
        Field::Learned,
        Field::TomorrowNote,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Field::Rating => "rating",
            Field::Tags => "tags",
            Field::Notes => "notes",
            Field::Consult => "consult",
            Field::Concerns => "concerns",
            Field::Learned => "learned",
            Field::TomorrowNote => "tomorrowNote",
        }
    }

    fn from_key(k: &str) -> Option<Field> {
        Field::ALL.into_iter().find(|f| f.key() == k)
    }

    /// The value in its stored shape, or `None` when it has the wrong shape.
    fn tidy(self, v: &Value) -> Option<Value> {
        match self {
            Field::Rating => match v {
                Value::Null => Some(Value::Null),
                Value::Number(n) => n.as_u64().filter(|r| (1..=5).contains(r)).map(Value::from),
                _ => None,
            },
            Field::Tags | Field::Notes | Field::Consult | Field::Concerns => {
                let items = v.as_array()?;
                let mut out = Vec::new();
                for i in items {
                    let s = i.as_str()?.trim();
                    if !s.is_empty() {
                        out.push(Value::from(s));
                    }
                }
                Some(Value::Array(out))
            }
            Field::Learned | Field::TomorrowNote => Some(Value::from(v.as_str()?.trim())),
        }
    }

    fn is_empty(v: &Value) -> bool {
        match v {
            Value::Null => true,
            Value::Array(a) => a.is_empty(),
            Value::String(s) => s.is_empty(),
            _ => false,
        }
    }
}

/// The fields one save changes, already in their stored shape.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct JournalPatch(pub BTreeMap<Field, Value>);

impl JournalPatch {
    pub fn from_json(map: &Map<String, Value>) -> AppResult<JournalPatch> {
        let mut out = BTreeMap::new();
        for (k, v) in map {
            let field = Field::from_key(k)
                .ok_or_else(|| invalid(format!("日報に「{k}」という欄はありません")))?;
            let v = field
                .tidy(v)
                .ok_or_else(|| invalid(format!("日報の「{k}」の値が読めません")))?;
            out.insert(field, v);
        }
        Ok(JournalPatch(out))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JournalDay {
    pub date: NaiveDate,
    pub rating: Option<u8>,
    pub tags: Vec<String>,
    pub notes: Vec<String>,
    pub consult: Vec<String>,
    pub concerns: Vec<String>,
    pub learned: String,
    pub tomorrow_note: String,
}

impl JournalDay {
    pub fn is_written(&self) -> bool {
        self.rating.is_some()
            || !self.tags.is_empty()
            || !self.notes.is_empty()
            || !self.consult.is_empty()
            || !self.concerns.is_empty()
            || !self.learned.is_empty()
            || !self.tomorrow_note.is_empty()
    }

    fn set(&mut self, f: Field, v: &Value) {
        let list = |v: &Value| -> Vec<String> {
            v.as_array()
                .map(|a| a.iter().filter_map(|i| i.as_str().map(str::to_string)).collect())
                .unwrap_or_default()
        };
        match f {
            Field::Rating => self.rating = v.as_u64().and_then(|r| u8::try_from(r).ok()),
            Field::Tags => self.tags = list(v),
            Field::Notes => self.notes = list(v),
            Field::Consult => self.consult = list(v),
            Field::Concerns => self.concerns = list(v),
            Field::Learned => self.learned = v.as_str().unwrap_or_default().to_string(),
            Field::TomorrowNote => self.tomorrow_note = v.as_str().unwrap_or_default().to_string(),
        }
    }
}

/// One field's value with the time and device that wrote it.
#[derive(Debug, Clone)]
struct Stamped {
    at: DateTime<FixedOffset>,
    device: String,
    value: Value,
}

impl Stamped {
    fn newer_than(&self, other: &Stamped) -> bool {
        (self.at, &self.device) > (other.at, &other.device)
    }
}

type Fields = BTreeMap<Field, Stamped>;

/// The date and the stamped fields of one line; `None` for a line that is not a journal day.
fn parse_line(line: &[u8], fallback_device: &str) -> Option<(NaiveDate, Map<String, Value>, Fields)> {
    let obj: Map<String, Value> = serde_json::from_slice(line).ok()?;
    let date = NaiveDate::parse_from_str(obj.get("date")?.as_str()?, "%Y-%m-%d").ok()?;
    let device = obj
        .get("device")
        .and_then(Value::as_str)
        .unwrap_or(fallback_device)
        .to_string();
    let mut fields = Fields::new();
    if let Some(at) = obj.get("at").and_then(Value::as_object) {
        for f in Field::ALL {
            let (Some(t), Some(v)) = (at.get(f.key()).and_then(Value::as_str), obj.get(f.key())) else {
                continue;
            };
            let (Ok(t), Some(v)) = (DateTime::parse_from_rfc3339(t), f.tidy(v)) else {
                continue;
            };
            fields.insert(f, Stamped { at: t, device: device.clone(), value: v });
        }
    }
    Some((date, obj, fields))
}

fn fold(into: &mut Fields, from: Fields) {
    for (f, s) in from {
        match into.get(&f) {
            Some(cur) if !s.newer_than(cur) => {}
            _ => {
                into.insert(f, s);
            }
        }
    }
}

fn file_of(paths: &Paths, device: &str) -> std::path::PathBuf {
    paths.journal_dir().join(format!("{device}.jsonl"))
}

/// The line written for one day of this device: unknown keys of the newest old line, then the fields.
fn to_line(date: NaiveDate, device: &str, base: Map<String, Value>, fields: &Fields) -> String {
    let mut obj = base;
    // Keep what this save does not replace: stamps of unknown keys, and known fields that
    // could not be read or have no stamp.
    let mut at = match obj.remove("at") {
        Some(Value::Object(m)) => m,
        _ => Map::new(),
    };
    for f in Field::ALL {
        if let Some(s) = fields.get(&f) {
            obj.insert(f.key().to_string(), s.value.clone());
            at.insert(f.key().to_string(), Value::from(s.at.to_rfc3339()));
        }
    }
    let newest = fields.values().map(|s| s.at).max();
    obj.insert(
        "id".into(),
        Value::from(format!("{date}@{}", newest.map(|t| t.to_rfc3339()).unwrap_or_default())),
    );
    obj.insert("date".into(), Value::from(date.to_string()));
    obj.insert("device".into(), Value::from(device));
    obj.insert("at".into(), Value::Object(at));
    serde_json::to_string(&obj).expect("a JSON object always serializes") + "\n"
}

/// Applies `patch` to `date` in this device's file. Returns whether the file changed.
pub fn write_journal(
    paths: &Paths,
    device: &str,
    date: NaiveDate,
    patch: &JournalPatch,
    now: DateTime<FixedOffset>,
) -> AppResult<bool> {
    let path = file_of(paths, device);
    let old_bytes = match std::fs::read(&path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(e.into()),
    };
    let mut unreadable: Vec<String> = Vec::new();
    let mut days: BTreeMap<NaiveDate, (Map<String, Value>, Fields)> = BTreeMap::new();
    for line in old_bytes.split(|b| *b == b'\n') {
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        match parse_line(line, device) {
            Some((d, obj, fields)) => {
                let entry = days.entry(d).or_insert_with(|| (Map::new(), Fields::new()));
                entry.0 = obj; // unknown keys: the later line of a pair wins
                fold(&mut entry.1, fields);
            }
            None => unreadable.push(String::from_utf8_lossy(line).into_owned()),
        }
    }
    let had_duplicate = old_bytes
        .split(|b| *b == b'\n')
        .filter_map(|l| parse_line(l, device).map(|x| x.0))
        .filter(|d| *d == date)
        .count()
        > 1;
    // What readers see today, over every device: a value already shown needs no new stamp.
    let merged = read_all(paths)?.remove(&date).unwrap_or_default();
    let entry = days.entry(date).or_insert_with(|| (Map::new(), Fields::new()));
    let mut changed = had_duplicate;
    for (f, v) in &patch.0 {
        // A value already shown needs no new stamp; nor does an empty value for a field no device
        // has written (a stamp would beat another device's value that has not synced yet).
        if merged.get(f).map_or(Field::is_empty(v), |s| &s.value == v) {
            continue;
        }
        entry.1.insert(*f, Stamped { at: now, device: device.to_string(), value: v.clone() });
        changed = true;
    }
    if !changed {
        return Ok(false);
    }
    let mut text: String = unreadable.iter().map(|l| format!("{l}\n")).collect();
    for (d, (obj, fields)) in days {
        if fields.is_empty() {
            // Nothing this version understands: keep the line as it was written.
            text.push_str(&(serde_json::to_string(&obj).expect("a JSON object always serializes") + "\n"));
            continue;
        }
        text.push_str(&to_line(d, device, obj, &fields));
    }
    if text.as_bytes() == old_bytes.as_slice() {
        return Ok(false);
    }
    std::fs::create_dir_all(paths.journal_dir())?;
    let tmp = path.with_extension("jsonl.tmp");
    std::fs::write(&tmp, text.as_bytes())?;
    std::fs::rename(&tmp, &path)?;
    Ok(true)
}

/// Every device's fields per date, the newest per field.
fn read_all(paths: &Paths) -> AppResult<BTreeMap<NaiveDate, Fields>> {
    let dir = paths.journal_dir();
    let mut by_date: BTreeMap<NaiveDate, Fields> = BTreeMap::new();
    if !dir.is_dir() {
        return Ok(by_date);
    }
    for item in std::fs::read_dir(&dir)? {
        let path = item?.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let Some(stem) = name.strip_suffix(".jsonl") else {
            continue;
        };
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        for line in bytes.split(|b| *b == b'\n') {
            if let Some((d, _, fields)) = parse_line(line, stem) {
                fold(by_date.entry(d).or_default(), fields);
            }
        }
    }
    Ok(by_date)
}

/// Every device's days, merged field by field, sorted by date. Days with no field are left out.
pub fn read_journal(paths: &Paths) -> AppResult<Vec<JournalDay>> {
    let by_date = read_all(paths)?;
    Ok(by_date
        .into_iter()
        .map(|(date, fields)| {
            let mut day = JournalDay { date, ..JournalDay::default() };
            for (f, s) in &fields {
                if !Field::is_empty(&s.value) {
                    day.set(*f, &s.value);
                }
            }
            day
        })
        .filter(JournalDay::is_written)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn paths() -> (tempfile::TempDir, Paths) {
        let dir = tempfile::tempdir().unwrap();
        let p = Paths { data_dir: dir.path().to_path_buf() };
        (dir, p)
    }
    fn d(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }
    fn t(s: &str) -> DateTime<FixedOffset> {
        DateTime::parse_from_rfc3339(s).unwrap()
    }
    fn patch(v: serde_json::Value) -> JournalPatch {
        JournalPatch::from_json(v.as_object().unwrap()).unwrap()
    }
    fn day(p: &Paths, date: &str) -> JournalDay {
        read_journal(p).unwrap().into_iter().find(|x| x.date == d(date)).unwrap()
    }

    #[test]
    fn a_saved_field_is_read_back() {
        let (_g, p) = paths();
        let changed = write_journal(&p, "mac-1", d("2026-12-21"), &patch(json!({"rating": 4, "learned": "早く寝る"})), t("2026-12-21T22:00:00+09:00")).unwrap();
        assert!(changed);
        let x = day(&p, "2026-12-21");
        assert_eq!(x.rating, Some(4));
        assert_eq!(x.learned, "早く寝る");
        assert!(x.tags.is_empty());
        assert!(x.is_written());
    }

    /// 「+ 追加」 on an empty list sends `[]`: with no value on any device there is nothing to
    /// stamp, and a stamp would beat another device's list that has not synced yet.
    #[test]
    fn an_empty_value_for_a_field_never_written_is_not_stamped() {
        let (_g, p) = paths();
        let changed = write_journal(&p, "mac-1", d("2026-12-21"), &patch(json!({"notes": [], "learned": ""})), t("2026-12-21T22:00:00+09:00")).unwrap();
        assert!(!changed);
        assert!(!file_of(&p, "mac-1").exists());
        // The other device's list (written earlier, synced later) is not beaten.
        write_journal(&p, "mac-1", d("2026-12-21"), &patch(json!({"rating": 3, "notes": []})), t("2026-12-21T22:00:00+09:00")).unwrap();
        write_journal(&p, "iphone-1", d("2026-12-21"), &patch(json!({"notes": ["見積もり"]})), t("2026-12-21T21:00:00+09:00")).unwrap();
        assert_eq!(day(&p, "2026-12-21").notes, ["見積もり"]);
        // Emptying a list that has a value is still a change.
        write_journal(&p, "mac-1", d("2026-12-21"), &patch(json!({"notes": []})), t("2026-12-21T23:00:00+09:00")).unwrap();
        assert!(day(&p, "2026-12-21").notes.is_empty());
    }

    #[test]
    fn the_newest_field_wins_across_devices() {
        let (_g, p) = paths();
        write_journal(&p, "mac-1", d("2026-12-21"), &patch(json!({"rating": 3, "learned": "古い"})), t("2026-12-21T21:00:00+09:00")).unwrap();
        write_journal(&p, "iphone-1", d("2026-12-21"), &patch(json!({"learned": "新しい"})), t("2026-12-21T23:00:00+09:00")).unwrap();
        let x = day(&p, "2026-12-21");
        assert_eq!(x.learned, "新しい");
        assert_eq!(x.rating, Some(3), "a field only one device wrote is kept");
    }

    #[test]
    fn times_are_compared_as_instants() {
        let (_g, p) = paths();
        // 09:00 in Tokyo is 00:00 UTC; 01:30 UTC is later although its clock reads earlier.
        write_journal(&p, "mac-1", d("2026-12-21"), &patch(json!({"learned": "東京"})), t("2026-12-21T09:00:00+09:00")).unwrap();
        write_journal(&p, "iphone-1", d("2026-12-21"), &patch(json!({"learned": "ロンドン"})), t("2026-12-21T01:30:00+00:00")).unwrap();
        assert_eq!(day(&p, "2026-12-21").learned, "ロンドン");
    }

    #[test]
    fn the_same_instant_goes_to_the_greater_device_id() {
        let (_g, p) = paths();
        let at = t("2026-12-21T22:00:00+09:00");
        write_journal(&p, "b-dev", d("2026-12-21"), &patch(json!({"learned": "b"})), at).unwrap();
        write_journal(&p, "a-dev", d("2026-12-21"), &patch(json!({"learned": "a"})), at).unwrap();
        assert_eq!(day(&p, "2026-12-21").learned, "b");
    }

    #[test]
    fn an_empty_value_beats_an_older_one() {
        let (_g, p) = paths();
        write_journal(&p, "mac-1", d("2026-12-21"), &patch(json!({"concerns": ["納期"], "rating": 2})), t("2026-12-21T21:00:00+09:00")).unwrap();
        write_journal(&p, "iphone-1", d("2026-12-21"), &patch(json!({"concerns": [], "rating": null})), t("2026-12-21T22:00:00+09:00")).unwrap();
        let all = read_journal(&p).unwrap();
        assert!(all.iter().all(|x| x.date != d("2026-12-21")), "a day with every field empty is not listed");
    }

    #[test]
    fn saving_the_same_value_does_not_write() {
        let (_g, p) = paths();
        write_journal(&p, "mac-1", d("2026-12-21"), &patch(json!({"tags": ["疲れた"]})), t("2026-12-21T21:00:00+09:00")).unwrap();
        let file = p.journal_dir().join("mac-1.jsonl");
        let before = std::fs::read(&file).unwrap();
        let changed = write_journal(&p, "mac-1", d("2026-12-21"), &patch(json!({"tags": ["疲れた"]})), t("2026-12-21T22:00:00+09:00")).unwrap();
        assert!(!changed);
        assert_eq!(std::fs::read(&file).unwrap(), before);
    }

    #[test]
    fn the_own_file_keeps_one_line_per_day_unreadable_lines_and_unknown_keys() {
        let (_g, p) = paths();
        std::fs::create_dir_all(p.journal_dir()).unwrap();
        let file = p.journal_dir().join("mac-1.jsonl");
        std::fs::write(&file, "not json\n{\"date\":\"2026-12-20\",\"device\":\"mac-1\",\"learned\":\"x\",\"zzz\":1,\"at\":{\"learned\":\"2026-12-20T20:00:00+09:00\"}}\n").unwrap();
        write_journal(&p, "mac-1", d("2026-12-20"), &patch(json!({"rating": 5})), t("2026-12-20T21:00:00+09:00")).unwrap();
        write_journal(&p, "mac-1", d("2026-12-21"), &patch(json!({"rating": 4})), t("2026-12-21T21:00:00+09:00")).unwrap();
        write_journal(&p, "mac-1", d("2026-12-21"), &patch(json!({"rating": 3})), t("2026-12-21T22:00:00+09:00")).unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("not json\n"));
        assert!(text.contains("\"zzz\":1"));
        assert_eq!(text.lines().filter(|l| l.contains("\"2026-12-21\"")).count(), 1);
        let x = day(&p, "2026-12-20");
        assert_eq!((x.rating, x.learned.as_str()), (Some(5), "x"));
        assert_eq!(day(&p, "2026-12-21").rating, Some(3));
    }

    #[test]
    fn two_lines_of_one_day_in_the_own_file_merge_on_save() {
        let (_g, p) = paths();
        std::fs::create_dir_all(p.journal_dir()).unwrap();
        let file = p.journal_dir().join("mac-1.jsonl");
        // What a sync conflict leaves: both copies' lines, merged by id.
        std::fs::write(&file, concat!(
            "{\"id\":\"2026-12-21@a\",\"date\":\"2026-12-21\",\"device\":\"mac-1\",\"learned\":\"A\",\"at\":{\"learned\":\"2026-12-21T20:00:00+09:00\"}}\n",
            "{\"id\":\"2026-12-21@b\",\"date\":\"2026-12-21\",\"device\":\"mac-1\",\"notes\":[\"B\"],\"at\":{\"notes\":\"2026-12-21T20:30:00+09:00\"}}\n",
        )).unwrap();
        write_journal(&p, "mac-1", d("2026-12-21"), &patch(json!({"rating": 4})), t("2026-12-21T21:00:00+09:00")).unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert_eq!(text.lines().count(), 1);
        let x = day(&p, "2026-12-21");
        assert_eq!((x.learned.as_str(), x.notes.clone(), x.rating), ("A", vec!["B".to_string()], Some(4)));
    }

    #[test]
    fn a_patch_is_checked_and_tidied() {
        assert!(JournalPatch::from_json(json!({"rating": 6}).as_object().unwrap()).is_err());
        assert!(JournalPatch::from_json(json!({"mood": 1}).as_object().unwrap()).is_err());
        assert!(JournalPatch::from_json(json!({"notes": "x"}).as_object().unwrap()).is_err());
        let p = patch(json!({"notes": ["  a  ", "", " "], "learned": "  b \n"}));
        assert_eq!(p.0[&Field::Notes], json!(["a"]));
        assert_eq!(p.0[&Field::Learned], json!("b"));
    }

    #[test]
    fn reverting_to_an_older_value_after_another_device_wins_is_saved() {
        let (_g, p) = paths();
        write_journal(&p, "mac-1", d("2026-12-21"), &patch(json!({"learned": "x"})), t("2026-12-21T20:00:00+09:00")).unwrap();
        write_journal(&p, "iphone-1", d("2026-12-21"), &patch(json!({"learned": "y"})), t("2026-12-21T21:00:00+09:00")).unwrap();
        assert_eq!(day(&p, "2026-12-21").learned, "y");
        let changed = write_journal(&p, "mac-1", d("2026-12-21"), &patch(json!({"learned": "x"})), t("2026-12-21T22:00:00+09:00")).unwrap();
        assert!(changed);
        assert_eq!(day(&p, "2026-12-21").learned, "x");
    }

    fn seed(p: &Paths, text: &str) -> std::path::PathBuf {
        std::fs::create_dir_all(p.journal_dir()).unwrap();
        let file = p.journal_dir().join("mac-1.jsonl");
        std::fs::write(&file, text).unwrap();
        file
    }

    #[test]
    fn rewrite_keeps_the_stamps_of_unknown_keys() {
        let (_g, p) = paths();
        let file = seed(&p, "{\"date\":\"2026-12-20\",\"device\":\"mac-1\",\"learned\":\"x\",\"zzz\":1,\"at\":{\"learned\":\"2026-12-20T20:00:00+09:00\",\"zzz\":\"2026-12-20T20:05:00+09:00\"}}\n");
        write_journal(&p, "mac-1", d("2026-12-20"), &patch(json!({"rating": 5})), t("2026-12-20T21:00:00+09:00")).unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("\"zzz\":\"2026-12-20T20:05:00+09:00\""), "{text}");
    }

    #[test]
    fn rewrite_keeps_a_line_with_only_unknown_fields() {
        let (_g, p) = paths();
        let file = seed(&p, "{\"date\":\"2026-12-20\",\"device\":\"mac-1\",\"mood\":3,\"at\":{\"mood\":\"2026-12-20T20:00:00+09:00\"}}\n");
        write_journal(&p, "mac-1", d("2026-12-21"), &patch(json!({"rating": 4})), t("2026-12-21T21:00:00+09:00")).unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("\"mood\":3"), "{text}");
        assert!(text.contains("\"mood\":\"2026-12-20T20:00:00+09:00\""), "{text}");
    }

    #[test]
    fn rewrite_keeps_known_fields_that_are_unreadable_or_unstamped() {
        let (_g, p) = paths();
        let file = seed(&p, "{\"date\":\"2026-12-20\",\"device\":\"mac-1\",\"rating\":9,\"tags\":[\"a\"],\"learned\":\"x\",\"at\":{\"rating\":\"2026-12-20T20:00:00+09:00\",\"learned\":\"2026-12-20T20:00:00+09:00\"}}\n");
        write_journal(&p, "mac-1", d("2026-12-20"), &patch(json!({"notes": ["n"]})), t("2026-12-20T21:00:00+09:00")).unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("\"rating\":9"), "{text}");
        assert!(text.contains("\"rating\":\"2026-12-20T20:00:00+09:00\""), "{text}");
        assert!(text.contains("\"tags\":[\"a\"]"), "{text}");
        // A save that replaces the field wins over the kept value.
        write_journal(&p, "mac-1", d("2026-12-20"), &patch(json!({"rating": 2})), t("2026-12-20T22:00:00+09:00")).unwrap();
        assert!(std::fs::read_to_string(&file).unwrap().contains("\"rating\":2"));
    }

    #[cfg(unix)]
    #[test]
    fn an_unreadable_own_file_is_an_error_and_is_not_overwritten() {
        use std::os::unix::fs::PermissionsExt;
        let (_g, p) = paths();
        let file = seed(&p, "{\"date\":\"2026-12-20\",\"device\":\"mac-1\",\"learned\":\"x\",\"at\":{\"learned\":\"2026-12-20T20:00:00+09:00\"}}\n");
        let before = std::fs::read(&file).unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o000)).unwrap();
        let r = write_journal(&p, "mac-1", d("2026-12-21"), &patch(json!({"rating": 4})), t("2026-12-21T21:00:00+09:00"));
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(r.is_err());
        assert_eq!(std::fs::read(&file).unwrap(), before);
    }
}

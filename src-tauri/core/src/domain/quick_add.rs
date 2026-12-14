use chrono::{NaiveDate, NaiveTime};
use serde::Serialize;

use super::dates::{next_weekday_after, parse_bare_weekday, parse_date_word, parse_time_word, resolve};
use super::model::{Priority, serde_time};
use super::recurrence_words::parse_recurrence;

/// A recognised token. Offsets are `char` indices into the original text (not bytes).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub kind: TokenKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TokenKind {
    Date,
    Time,
    Recurrence,
    Priority,
    Weight,
    Estimate,
    Project,
    Label,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickAddResult {
    pub title: String,
    pub due: Option<NaiveDate>,
    #[serde(with = "serde_time::option")]
    pub due_time: Option<NaiveTime>,
    /// Recurrence from words like 毎週火曜 / every 2 weeks. Does not set `due`; the caller
    /// decides the first due date.
    pub rrule: Option<String>,
    pub priority: Option<Priority>,
    /// Weight 1..=5 from `w1`-`w5`.
    pub weight: Option<u8>,
    /// Estimate in minutes from `~30m` / `for 1h30m`.
    pub estimate_minutes: Option<u32>,
    pub project: Option<String>,
    pub labels: Vec<String>,
    pub spans: Vec<Span>,
}

/// One whitespace-separated word of the input. Offsets are `char` indices.
struct Token {
    start: usize,
    end: usize,
    text: String,
    /// `#"..."` with both quotes present.
    quoted: bool,
}

fn tokenize(text: &str) -> Vec<Token> {
    let chars: Vec<char> = text.chars().collect();
    let n = chars.len();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < n {
        if chars[i].is_whitespace() {
            i += 1;
            continue;
        }
        let start = i;
        if chars[i] == '#'
            && i + 1 < n
            && chars[i + 1] == '"'
            && let Some(rel) = chars[i + 2..].iter().position(|&c| c == '"')
        {
            let end = i + 2 + rel + 1;
            tokens.push(Token {
                start,
                end,
                text: chars[start..end].iter().collect(),
                quoted: true,
            });
            i = end;
            continue;
        }
        while i < n && !chars[i].is_whitespace() {
            i += 1;
        }
        tokens.push(Token {
            start,
            end: i,
            text: chars[start..i].iter().collect(),
            quoted: false,
        });
    }
    tokens
}

fn parse_priority(word: &str) -> Option<Priority> {
    let mut chars = word.chars();
    let (p, digit, rest) = (chars.next()?, chars.next()?, chars.next());
    if !p.eq_ignore_ascii_case(&'p') || rest.is_some() {
        return None;
    }
    let n = digit.to_digit(10).filter(|_| digit.is_ascii_digit())?;
    Priority::try_from(n as u8).ok()
}

fn parse_weight(word: &str) -> Option<u8> {
    let mut chars = word.chars();
    let (w, digit, rest) = (chars.next()?, chars.next()?, chars.next());
    if !w.eq_ignore_ascii_case(&'w') || rest.is_some() {
        return None;
    }
    matches!(digit, '1'..='5').then(|| digit as u8 - b'0')
}

/// `<h>h`, `<m>m` or `<h>h<m>m` (ASCII digits, any case) as minutes, 1..=1440.
pub fn parse_duration(s: &str) -> Option<u32> {
    let s = s.to_ascii_lowercase();
    let (hours, rest) = match s.split_once('h') {
        Some((h, rest)) => (Some(h), rest),
        None => (None, s.as_str()),
    };
    let minutes = if rest.is_empty() {
        None
    } else {
        Some(rest.strip_suffix('m')?)
    };
    if hours.is_none() && minutes.is_none() {
        return None;
    }
    let num = |d: &str| -> Option<u32> {
        if d.is_empty() || d.len() > 5 || !d.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        d.parse().ok()
    };
    let h = match hours {
        Some(h) => num(h)?,
        None => 0,
    };
    let m = match minutes {
        Some(m) => num(m)?,
        None => 0,
    };
    let total = h * 60 + m;
    (1..=1440).contains(&total).then_some(total)
}

/// A date at `tokens[i]` (or the two-word English form `next <day|week>`).
/// Returns the resolved date and how many tokens it used.
fn date_at(tokens: &[Token], i: usize, today: NaiveDate) -> Option<(NaiveDate, usize)> {
    let tok = &tokens[i];
    if tok.text.eq_ignore_ascii_case("next")
        && let Some(next) = tokens.get(i + 1)
        && let Some(rel) = parse_date_word(&format!("{} {}", tok.text, next.text))
    {
        return resolve(rel, today).map(|date| (date, 2));
    }
    let rel = parse_date_word(&tok.text)?;
    resolve(rel, today).map(|date| (date, 1))
}

/// A recurrence phrase starting at `tokens[i]`: its RRULE and how many tokens it used.
fn recurrence_at(tokens: &[Token], i: usize) -> Option<(String, usize)> {
    let words: Vec<&str> = tokens[i..].iter().map(|t| t.text.as_str()).collect();
    parse_recurrence(&words)
}

/// The date, time and recurrence of a text made only of those words (the date field of the date
/// picker). `None` when any word is something else, or when nothing was recognised. Reads the
/// words the way [`parse`] does (plus a bare weekday, the next such day); like there, a recurrence leaves `due` empty and a time must
/// follow a date or a recurrence.
#[derive(Debug, Clone, PartialEq)]
pub struct Schedule {
    pub due: Option<NaiveDate>,
    pub time: Option<NaiveTime>,
    pub rrule: Option<String>,
}

pub fn parse_schedule(text: &str, today: NaiveDate) -> Option<Schedule> {
    let tokens = tokenize(text);
    let mut out = Schedule {
        due: None,
        time: None,
        rrule: None,
    };
    let mut after_date = false;
    let mut i = 0;
    while i < tokens.len() {
        let was_after_date = std::mem::replace(&mut after_date, false);
        if let Some((rrule, used)) = recurrence_at(&tokens, i) {
            out.rrule = Some(rrule);
            after_date = true;
            i += used;
        } else if let Some((date, used)) = date_at(&tokens, i, today) {
            out.due = Some(date);
            // A new date replaces the earlier date together with its time.
            out.time = None;
            after_date = true;
            i += used;
        } else if let Some(day) = parse_bare_weekday(&tokens[i].text) {
            out.due = Some(next_weekday_after(day, today));
            out.time = None;
            after_date = true;
            i += 1;
        } else if was_after_date && let Some(time) = parse_time_word(&tokens[i].text) {
            out.time = Some(time);
            i += 1;
        } else {
            return None;
        }
    }
    (out.due.is_some() || out.rrule.is_some()).then_some(out)
}

pub fn parse(
    text: &str,
    today: NaiveDate,
    known_projects: &[String],
    _known_labels: &[String],
) -> QuickAddResult {
    let tokens = tokenize(text);
    let mut result = QuickAddResult {
        title: String::new(),
        due: None,
        due_time: None,
        rrule: None,
        priority: None,
        weight: None,
        estimate_minutes: None,
        project: None,
        labels: Vec::new(),
        spans: Vec::new(),
    };
    let mut title_words: Vec<&str> = Vec::new();
    // True when the previous token was an accepted date or recurrence, so a time word may
    // follow.
    let mut after_date = false;
    let mut i = 0;
    while i < tokens.len() {
        let tok = &tokens[i];
        let span = |end: usize, kind| Span {
            start: tok.start,
            end,
            kind,
        };
        let was_after_date = std::mem::replace(&mut after_date, false);

        if tok.text.starts_with('#') {
            let name: &str = if tok.quoted {
                &tok.text[2..tok.text.len() - 1]
            } else {
                &tok.text[1..]
            };
            if !name.is_empty() && known_projects.iter().any(|p| p == name) {
                result.project = Some(name.to_string());
                result.spans.push(span(tok.end, TokenKind::Project));
            } else {
                title_words.push(&tok.text);
            }
        } else if let Some(name) = tok.text.strip_prefix('@').filter(|n| !n.is_empty()) {
            if !result.labels.iter().any(|l| l == name) {
                result.labels.push(name.to_string());
            }
            result.spans.push(span(tok.end, TokenKind::Label));
        } else if let Some((rrule, used)) = recurrence_at(&tokens, i) {
            let last = &tokens[i + used - 1];
            result.rrule = Some(rrule);
            result.spans.push(span(last.end, TokenKind::Recurrence));
            // A time may follow (ゴミ出し 毎週火曜 8:00).
            after_date = true;
            i += used;
            continue;
        } else if let Some(w) = parse_weight(&tok.text) {
            result.weight = Some(w);
            result.spans.push(span(tok.end, TokenKind::Weight));
        } else if let Some(m) = tok.text.strip_prefix('~').and_then(parse_duration) {
            result.estimate_minutes = Some(m);
            result.spans.push(span(tok.end, TokenKind::Estimate));
        } else if tok.text.eq_ignore_ascii_case("for")
            && let Some(next) = tokens.get(i + 1)
            && let Some(m) = parse_duration(&next.text)
        {
            result.estimate_minutes = Some(m);
            result.spans.push(span(next.end, TokenKind::Estimate));
            i += 2;
            continue;
        } else if let Some(p) = parse_priority(&tok.text) {
            result.priority = Some(p);
            result.spans.push(span(tok.end, TokenKind::Priority));
        } else if let Some((date, used)) = date_at(&tokens, i, today) {
            let last = &tokens[i + used - 1];
            result.due = Some(date);
            // A new date replaces the earlier date together with its time.
            result.due_time = None;
            result.spans.push(span(last.end, TokenKind::Date));
            after_date = true;
            i += used;
            continue;
        } else if was_after_date && let Some(time) = parse_time_word(&tok.text) {
            result.due_time = Some(time);
            result.spans.push(span(tok.end, TokenKind::Time));
        } else {
            title_words.push(&tok.text);
        }
        i += 1;
    }

    let title = title_words.join(" ");
    result.title = if title.is_empty() {
        text.trim().to_string()
    } else {
        title
    };
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    fn t(h: u32, m: u32) -> NaiveTime {
        NaiveTime::from_hms_opt(h, m, 0).unwrap()
    }

    fn sp(start: usize, end: usize, kind: TokenKind) -> Span {
        Span { start, end, kind }
    }

    fn strs(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    /// 2026-10-13 is a Tuesday.
    fn case(text: &str, today: &str, projects: &[&str], labels: &[&str]) -> QuickAddResult {
        parse(text, d(today), &strs(projects), &strs(labels))
    }

    fn run(text: &str) -> QuickAddResult {
        case(text, "2026-10-13", &["買い物", "家 の こと", "Work"], &[])
    }

    #[test]
    fn schedule_reads_only_date_time_and_recurrence_words() {
        let sch = |text: &str| parse_schedule(text, d("2026-10-13"));
        let s = sch("金曜 15:00").unwrap();
        assert_eq!((s.due, s.time, s.rrule), (Some(d("2026-10-16")), Some(t(15, 0)), None));
        let s = sch("毎週水曜 10:00").unwrap();
        assert_eq!(s.due, None);
        assert_eq!(s.time, Some(t(10, 0)));
        assert_eq!(s.rrule.as_deref(), Some("FREQ=WEEKLY;BYDAY=WE"));
        assert_eq!(
            sch("毎月 1 日").unwrap().rrule.as_deref(),
            Some("FREQ=MONTHLY;BYMONTHDAY=1")
        );
        assert_eq!(sch("next week").unwrap().due, Some(d("2026-10-19")));
        // Anything else, a lone time, or nothing: no result.
        assert_eq!(sch("買い物 明日"), None);
        assert_eq!(sch("15:00"), None);
        assert_eq!(sch("明日 p1"), None);
        assert_eq!(sch("  "), None);
        assert_eq!(sch("明日 会議 15:00"), None);
    }

    #[test]
    fn full_example_with_four_spans() {
        let r = run("買い物 明日 p1 #買い物 @急ぎ");
        assert_eq!(r.title, "買い物");
        assert_eq!(r.due, Some(d("2026-10-14")));
        assert_eq!(r.due_time, None);
        assert_eq!(r.priority, Some(Priority(1)));
        assert_eq!(r.project.as_deref(), Some("買い物"));
        assert_eq!(r.labels, strs(&["急ぎ"]));
        assert_eq!(
            r.spans,
            vec![
                sp(4, 6, TokenKind::Date),
                sp(7, 9, TokenKind::Priority),
                sp(10, 14, TokenKind::Project),
                sp(15, 18, TokenKind::Label),
            ]
        );
    }

    #[test]
    fn japanese_weekday_with_time() {
        let r = run("牛乳と卵を買う 来週月曜 15:00");
        assert_eq!(r.title, "牛乳と卵を買う");
        assert_eq!(r.due, Some(d("2026-10-19")));
        assert_eq!(r.due_time, Some(t(15, 0)));
        assert_eq!(
            r.spans,
            vec![sp(8, 12, TokenKind::Date), sp(13, 18, TokenKind::Time)]
        );
    }

    #[test]
    fn english_with_pm_and_priority() {
        let r = run("report tomorrow 3pm p2");
        assert_eq!(r.title, "report");
        assert_eq!(r.due, Some(d("2026-10-14")));
        assert_eq!(r.due_time, Some(t(15, 0)));
        assert_eq!(r.priority, Some(Priority(2)));
    }

    #[test]
    fn unknown_project_stays_in_title() {
        let r = run("#存在しない タスク");
        assert_eq!(r.project, None);
        assert_eq!(r.title, "#存在しない タスク");
        assert!(r.spans.is_empty());
    }

    #[test]
    fn later_priority_wins() {
        let r = run("p1 p3 タスク");
        assert_eq!(r.priority, Some(Priority(3)));
        assert_eq!(r.title, "タスク");
        assert_eq!(r.spans.len(), 2);
    }

    #[test]
    fn labels_in_order() {
        let r = run("@a @b x");
        assert_eq!(r.labels, strs(&["a", "b"]));
        assert_eq!(r.title, "x");
    }

    #[test]
    fn blank_input_is_empty_everything() {
        let r = run("   ");
        assert_eq!(r.title, "");
        assert_eq!(r.due, None);
        assert_eq!(r.due_time, None);
        assert_eq!(r.priority, None);
        assert_eq!(r.project, None);
        assert!(r.labels.is_empty());
        assert!(r.spans.is_empty());
    }

    #[test]
    fn all_tokens_title_falls_back_to_input() {
        let r = run("明日");
        assert_eq!(r.title, "明日");
        assert_eq!(r.due, Some(d("2026-10-14")));
        assert_eq!(r.spans, vec![sp(0, 2, TokenKind::Date)]);
    }

    #[test]
    fn all_tokens_fallback_is_trimmed_original() {
        let r = run("  明日   p1  ");
        assert_eq!(r.title, "明日   p1");
        assert_eq!(r.priority, Some(Priority(1)));
    }

    #[test]
    fn japanese_time_with_minutes() {
        let r = run("10/20 15時30分 歯医者");
        assert_eq!(r.title, "歯医者");
        assert_eq!(r.due, Some(d("2026-10-20")));
        assert_eq!(r.due_time, Some(t(15, 30)));
    }

    #[test]
    fn quoted_project_with_spaces() {
        let r = run("#\"家 の こと\" 掃除");
        assert_eq!(r.project.as_deref(), Some("家 の こと"));
        assert_eq!(r.title, "掃除");
        assert_eq!(r.spans, vec![sp(0, 9, TokenKind::Project)]);
    }

    #[test]
    fn unknown_quoted_project_stays_in_title() {
        let r = run("#\"ない 名前\" 掃除");
        assert_eq!(r.project, None);
        assert_eq!(r.title, "#\"ない 名前\" 掃除");
    }

    #[test]
    fn unterminated_quote_is_plain_word() {
        let r = run("#\"unterminated 家 掃除");
        assert_eq!(r.project, None);
        assert_eq!(r.title, "#\"unterminated 家 掃除");
        assert!(r.spans.is_empty());
    }

    #[test]
    fn lone_time_stays_in_title() {
        let r = run("会議 15:00");
        assert_eq!(r.due, None);
        assert_eq!(r.due_time, None);
        assert_eq!(r.title, "会議 15:00");
        assert!(r.spans.is_empty());
    }

    #[test]
    fn time_not_adjacent_to_date_stays_in_title() {
        let r = run("明日 会議 15:00");
        assert_eq!(r.due, Some(d("2026-10-14")));
        assert_eq!(r.due_time, None);
        assert_eq!(r.title, "会議 15:00");
    }

    #[test]
    fn duplicate_label_is_deduped() {
        let r = run("@a @a x @a");
        assert_eq!(r.labels, strs(&["a"]));
        assert_eq!(r.title, "x");
        assert_eq!(r.spans.len(), 3);
    }

    #[test]
    fn feb_29_in_non_leap_year_stays_in_title() {
        let r = case("2/29 飲み会", "2027-02-10", &[], &[]);
        assert_eq!(r.due, None);
        assert_eq!(r.title, "2/29 飲み会");
        assert!(r.spans.is_empty());
    }

    #[test]
    fn feb_29_in_leap_year_resolves() {
        let r = case("2/29 飲み会", "2028-02-10", &[], &[]);
        assert_eq!(r.due, Some(d("2028-02-29")));
        assert_eq!(r.title, "飲み会");
    }

    #[test]
    fn extra_and_edge_whitespace_collapses() {
        let r = run("  買い物    明日   p1  ");
        assert_eq!(r.title, "買い物");
        assert_eq!(
            r.spans,
            vec![sp(9, 11, TokenKind::Date), sp(14, 16, TokenKind::Priority)]
        );
    }

    #[test]
    fn full_width_space_separates() {
        let r = run("買い物　明日　p1");
        assert_eq!(r.title, "買い物");
        assert_eq!(r.due, Some(d("2026-10-14")));
        assert_eq!(r.priority, Some(Priority(1)));
        assert_eq!(
            r.spans,
            vec![sp(4, 6, TokenKind::Date), sp(7, 9, TokenKind::Priority)]
        );
    }

    #[test]
    fn priority_is_case_insensitive_and_bounded() {
        let r = run("P2 x");
        assert_eq!(r.priority, Some(Priority(2)));
        let r = run("P5 x");
        assert_eq!(r.priority, None);
        assert_eq!(r.title, "P5 x");
        let r = run("p0 x");
        assert_eq!(r.priority, None);
    }

    #[test]
    fn later_date_wins_and_drops_earlier_time() {
        let r = run("x 明日 10:00 来週月曜");
        assert_eq!(r.due, Some(d("2026-10-19")));
        assert_eq!(r.due_time, None);
        assert_eq!(r.title, "x");
        assert_eq!(r.spans.len(), 3);
    }

    #[test]
    fn later_project_wins() {
        let r = run("#買い物 #Work x");
        assert_eq!(r.project.as_deref(), Some("Work"));
        assert_eq!(r.title, "x");
    }

    #[test]
    fn unknown_label_is_still_a_label() {
        let r = case("x @新しい", "2026-10-13", &[], &["急ぎ"]);
        assert_eq!(r.labels, strs(&["新しい"]));
    }

    #[test]
    fn bare_hash_and_at_stay_in_title() {
        let r = run("# @ x");
        assert_eq!(r.title, "# @ x");
        assert!(r.spans.is_empty());
    }

    #[test]
    fn english_next_weekday_spans_two_tokens() {
        let r = run("call next mon 9:30");
        assert_eq!(r.title, "call");
        assert_eq!(r.due, Some(d("2026-10-19")));
        assert_eq!(r.due_time, Some(t(9, 30)));
        assert_eq!(
            r.spans,
            vec![sp(5, 13, TokenKind::Date), sp(14, 18, TokenKind::Time)]
        );
    }

    #[test]
    fn mixed_japanese_english_and_iso_date() {
        let r = run("deploy 2026-12-01 午後3時 p1 @ops #Work");
        assert_eq!(r.title, "deploy");
        assert_eq!(r.due, Some(d("2026-12-01")));
        assert_eq!(r.due_time, Some(t(15, 0)));
        assert_eq!(r.project.as_deref(), Some("Work"));
        assert_eq!(r.labels, strs(&["ops"]));
    }

    #[test]
    fn span_offsets_are_chars_not_bytes() {
        // 明日 is 2 chars (6 bytes); the label starts after "歯医者 明日 ".
        let r = run("歯医者 明日 @通院");
        assert_eq!(
            r.spans,
            vec![sp(4, 6, TokenKind::Date), sp(7, 10, TokenKind::Label)]
        );
    }

    #[test]
    fn quoted_project_span_after_fullwidth_space() {
        let r = run("掃除　#\"家 の こと\"");
        assert_eq!(r.title, "掃除");
        assert_eq!(r.spans, vec![sp(3, 12, TokenKind::Project)]);
    }

    #[test]
    fn serializes_camel_case() {
        let r = run("x 明日 15:00");
        let v = serde_json::to_value(&r).unwrap();
        assert_eq!(v["due"], "2026-10-14");
        assert_eq!(v["dueTime"], "15:00");
        assert_eq!(v["spans"][0]["kind"], "date");
        let none = serde_json::to_value(run("x")).unwrap();
        assert!(none["dueTime"].is_null());
    }

    #[test]
    fn recurrence_words_are_parsed_and_removed_from_the_title() {
        let r = run("ゴミ出し 毎週火曜 8:00");
        assert_eq!(r.title, "ゴミ出し");
        assert_eq!(r.rrule.as_deref(), Some("FREQ=WEEKLY;BYDAY=TU"));
        // Parsing leaves `due` empty; the caller fills in the first occurrence.
        assert_eq!(r.due, None);
        // A time word right after the recurrence is read as the due time.
        assert_eq!(r.due_time, Some(t(8, 0)));
        assert!(r.spans.iter().any(|s| s.kind == TokenKind::Recurrence));
        let r = run("report every 2 weeks p1");
        assert_eq!(r.title, "report");
        assert_eq!(r.rrule.as_deref(), Some("FREQ=WEEKLY;INTERVAL=2"));
        assert_eq!(r.priority, Some(Priority(1)));
    }

    #[test]
    fn project_and_label_tokens_are_never_recurrence() {
        let r = run("#every @every x");
        assert_eq!(r.rrule, None);
        assert_eq!(r.labels, strs(&["every"]));
    }

    #[test]
    fn weight_word() {
        let r = run("資料 w3");
        assert_eq!((r.title.as_str(), r.weight), ("資料", Some(3)));
        assert_eq!(r.spans, vec![sp(3, 5, TokenKind::Weight)]);
        assert_eq!(run("W5 x").weight, Some(5));
        assert_eq!(run("w6 x").weight, None);
        assert_eq!(run("w0 x").title, "w0 x");
    }

    #[test]
    fn estimate_words() {
        assert_eq!(run("x ~30m").estimate_minutes, Some(30));
        assert_eq!(run("x ~1h30m").estimate_minutes, Some(90));
        assert_eq!(run("x for 1h15m").estimate_minutes, Some(75));
        let r = run("x for 10m");
        assert_eq!(r.title, "x");
        assert_eq!(r.spans, vec![sp(2, 9, TokenKind::Estimate)]);
        // "for" without a duration stays in the title
        assert_eq!(run("for you").title, "for you");
        // over 24 h is not an estimate
        assert_eq!(run("x ~25h").estimate_minutes, None);
    }

    #[test]
    fn parse_duration_forms() {
        assert_eq!(parse_duration("90"), None); // bare numbers need a unit in quick add
        assert_eq!(parse_duration("90m"), Some(90));
        assert_eq!(parse_duration("2h"), Some(120));
        assert_eq!(parse_duration("1h5m"), Some(65));
        assert_eq!(parse_duration("0m"), None);
        assert_eq!(parse_duration("1440m"), Some(1440));
        assert_eq!(parse_duration("1441m"), None);
    }

    #[test]
    fn later_weight_and_estimate_win() {
        assert_eq!(run("x w2 w4").weight, Some(4));
        assert_eq!(run("x ~10m for 1h").estimate_minutes, Some(60));
    }

    #[test]
    fn estimate_after_a_date_keeps_the_date() {
        let r = run("会議 明日 for 30m");
        assert_eq!(r.title, "会議");
        assert_eq!(r.due, Some(d("2026-10-14")));
        assert_eq!(r.estimate_minutes, Some(30));
    }
}

# Project calendar tab Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A project (or one section of it) gets a 「カレンダー」 view: a month grid with its tasks (due day, or a bar from start to due) and the Google Calendar events of the project, a list of the chosen day, task drag to move dates on desktop, and a grid with dots plus the day list on iPhone.

**Architecture:** All date logic is pure `.ts` (`src/app/calendarTab.ts`, tested with `node --test`): which items go on the grid, the month range, the day list, and the `TaskPatch` of a drag. FullCalendar 7 (`@fullcalendar/react`, MIT) only draws the grid and reports clicks and drags (`src/components/MonthCalendar.tsx`). The screens (`CalendarPane` on desktop, `MobileCalendar` on iPhone) are presentational and controlled by `Main.tsx` / `MobileMain.tsx`, which fetch the visible month's events through the existing `calendar_events` command. The Rust cache of fetched events becomes keyed by range so the 91-day list fetch and the month fetch do not overwrite each other.

**Tech Stack:** React 19 + TypeScript, `@fullcalendar/react` 7.1.5 + `temporal-polyfill` 1.0.8 (both MIT), Rust (Tauri 2), `node --test`, Storybook 10.

**Spec:** `docs/superpowers/specs/2026-11-29-calendar-tab-design.md` (approved 2026-11-30: FullCalendar 7, drag with move and both-end resize on desktop, everything else as written).

## Global Constraints

- Use only package versions published at least two weeks before install: `npm install --before=2026-11-16`. Pin exactly: `@fullcalendar/react@7.1.5`, `temporal-polyfill@1.0.8`. Do NOT install `@fullcalendar/core`, `@fullcalendar/daygrid` or `@fullcalendar/interaction` directly (v7 README: plugins come from `@fullcalendar/react/daygrid` and `@fullcalendar/react/interaction`; `@fullcalendar/core@7.1.5` arrives as a dependency).
- No FullCalendar Premium features (timeline, resource).
- No new data files. Tasks keep using the xlsx H (開始) and I (終了) columns through the existing `updateTask` with `start` / `due`. The store recomputes `days` itself.
- Events are display only; nothing writes to Google Calendar.
- iPhone has no drag. Archived projects get no calendar (same as documents).
- 「予定を出す」 is on every time the calendar opens; it is not remembered.
- User-visible text is Japanese; identifiers, comments and commit messages are English Conventional Commits. No `Co-Authored-By` or any other AI trailer in commits.
- Pure screen logic goes in `.ts` without React or DOM, tested with `npm run test:web`.
- Every behaviour change updates docs in the same commit (`docs/03-desktop.md`, `docs/04-iphone.md`, `docs/internal/data-model.md`, `design/storyboard.md`).
- Example names in tests and docs are invented (仕事, 買い物, 在庫アプリ); no real user data.
- `docs/superpowers/` specs and plans are not rewritten later.

## Review Focus

1. A task with start after due (a broken row from Excel) must show on its due day only, must not be resizable, and dragging it moves its due only (start untouched). Tests in Task 2 (`calendarItems`, `moveTask`).
2. A multi-day all-day event arrives from Rust as one row per day with the same `id` and the same `endDate`; the grid must show ONE bar, not one block per day, also when the event started before the visible range. Test in Task 2.
3. Switching between the list (91 days from today) and a past month within five minutes must show that month's events, not the other range's cache (and not an empty month). Test in Task 1 (cache keyed by range).
4. A task dragged across a month edge or onto a day of the leading/trailing week (other month) gets the right date: date math is on `YYYY-MM-DD` strings in UTC, never local `Date` arithmetic. Tests in Task 2 (`plusDays`, `monthRange` across year end and DST-free arithmetic).
5. Opening the calendar from a section shows only that section's tasks but all the project's events, and 「予定を出す」 off hides events and their dots, on both desktop and iPhone. Tests in Task 2 (`calendarItems` options); checked in the stories of Tasks 5 and 7.

---

## File Structure

| File | Responsibility |
|---|---|
| `src-tauri/src/calendar/file.rs` | Cache entries keyed by account, calendar and range; at most 6 ranges kept per calendar |
| `src-tauri/src/commands/calendar.rs` | `calendar_events` reads and writes the cache with its `from` / `to` |
| `src/app/calendarTab.ts` (+test) | `plusDays`, `dayDiff`, `monthOf`, `addMonths`, `monthTitle`, `monthRange`, `projectEvents`, `calendarItems`, `dayItems`, `undatedTasks`, `moveTask`, `resizeTask` |
| `src/app/useCalendarEvents.ts` | new `useCalendarEventsBetween(from, to, enabled)`; `useCalendarEvents` calls it |
| `src/components/MonthCalendar.tsx`, `MonthCalendar.css` | FullCalendar wrapper (desktop bars and drag; iPhone dots) with the app's tokens |
| `src/views/CalendarPane.tsx` (+stories) | desktop: toolbar, grid, day panel |
| `src/views/ProjectView.tsx` | 「リスト / ドキュメント / カレンダー」 switch, section header calendar icon |
| `src/app/Main.tsx` | pane state (docs or calendar), month state, month events, wiring |
| `src/app/mobileNav.ts` (+test) | `{ kind: "calendar"; project; section }` screen |
| `src/views/mobile/MobileCalendar.tsx` (+stories) | iPhone: header, grid with dots, day list |
| `src/views/mobile/ProjectMenuSheet.tsx`, `src/app/MobileMain.tsx` | 「カレンダー」 rows and the screen |
| `docs/03-desktop.md`, `docs/04-iphone.md`, `docs/internal/data-model.md`, `design/storyboard.md`, `scripts/capture-docs-screens.mjs`, `docs/images/screen-calendar.png` | docs |

---

### Task 1: Event cache keyed by range (Rust)

Today `CalendarFile.cache` is keyed by `account|calendar` only, and `is_fresh` skips a fetch for five minutes whatever range is asked. The list asks `today..today+91`; the calendar will ask the visible month. Without this task, the second request within five minutes returns the first range's events (filtered by date, so a past month is empty).

**Files:**
- Modify: `src-tauri/src/calendar/file.rs`
- Modify: `src-tauri/src/commands/calendar.rs` (inside `calendar_events`, the `is_fresh(file.get(..))`, `file.put(..)` and the second `file.get(..)`)
- Modify: `docs/internal/data-model.md:157`

**Interfaces:**
- Produces (Rust): `range_key(account, calendar_id, from: NaiveDate, to: NaiveDate) -> String`; `CalendarFile::put(&mut self, account, calendar_id, from, to, now, events)`; `CalendarFile::get(&self, account, calendar_id, from, to) -> Option<&CacheEntry>`; `MAX_RANGES_PER_CALENDAR = 6`. The `calendar_events` command signature does not change.

- [ ] **Step 1: Write the failing tests** (replace the two tests that call `put` / `get` and add three; in `file.rs`'s `mod tests`)

```rust
    fn d(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    #[test]
    fn accounts_are_unique_and_removing_one_drops_its_cache() {
        let mut f = CalendarFile::default();
        f.add_account("a@x.com");
        f.add_account("a@x.com");
        f.add_account("b@x.com");
        assert_eq!(f.accounts, ["a@x.com", "b@x.com"]);
        let (from, to) = (d("2026-11-30"), d("2027-03-01"));
        f.put("a@x.com", "primary", from, to, 10, vec![]);
        f.put("b@x.com", "primary", from, to, 10, vec![]);
        f.remove_account("a@x.com");
        assert_eq!(f.accounts, ["b@x.com"]);
        assert!(f.get("a@x.com", "primary", from, to).is_none() && f.get("b@x.com", "primary", from, to).is_some());
    }

    #[test]
    fn the_file_round_trips_and_an_unreadable_one_is_empty() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(CalendarFile::load(dir.path()), CalendarFile::default());
        let mut f = CalendarFile::default();
        f.add_account("a@x.com");
        f.put("a@x.com", "c", d("2026-11-30"), d("2026-12-31"), 5, vec![]);
        f.save(dir.path()).unwrap();
        assert_eq!(CalendarFile::load(dir.path()), f);
        std::fs::write(path(dir.path()), b"not json").unwrap();
        assert_eq!(CalendarFile::load(dir.path()), CalendarFile::default());
    }

    #[test]
    fn each_range_has_its_own_entry() {
        let mut f = CalendarFile::default();
        let ev = |id: &str| CalEvent { id: id.into(), title: id.into(), date: d("2026-10-05"), start_time: None, end_time: None, all_day: true, location: None, end_date: None, description: None, link: None, meet: None };
        f.put("a@x.com", "c", d("2026-11-30"), d("2027-03-01"), 100, vec![ev("list")]);
        f.put("a@x.com", "c", d("2026-09-28"), d("2026-11-08"), 120, vec![ev("month")]);
        assert_eq!(f.get("a@x.com", "c", d("2026-11-30"), d("2027-03-01")).unwrap().events[0].id, "list");
        assert_eq!(f.get("a@x.com", "c", d("2026-09-28"), d("2026-11-08")).unwrap().events[0].id, "month");
        assert!(f.get("a@x.com", "c", d("2026-09-28"), d("2026-11-07")).is_none());
    }

    #[test]
    fn a_calendar_keeps_its_six_latest_ranges_and_drops_the_old_key() {
        let mut f = CalendarFile::default();
        f.cache.insert("a@x.com|c".into(), CacheEntry { fetched_at: 1, events: vec![] });
        for i in 0..8 {
            let from = d("2026-01-01") + chrono::Duration::days(i * 40);
            f.put("a@x.com", "c", from, from + chrono::Duration::days(41), 100 + i, vec![]);
        }
        f.put("a@x.com", "other", d("2026-01-01"), d("2026-02-11"), 1, vec![]);
        let mine: Vec<_> = f.cache.keys().filter(|k| k.starts_with("a@x.com|c|")).collect();
        assert_eq!(mine.len(), 6);
        assert!(!f.cache.contains_key("a@x.com|c"), "the key of the earlier version is dropped");
        assert!(f.get("a@x.com", "c", d("2026-01-01"), d("2026-02-11")).is_none(), "the oldest fetches went");
        assert!(f.get("a@x.com", "other", d("2026-01-01"), d("2026-02-11")).is_some(), "another calendar is not counted");
    }
```

- [ ] **Step 2: Run the tests to see them fail**

Run: `cd src-tauri && cargo test --lib calendar::file` (if the build asks for the sidecar, create an empty file `src-tauri/binaries/powertodo-tailnet-$(rustc -vV | sed -n 's/host: //p')`)
Expected: compile errors (`put` / `get` take 6 / 4 arguments).

- [ ] **Step 3: Implement**

In `file.rs` add `use chrono::NaiveDate;` and `use super::model::CalEvent;` stays. Replace `link_key`, `put`, `get` and update the doc comment of `cache`:

```rust
    /// Keyed by `range_key(account, calendar, from, to)`: one entry per range asked (the list's days and each month
    /// the calendar tab showed), so one range never answers for another.
    #[serde(default)]
    pub cache: BTreeMap<String, CacheEntry>,
```

```rust
/// How many fetched ranges a calendar keeps (the latest fetches); older ones are dropped on `put`.
pub const MAX_RANGES_PER_CALENDAR: usize = 6;

/// The prefix of every cache key of one calendar of one account.
fn calendar_prefix(account: &str, calendar_id: &str) -> String {
    format!("{account}|{calendar_id}|")
}

/// The cache key of one range (`from` and `to` inclusive, `YYYY-MM-DD`) of one calendar of one account.
pub fn range_key(account: &str, calendar_id: &str, from: NaiveDate, to: NaiveDate) -> String {
    format!("{}{}|{}", calendar_prefix(account, calendar_id), from.format("%Y-%m-%d"), to.format("%Y-%m-%d"))
}
```

```rust
    pub fn put(&mut self, account: &str, calendar_id: &str, from: NaiveDate, to: NaiveDate, now: i64, events: Vec<CalEvent>) {
        // The key of the version before ranges (`account|calendar`) is never read again.
        self.cache.remove(&format!("{account}|{calendar_id}"));
        self.cache.insert(range_key(account, calendar_id, from, to), CacheEntry { fetched_at: now, events });
        let prefix = calendar_prefix(account, calendar_id);
        let mut mine: Vec<(i64, String)> = self
            .cache
            .iter()
            .filter(|(k, _)| k.starts_with(&prefix))
            .map(|(k, e)| (e.fetched_at, k.clone()))
            .collect();
        if mine.len() > MAX_RANGES_PER_CALENDAR {
            mine.sort();
            for (_, k) in &mine[..mine.len() - MAX_RANGES_PER_CALENDAR] {
                self.cache.remove(k);
            }
        }
    }

    pub fn get(&self, account: &str, calendar_id: &str, from: NaiveDate, to: NaiveDate) -> Option<&CacheEntry> {
        self.cache.get(&range_key(account, calendar_id, from, to))
    }
```

`remove_account` keeps working (its prefix `{email}|` matches the new keys). In `commands/calendar.rs` `calendar_events`, pass the parsed `from` and `to` to the three calls:

```rust
        if !force && is_fresh(file.get(&link.account, &link.calendar_id, from, to), now) {
```

```rust
                file.put(&link.account, &link.calendar_id, from, to, now, events);
```

```rust
            if let Some(e) = file.get(&link.account, &link.calendar_id, from, to) {
```

Note: the merge at the end (`f.cache.extend(cache)`) re-inserts every key of this file into the file on disk; entries pruned here but still on disk stay until the next `put` of that calendar prunes again. That is acceptable (bounded by one extra round). Do not change the `events.retain(.. date >= from && date <= to)` line: multi-day all-day events come as one row per day, so the rows inside the range are enough.

- [ ] **Step 4: Run the tests**

Run: `cd src-tauri && cargo test --lib calendar && cargo clippy --all-targets -- -D warnings`
Expected: PASS, no warnings. If other code calls `put` / `get` / `link_key` (`grep -rn "link_key\|\.put(\|file.get(" src-tauri/src/calendar src-tauri/src/commands/calendar.rs`), update it the same way.

- [ ] **Step 5: Docs**

In `docs/internal/data-model.md` line 157, change the `calendar.json` row text to:

`| `calendar.json` | Google カレンダー用にログインしているアカウントのメールアドレスと、取り込んだ予定の控え。控えはカレンダーと取り込んだ範囲 (日付の始めと終わり) ごとに分け、カレンダーごとに新しい 6 つまで残す。トークンは入れない |`

- [ ] **Step 6: Commit**

```bash
git add src-tauri/src/calendar/file.rs src-tauri/src/commands/calendar.rs docs/internal/data-model.md
git commit -m "fix(calendar): key the fetched events by range so a month and the list do not answer for each other"
```

---

### Task 2: Pure calendar logic (`calendarTab.ts`)

**Files:**
- Create: `src/app/calendarTab.ts`
- Test: `src/app/calendarTab.test.ts`

**Interfaces:**
- Consumes: `Task`, `TaskPatch`, `ProjectEvents` from `src/types/model.ts`; `ShownEvent` from `src/app/calendarEvents.ts`.
- Produces:

```ts
export type WeekStart = "mon" | "sun";
export type CalItem =
  | (CalItemBase & { kind: "task"; task: Task })
  | (CalItemBase & { kind: "event"; event: ShownEvent });
type CalItemBase = {
  id: string;            // "task:<no>" | "event:<project>:<event id>"
  title: string;
  start: string;         // YYYY-MM-DD, first day
  end: string;           // YYYY-MM-DD, the day AFTER the last day (FullCalendar's exclusive end)
  color: string;         // CSS color
  time?: string;         // "10:00" shown before the title (single-day items only)
  done: boolean;
  bar: boolean;          // spans more than one day
  editable: boolean;     // desktop drag allowed (tasks that are not done)
  resizable: boolean;    // ends can be dragged (task bars that are not done)
  order: number;         // position within a day (0 first)
};
export function plusDays(ymd: string, days: number): string;
export function dayDiff(from: string, to: string): number;      // to - from in days
export function monthOf(ymd: string): string;                   // "YYYY-MM"
export function addMonths(month: string, n: number): string;    // "YYYY-MM"
export function monthTitle(month: string): string;              // "2026年12月"
export function monthRange(month: string, weekStart: WeekStart): { from: string; to: string }; // 6 weeks, inclusive
export function projectEvents(map: Record<string, ProjectEvents>, project: string): ShownEvent[];
export function calendarItems(tasks: Task[], events: ShownEvent[], opts: { section: string | null; showEvents: boolean }): CalItem[];
export function dayItems(items: CalItem[], date: string): CalItem[];
export function undatedTasks(tasks: Task[], section: string | null): Task[];
export function moveTask(task: Task, delta: number): TaskPatch;
export function resizeTask(task: Task, edge: "start" | "end", date: string): TaskPatch;
export const PRIORITY_CSS: Record<1 | 2 | 3 | 4, string>;
```

- [ ] **Step 1: Write the failing tests**

```ts
import { test } from "node:test";
import assert from "node:assert/strict";
import {
  addMonths, calendarItems, dayDiff, dayItems, monthOf, monthRange, monthTitle, moveTask, plusDays, projectEvents, resizeTask, undatedTasks,
} from "./calendarTab.ts";
import type { ProjectEvents, Task } from "../types/model.ts";
import type { ShownEvent } from "./calendarEvents.ts";

const task = (no: number, over: Partial<Task> = {}): Task => ({
  no, project: "仕事", category: null, title: `t${no}`, assignee: "", priority: 4, progress: 0, labels: [], reminders: [], order: no, createdAt: "2026-11-01", ...over,
});
const ev = (id: string, date: string, over: Partial<ShownEvent> = {}): ShownEvent => ({
  id, title: id, date, allDay: true, project: "仕事", color: "#16a765", calendar: "c", ...over,
});
const ids = (xs: { id: string }[]) => xs.map((x) => x.id);

test("day arithmetic on YYYY-MM-DD strings crosses months and years", () => {
  assert.equal(plusDays("2026-12-31", 1), "2027-01-01");
  assert.equal(plusDays("2027-03-01", -1), "2027-02-28");
  assert.equal(plusDays("2026-03-29", 1), "2026-03-30"); // a DST change day in Europe; no local Date math
  assert.equal(dayDiff("2026-11-30", "2026-12-02"), 2);
  assert.equal(dayDiff("2026-12-02", "2026-11-30"), -2);
});

test("months: of a day, plus n, and the title", () => {
  assert.equal(monthOf("2026-11-30"), "2026-11");
  assert.equal(addMonths("2026-12", 1), "2027-01");
  assert.equal(addMonths("2026-01", -1), "2025-12");
  assert.equal(monthTitle("2026-12"), "2026年12月");
});

test("the month range is six whole weeks from the week start", () => {
  // 2026-12-01 is a Tuesday.
  assert.deepEqual(monthRange("2026-12", "mon"), { from: "2026-11-30", to: "2027-01-10" });
  assert.deepEqual(monthRange("2026-12", "sun"), { from: "2026-11-29", to: "2027-01-09" });
  // 2026-02-01 is a Sunday: with a Sunday start the 1st is the first cell.
  assert.deepEqual(monthRange("2026-02", "sun"), { from: "2026-02-01", to: "2026-03-14" });
});

test("a due-only task is one day; a start-and-due task is a bar with an exclusive end", () => {
  const items = calendarItems([task(1, { due: "2026-12-03", dueTime: "09:30", priority: 1 }), task(2, { start: "2026-12-07", due: "2026-12-09" })], [], { section: null, showEvents: true });
  const [a, b] = items.filter((x) => x.kind === "task");
  assert.deepEqual([a.start, a.end, a.bar, a.time, a.resizable], ["2026-12-03", "2026-12-04", false, "09:30", false]);
  assert.equal(a.color, "var(--color-priority-1)");
  assert.deepEqual([b.start, b.end, b.bar, b.resizable], ["2026-12-07", "2026-12-10", true, true]);
});

test("a broken row (start after due) shows on its due day only and is not resizable", () => {
  const [x] = calendarItems([task(1, { start: "2026-12-10", due: "2026-12-05" })], [], { section: null, showEvents: true });
  assert.deepEqual([x.start, x.end, x.bar, x.resizable], ["2026-12-05", "2026-12-06", false, false]);
});

test("a start-only task shows on its start day; undated tasks are left out and listed apart", () => {
  const tasks = [task(1, { start: "2026-12-04" }), task(2), task(3, { progress: 100 })];
  assert.deepEqual(ids(calendarItems(tasks, [], { section: null, showEvents: true })), ["task:1"]);
  assert.deepEqual(undatedTasks(tasks, null).map((t) => t.no), [2]);
});

test("done tasks show but cannot be dragged", () => {
  const [x] = calendarItems([task(1, { due: "2026-12-03", progress: 100 })], [], { section: null, showEvents: true });
  assert.deepEqual([x.done, x.editable], [true, false]);
});

test("a recurring task shows only its current due", () => {
  const items = calendarItems([task(1, { due: "2026-12-03", rrule: "FREQ=DAILY" })], [], { section: null, showEvents: true });
  assert.deepEqual(items.map((x) => x.start), ["2026-12-03"]);
});

test("a section narrows the tasks but not the events; showEvents off hides the events", () => {
  const tasks = [task(1, { due: "2026-12-03", category: "設計" }), task(2, { due: "2026-12-03", category: "試験" })];
  const events = [ev("e", "2026-12-03")];
  assert.deepEqual(ids(calendarItems(tasks, events, { section: "設計", showEvents: true })).sort(), ["event:仕事:e", "task:1"]);
  assert.deepEqual(ids(calendarItems(tasks, events, { section: "設計", showEvents: false })), ["task:1"]);
  assert.deepEqual(undatedTasks([task(3, { category: "設計" }), task(4, { category: "試験" })], "設計").map((t) => t.no), [3]);
});

test("an all-day event that comes one row per day is one bar, also when it began before the range", () => {
  const rows = ["2026-11-30", "2026-12-01", "2026-12-02"].map((d) => ev("trip", d, { endDate: "2026-12-02" }));
  const [x] = calendarItems([], rows, { section: null, showEvents: true });
  assert.deepEqual([x.id, x.start, x.end, x.bar, x.editable], ["event:仕事:trip", "2026-11-30", "2026-12-03", true, false]);
  // The range began on 12-01: the rows before it were not sent; the bar starts at the first row.
  const [y] = calendarItems([], rows.slice(1), { section: null, showEvents: true });
  assert.deepEqual([y.start, y.end], ["2026-12-01", "2026-12-03"]);
});

test("a timed event has its time; a timed event over midnight is a bar to its end day", () => {
  const items = calendarItems([], [ev("mtg", "2026-12-03", { allDay: false, startTime: "10:00", endTime: "11:00" }), ev("night", "2026-12-04", { allDay: false, startTime: "22:00", endTime: "06:00", endDate: "2026-12-05" })], { section: null, showEvents: true });
  const mtg = items.find((x) => x.id === "event:仕事:mtg")!;
  const night = items.find((x) => x.id === "event:仕事:night")!;
  assert.deepEqual([mtg.time, mtg.bar, mtg.end], ["10:00", false, "2026-12-04"]);
  assert.deepEqual([night.bar, night.end], [true, "2026-12-06"]);
});

test("a day's items: events first (all-day, then by time), then tasks (by time, priority, order)", () => {
  const items = calendarItems(
    [task(1, { due: "2026-12-03", priority: 3 }), task(2, { due: "2026-12-03", priority: 1 }), task(3, { due: "2026-12-03", dueTime: "08:00" }), task(4, { start: "2026-12-01", due: "2026-12-05" })],
    [ev("late", "2026-12-03", { allDay: false, startTime: "15:00" }), ev("allday", "2026-12-03")],
    { section: null, showEvents: true },
  );
  assert.deepEqual(ids(dayItems(items, "2026-12-03")), ["event:仕事:allday", "event:仕事:late", "task:3", "task:2", "task:1", "task:4"]);
  assert.deepEqual(ids(dayItems(items, "2026-12-06")), []);
});

test("projectEvents picks one project's rows with the project set", () => {
  const map: Record<string, ProjectEvents> = { 仕事: { events: [{ ...ev("a", "2026-12-01") }], needsLogin: false }, 家: { events: [{ ...ev("b", "2026-12-01") }], needsLogin: false } };
  assert.deepEqual(projectEvents(map, "仕事").map((e) => [e.id, e.project]), [["a", "仕事"]]);
  assert.deepEqual(projectEvents(map, "無い"), []);
});

test("moving: a due-only task moves its due; a bar moves both; a broken row moves its due only", () => {
  assert.deepEqual(moveTask(task(1, { due: "2026-12-03" }), 2), { due: "2026-12-05" });
  assert.deepEqual(moveTask(task(1, { start: "2026-12-01", due: "2026-12-03" }), -3), { start: "2026-11-28", due: "2026-11-30" });
  assert.deepEqual(moveTask(task(1, { start: "2026-12-10", due: "2026-12-05" }), 1), { due: "2026-12-06" });
  assert.deepEqual(moveTask(task(1, { start: "2026-12-04" }), 1), { start: "2026-12-05" });
  assert.deepEqual(moveTask(task(1, { due: "2026-12-03" }), 0), {});
});

test("resizing a bar changes one end and never crosses the other", () => {
  const t = task(1, { start: "2026-12-01", due: "2026-12-03" });
  assert.deepEqual(resizeTask(t, "end", "2026-12-08"), { due: "2026-12-08" });
  assert.deepEqual(resizeTask(t, "start", "2026-11-28"), { start: "2026-11-28" });
  assert.deepEqual(resizeTask(t, "end", "2026-11-20"), { due: "2026-12-01" });
  assert.deepEqual(resizeTask(t, "start", "2026-12-09"), { start: "2026-12-03" });
});
```

- [ ] **Step 2: Run the tests to see them fail**

Run: `node --test src/app/calendarTab.test.ts`
Expected: FAIL (`Cannot find module './calendarTab.ts'`).

- [ ] **Step 3: Implement `src/app/calendarTab.ts`**

```ts
import type { ProjectEvents, Task, TaskPatch } from "../types/model.ts";
import type { ShownEvent } from "./calendarEvents.ts";

/**
 * The project calendar tab (spec 2026-11-29), pure: the items of the month grid, the month range, the day list and the
 * date changes of a drag. Dates are `YYYY-MM-DD` strings computed in UTC, never with local `Date` arithmetic.
 */
export type WeekStart = "mon" | "sun";
type CalItemBase = {
  id: string;
  title: string;
  start: string;
  /** The day after the last day (FullCalendar's exclusive end). */
  end: string;
  color: string;
  time?: string;
  done: boolean;
  bar: boolean;
  editable: boolean;
  resizable: boolean;
  order: number;
};
export type CalItem = (CalItemBase & { kind: "task"; task: Task }) | (CalItemBase & { kind: "event"; event: ShownEvent });

export const PRIORITY_CSS: Record<1 | 2 | 3 | 4, string> = {
  1: "var(--color-priority-1)",
  2: "var(--color-priority-2)",
  3: "var(--color-priority-3)",
  4: "var(--color-text-secondary)",
};

const utc = (ymd: string) => Date.UTC(+ymd.slice(0, 4), +ymd.slice(5, 7) - 1, +ymd.slice(8, 10));
export function plusDays(ymd: string, days: number): string {
  return new Date(utc(ymd) + days * 86_400_000).toISOString().slice(0, 10);
}
export function dayDiff(from: string, to: string): number {
  return Math.round((utc(to) - utc(from)) / 86_400_000);
}
export const monthOf = (ymd: string): string => ymd.slice(0, 7);
export function addMonths(month: string, n: number): string {
  const d = new Date(Date.UTC(+month.slice(0, 4), +month.slice(5, 7) - 1 + n, 1));
  return d.toISOString().slice(0, 7);
}
export const monthTitle = (month: string): string => `${+month.slice(0, 4)}年${+month.slice(5, 7)}月`;

/** The six weeks the grid shows (FullCalendar's `fixedWeekCount`), inclusive: what to fetch the events for. */
export function monthRange(month: string, weekStart: WeekStart): { from: string; to: string } {
  const first = `${month}-01`;
  const lead = (new Date(utc(first)).getUTCDay() - (weekStart === "mon" ? 1 : 0) + 7) % 7;
  const from = plusDays(first, -lead);
  return { from, to: plusDays(from, 41) };
}

export function projectEvents(map: Record<string, ProjectEvents>, project: string): ShownEvent[] {
  return (map[project]?.events ?? []).map((e) => ({ ...e, project }));
}

const inSection = (t: Task, section: string | null) => section === null || t.category === section;
const isDone = (t: Task) => t.progress === 100;

/** The days a task covers on the grid, or null when it has no date. A broken row (start after due) is its due day. */
function taskSpan(t: Task): { start: string; last: string; bar: boolean } | null {
  if (t.start && t.due && t.start < t.due) return { start: t.start, last: t.due, bar: true };
  const day = t.due ?? t.start;
  return day ? { start: day, last: day, bar: false } : null;
}

export function calendarItems(tasks: Task[], events: ShownEvent[], opts: { section: string | null; showEvents: boolean }): CalItem[] {
  const out: CalItem[] = [];
  if (opts.showEvents) {
    // Rust sends an all-day event once per day (same id, same endDate): one bar from its first row to its last day.
    const byId = new Map<string, ShownEvent[]>();
    for (const e of events) {
      const k = `${e.project}\u0000${e.id}`;
      byId.set(k, [...(byId.get(k) ?? []), e]);
    }
    const sorted = [...byId.values()]
      .map((rows) => {
        const first = rows.reduce((a, b) => (b.date < a.date ? b : a));
        const last = rows.reduce((m, r) => ((r.endDate ?? r.date) > m ? (r.endDate ?? r.date) : m), first.endDate ?? first.date);
        return { e: first, last };
      })
      .sort((a, b) => Number(b.e.allDay) - Number(a.e.allDay) || (a.e.startTime ?? "").localeCompare(b.e.startTime ?? "") || a.e.title.localeCompare(b.e.title, "ja"));
    for (const { e, last } of sorted) {
      const bar = last > e.date;
      out.push({
        kind: "event", event: e, id: `event:${e.project}:${e.id}`, title: e.title, start: e.date, end: plusDays(last, 1),
        color: e.color || "var(--color-text-secondary)", time: !e.allDay && e.startTime && !bar ? e.startTime : undefined,
        done: false, bar, editable: false, resizable: false, order: out.length,
      });
    }
  }
  const dated = tasks
    .filter((t) => inSection(t, opts.section))
    .map((t) => ({ t, span: taskSpan(t) }))
    .filter((x): x is { t: Task; span: NonNullable<ReturnType<typeof taskSpan>> } => x.span !== null)
    .sort((a, b) => Number(a.span.bar) - Number(b.span.bar) || (a.t.dueTime ?? "99:99").localeCompare(b.t.dueTime ?? "99:99") || a.t.priority - b.t.priority || a.t.order - b.t.order);
  for (const { t, span } of dated) {
    const done = isDone(t);
    out.push({
      kind: "task", task: t, id: `task:${t.no}`, title: t.title, start: span.start, end: plusDays(span.last, 1),
      color: PRIORITY_CSS[t.priority], time: !span.bar && t.dueTime ? t.dueTime : undefined,
      done, bar: span.bar, editable: !done, resizable: span.bar && !done, order: out.length,
    });
  }
  return out;
}

/** The items on `date` in grid order (the day panel and the iPhone list). */
export function dayItems(items: CalItem[], date: string): CalItem[] {
  return items.filter((x) => x.start <= date && date < x.end).sort((a, b) => a.order - b.order);
}

/** Open tasks with neither a start nor a due (「日付なし n 件」). */
export function undatedTasks(tasks: Task[], section: string | null): Task[] {
  return tasks.filter((t) => inSection(t, section) && !isDone(t) && !t.start && !t.due);
}

/** A drag by `delta` days: a bar moves both ends; a broken row (start after due) moves its due only. */
export function moveTask(task: Task, delta: number): TaskPatch {
  if (delta === 0) return {};
  if (task.start && task.due && task.start > task.due) return { due: plusDays(task.due, delta) };
  const patch: TaskPatch = {};
  if (task.start) patch.start = plusDays(task.start, delta);
  if (task.due) patch.due = plusDays(task.due, delta);
  return patch;
}

/** A bar's end dragged to `date` (the new last day, or the new first day), kept on its side of the other end. */
export function resizeTask(task: Task, edge: "start" | "end", date: string): TaskPatch {
  if (edge === "end") return { due: task.start && date < task.start ? task.start : date };
  return { start: task.due && date > task.due ? task.due : date };
}
```

Key order in the test `moveTask(.. { start, due })` is `{ start, due }`: `deepEqual` ignores key order, so either is fine.

- [ ] **Step 4: Run the tests**

Run: `node --test src/app/calendarTab.test.ts && npm run test:web && npx tsc --noEmit`
Expected: PASS. If the event sort places `allday` after `late`, check `Number(b.e.allDay) - Number(a.e.allDay)`.

- [ ] **Step 5: Commit**

```bash
git add src/app/calendarTab.ts src/app/calendarTab.test.ts
git commit -m "feat(calendar): pure items, month range and drag patches for the project calendar"
```

---

### Task 3: Events of any range (`useCalendarEventsBetween`)

**Files:**
- Modify: `src/app/useCalendarEvents.ts`

**Interfaces:**
- Produces: `useCalendarEventsBetween(from: string, to: string, enabled?: boolean): { events: Record<string, ProjectEvents>; links: Record<string, CalendarLink[]>; refresh: (force?: boolean) => Promise<void> }`. `useCalendarEvents(today, days, enabled)` keeps its signature and return.

- [ ] **Step 1: Implement** (hook code; covered by the pure tests of Task 2 and the stories; there is no React test runner in this repo)

Rename the body of `useCalendarEvents` to `useCalendarEventsBetween(from, to, enabled = true)`: replace `api.calendarEvents(today, plusDays(today, days), force)` with `api.calendarEvents(from, to, force)` and the `useCallback` deps with `[from, to]`. Also clear the events when the range changes so a new month never shows the old month's rows for a moment:

```ts
export function useCalendarEventsBetween(from: string, to: string, enabled = true) {
  const [events, setEvents] = useState<Record<string, ProjectEvents>>({});
  const [links, setLinks] = useState<Record<string, CalendarLink[]>>({});
  const seq = useRef(0);
  const refresh = useCallback(
    async (force = false) => {
      const mine = ++seq.current;
      try {
        const [l, e] = await Promise.all([api.calendarLinks(), api.calendarEvents(from, to, force)]);
        if (mine !== seq.current) return;
        setLinks(l);
        setEvents(e);
      } catch {
        // Not shown as an error banner: the next pull / focus tries again (the rows keep the earlier events).
      }
    },
    [from, to],
  );
  useEffect(() => setEvents({}), [from, to]);
  // (the existing polling / focus effect, unchanged)
  ...
  return { events, links, refresh };
}

/** Spec 2026-11-27: `today` to `today + days` (the lists). */
export function useCalendarEvents(today: string, days = 91, enabled = true) {
  return useCalendarEventsBetween(today, plusDays(today, days), enabled);
}
```

Replace the local `plusDays` with `import { plusDays } from "./calendarTab";`.

- [ ] **Step 2: Check**

Run: `npx tsc --noEmit && npm run test:web`
Expected: PASS.

- [ ] **Step 3: Commit**

```bash
git add src/app/useCalendarEvents.ts
git commit -m "refactor(calendar): fetch the events of any range with useCalendarEventsBetween"
```

---

### Task 4: FullCalendar and the `MonthCalendar` component

**Files:**
- Modify: `package.json`, `package-lock.json`
- Create: `src/components/MonthCalendar.tsx`, `src/components/MonthCalendar.css`, `src/components/MonthCalendar.stories.tsx`

**Interfaces:**
- Consumes: `CalItem`, `WeekStart`, `dayItems`, `dayDiff`, `plusDays` (Task 2).
- Produces:

```ts
export type MonthCalendarProps = {
  month: string;                 // "YYYY-MM"
  weekStart: WeekStart;
  today: string;
  items: CalItem[];
  selected: string | null;       // the chosen day, highlighted
  variant: "desktop" | "mobile"; // mobile: no event rows, up to 3 dots per day, no drag
  onSelectDay: (date: string) => void;
  onOpenItem?: (item: CalItem) => void;
  onMoveTask?: (task: Task, delta: number) => void;                         // desktop drag
  onResizeTask?: (task: Task, edge: "start" | "end", date: string) => void; // desktop end drag
};
export function MonthCalendar(p: MonthCalendarProps): JSX.Element;
```

- [ ] **Step 1: Install**

```bash
npm install --before=2026-11-16 --save-exact @fullcalendar/react@7.1.5 temporal-polyfill@1.0.8
```

Check `package.json` has exactly `"@fullcalendar/react": "7.1.5"` and `"temporal-polyfill": "1.0.8"` and no `@fullcalendar/core`, `daygrid` or `interaction` entries.

- [ ] **Step 2: Read the v7 API before writing** (do not guess names)

Read `node_modules/@fullcalendar/react/README.md` and grep the option names used below in `node_modules/@fullcalendar/react/chunks/*.d.ts`: `dayMaxEvents`, `fixedWeekCount`, `firstDay`, `locale`, `headerToolbar`, `initialDate`, `editable`, `eventStartEditable`, `eventDurationEditable`, `eventResizableFromStart`, `eventContent`, `eventClass`, `eventOrder`, `dayCellTopContent`, `dayCellClass`, `dateClick`, `eventClick`, `eventDrop`, `eventResize`, `moreLinkClick`, `height`. Already confirmed present in 7.1.5: `dayMaxEvents`, `firstDay`, `fixedWeekCount`, `initialDate`, `headerToolbar`, `eventContent`, `eventClass`, `eventOrder`, `dayCellTopContent`, `dayCellClass`, `dateClick`, `eventClick`, `eventDrop` (`EventDropInfo` has `event`, `oldEvent`, `delta`, `revert`), `eventResize` (`EventResizeDoneInfo` has `startDelta`, `endDelta`, `revert`), `moreLinkClick` (`MoreLinkInfo.date`), and the plugins `@fullcalendar/react/daygrid`, `@fullcalendar/react/interaction`, `@fullcalendar/react/themes/classic` (with `theme.css`, `palette.css`), `@fullcalendar/react/locales/ja`, and `@fullcalendar/react/skeleton.css`. Confirm how an event's day is read in v7 (`event.startStr` or `event.start`; `DateMarker` values are Dates whose UTC fields are the calendar day, so use `toISOString().slice(0, 10)`).

- [ ] **Step 3: Write `MonthCalendar.tsx`**

```tsx
import { useEffect, useRef } from "react";
import FullCalendar from "@fullcalendar/react";
import dayGridPlugin from "@fullcalendar/react/daygrid";
import interactionPlugin from "@fullcalendar/react/interaction";
import classicThemePlugin from "@fullcalendar/react/themes/classic";
import jaLocale from "@fullcalendar/react/locales/ja";
import "temporal-polyfill/global";
import "@fullcalendar/react/skeleton.css";
import "@fullcalendar/react/themes/classic/theme.css";
import "./MonthCalendar.css";
import type { Task } from "../types/model";
import { dayDiff, dayItems, plusDays, type CalItem, type WeekStart } from "../app/calendarTab";

/** A FullCalendar day value (a Date whose UTC fields are the day) as `YYYY-MM-DD`. */
const ymd = (d: Date) => d.toISOString().slice(0, 10);

/**
 * The month grid of the project calendar (spec 2026-11-29). FullCalendar draws and reports; every date decision is in
 * `calendarTab.ts`. Desktop: rows and bars, 「+n 件」, drag (move, and both ends of a bar). iPhone: dots only, no drag.
 */
export function MonthCalendar(p: MonthCalendarProps) {
  const ref = useRef<FullCalendar>(null);
  useEffect(() => {
    ref.current?.getApi().gotoDate(`${p.month}-01`);
  }, [p.month]);
  const mobile = p.variant === "mobile";
  const byId = new Map(p.items.map((x) => [x.id, x]));
  return (
    <div className={`ptd-month ${mobile ? "ptd-month-mobile" : ""}`}>
      <FullCalendar
        ref={ref}
        plugins={[dayGridPlugin, interactionPlugin, classicThemePlugin]}
        initialView="dayGridMonth"
        initialDate={`${p.month}-01`}
        locale={jaLocale}
        firstDay={p.weekStart === "mon" ? 1 : 0}
        fixedWeekCount
        headerToolbar={false}
        height="100%"
        dayMaxEvents={!mobile}
        events={
          mobile
            ? []
            : p.items.map((x) => ({
                id: x.id, title: x.title, start: x.start, end: x.end, allDay: true,
                startEditable: x.editable, durationEditable: x.resizable,
                extendedProps: { order: x.order },
              }))
        }
        eventOrder="order"
        editable={!!p.onMoveTask}
        eventResizableFromStart
        dayCellClass={(arg) => (p.selected === ymd(arg.date) ? "ptd-day-selected" : "")}
        dayCellTopContent={(arg) => {
          const day = ymd(arg.date);
          const dots = mobile ? dayItems(p.items, day).slice(0, 3) : [];
          return (
            <span className="ptd-day-top">
              <span className={day === p.today ? "ptd-day-today" : undefined}>{arg.date.getUTCDate()}</span>
              {dots.length > 0 && (
                <span className="ptd-dots" aria-hidden>
                  {dots.map((x) => <span key={x.id} style={{ background: x.color }} />)}
                </span>
              )}
            </span>
          );
        }}
        eventContent={(arg) => {
          const x = byId.get(arg.event.id);
          if (!x) return null;
          return (
            <span className={`ptd-ev ${x.bar ? "ptd-ev-bar" : ""} ${x.done ? "ptd-ev-done" : ""}`} style={{ ["--ptd-ev" as string]: x.color }}>
              {!x.bar && <span className="ptd-ev-dot" />}
              {x.time && <span className="ptd-ev-time">{x.time}</span>}
              <span className="ptd-ev-title">{x.title}</span>
            </span>
          );
        }}
        dateClick={(info) => p.onSelectDay(ymd(info.date))}
        moreLinkClick={(info) => (p.onSelectDay(ymd(info.date)), "none")}
        eventClick={(info) => {
          const x = byId.get(info.event.id);
          if (x) p.onOpenItem?.(x);
        }}
        eventDrop={(info) => {
          const x = byId.get(info.event.id);
          const delta = dayDiff(ymd(info.oldEvent.start!), ymd(info.event.start!));
          info.revert(); // the grid follows the saved data, not the drag
          if (x?.kind === "task" && delta !== 0) p.onMoveTask?.(x.task, delta);
        }}
        eventResize={(info) => {
          const x = byId.get(info.event.id);
          const edge = ymd(info.event.start!) !== ymd(info.oldEvent.start!) ? "start" : "end";
          const date = edge === "start" ? ymd(info.event.start!) : plusDays(ymd(info.event.end!), -1);
          info.revert();
          if (x?.kind === "task") p.onResizeTask?.(x.task, edge, date);
        }}
      />
    </div>
  );
}
```

Adjust only where Step 2 showed a different name or shape (for example, if `moreLinkClick` does not accept `"none"` as a return value, return `undefined` and check the popover does not open; if `getUTCDate` gives the wrong day in the story, use the `dayNumberText` with 「日」 stripped). Mobile cells are tappable as a whole (`dateClick`).

- [ ] **Step 4: Write `MonthCalendar.css`** (theme with the app tokens; do not import the classic `palette.css`)

```css
/* FullCalendar classic theme colors, mapped to the app's tokens (light and dark follow the tokens). */
.ptd-month {
  height: 100%;
  font-family: var(--font-body);
  --fc-classic-background: var(--color-bg);
  --fc-classic-foreground: var(--color-text-primary);
  --fc-classic-muted-foreground: var(--color-text-secondary);
  --fc-classic-faint-foreground: var(--color-text-tertiary, var(--color-text-secondary));
  --fc-classic-border: var(--color-border);
  --fc-classic-today: transparent;
  --fc-classic-highlight: var(--color-bg-hover);
  --fc-classic-primary: var(--color-accent);
  --fc-classic-event: transparent;
  --fc-classic-event-contrast: var(--color-text-primary);
}
.ptd-day-top { display: flex; flex-direction: column; align-items: center; gap: 2px; font-size: 12px; }
.ptd-day-today { display: inline-grid; place-items: center; min-width: 22px; height: 22px; border-radius: 11px; background: var(--color-accent); color: #fff; font-weight: 700; }
.ptd-day-selected { background: var(--color-bg-hover); }
.ptd-dots { display: flex; gap: 3px; height: 6px; }
.ptd-dots > span { width: 6px; height: 6px; border-radius: 3px; }
.ptd-ev { display: flex; align-items: center; gap: 4px; min-width: 0; padding: 0 4px; font-size: 12px; line-height: 18px; color: var(--color-text-primary); }
.ptd-ev-bar { background: color-mix(in srgb, var(--ptd-ev) 22%, transparent); border-left: 3px solid var(--ptd-ev); border-radius: 4px; }
.ptd-ev-dot { flex: 0 0 auto; width: 8px; height: 8px; border-radius: 4px; background: var(--ptd-ev); }
.ptd-ev-time { flex: 0 0 auto; color: var(--color-text-secondary); }
.ptd-ev-title { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.ptd-ev-done { opacity: 0.5; }
.ptd-ev-done .ptd-ev-title { text-decoration: line-through; }
.ptd-month-mobile { font-size: 13px; }
```

Check the token names exist in `src/styles` (or wherever `--color-bg-hover` is defined: `grep -rn "\-\-color-bg-hover:" src`); replace any that do not.

- [ ] **Step 5: Story** `src/components/MonthCalendar.stories.tsx` with `title: "Components/MonthCalendar"` and two stories, 「デスクトップ」 (variant desktop, items from `calendarItems` over invented tasks: a due-only task with a time, a 3-day bar crossing a week, a done task, five tasks on one day to show 「+n 件」, one all-day multi-day event, one timed event) and 「iPhone」 (variant mobile, 390px wide frame). Use `month: "2026-12"`, `today: "2026-12-03"`.

- [ ] **Step 6: Check in Storybook**

Run `npm run storybook` and open both stories in the browser pane. Check: weeks start on Monday; the grid is six weeks; header weekdays are Japanese; the 3-day bar wraps at the week end; 「+n 件」 shows on the crowded day; dragging a task in the desktop story calls the handler (log it with `console.log` in the story's args); the mobile cells show the day number and colored dots, no event rows. Fix CSS where the theme's own colors leak (dark mode: toggle the Storybook theme if the repo has one).

- [ ] **Step 7: Commit**

```bash
git add package.json package-lock.json src/components/MonthCalendar.tsx src/components/MonthCalendar.css src/components/MonthCalendar.stories.tsx
git commit -m "feat(calendar): month grid component on FullCalendar 7"
```

---

### Task 5: Desktop `CalendarPane` and the stories

**Files:**
- Create: `src/views/CalendarPane.tsx`, `src/views/CalendarPane.stories.tsx`

**Interfaces:**
- Consumes: `MonthCalendar` (Task 4); `calendarItems`, `dayItems`, `undatedTasks`, `monthTitle`, `addMonths`, `monthOf`, `PRIORITY_CSS` (Task 2); `TaskRow` (`src/components/TaskRow.tsx`); `CalendarEventRow` (`src/components/CalendarEventRow.tsx`); `dateLabel` (`src/mock/data.ts`, the app already imports it from there).
- Produces:

```ts
export type CalendarPaneProps = {
  project: string;
  section: string | null;
  onSection: (s: string | null) => void;
  tasks: Task[];                  // the whole project's tasks
  events: ShownEvent[];           // this project's events of the visible range (projectEvents)
  eventsNote?: string;            // calendarProblems(...) text for this project
  month: string;                  // "YYYY-MM"
  onMonth: (m: string) => void;
  today: string;
  weekStart: WeekStart;
  onOpenTask: (no: number) => void;
  onToggleDone: (task: Task, done: boolean) => void;
  onPatch: (task: Task, patch: TaskPatch) => void;
};
export function CalendarPane(p: CalendarPaneProps): JSX.Element;
```

- [ ] **Step 1: Write `CalendarPane.tsx`**

Layout (fills the area under the project header, like `DocsPane`): a toolbar row, then a two-column grid `1fr 320px` (grid left, day panel right).

- Toolbar, left to right: `‹` button (`aria-label="前の月"`, `onMonth(addMonths(month, -1))`), the title `monthTitle(month)` (16px bold), `›` (`aria-label="次の月"`), 「今日」 button (`onMonth(monthOf(today))` and select today), then, when `section !== null`, the chip 「セクション: <名前> ×」 exactly as `DocsPane` draws it (copy its markup and `aria-label`), then at the right a checkbox-style toggle 「予定を出す」 (local state `showEvents`, initial `true`).
- `eventsNote`: when set and `showEvents`, a one-line notice above the grid in `var(--color-text-secondary)` (same style as the project list's calendar note).
- Local state: `selected: string | "undated"` (initial `today`), `showEvents`.
- `const items = useMemo(() => calendarItems(tasks, events, { section, showEvents }), [tasks, events, section, showEvents])`.
- `<MonthCalendar variant="desktop" ... onSelectDay={setSelected} onOpenItem={(x) => x.kind === "task" ? onOpenTask(x.task.no) : openEvent(x.event)} onMoveTask={(t, d) => onPatch(t, moveTask(t, d))} onResizeTask={(t, e, d) => onPatch(t, resizeTask(t, e, d))} />`, where `openEvent = useContext(OpenCalendarEventContext)` (`src/app/CalendarEventContext`).
- Day panel: heading = `eventDayTitle(selected, today)` from `src/components/CalendarEventsBlock` (「12月3日 (木) · 今日」 style) or 「日付なし」; then the rows of `dayItems(items, selected)` (or `undatedTasks(tasks, section)` for 「日付なし」): an event row is `<CalendarEventRow event={x.event} />`; a task row is

```tsx
<TaskRow
  title={t.title}
  done={t.progress === 100}
  priority={t.priority}
  date={dateLabel(t.due, today)}
  recurring={!!t.rrule}
  hideActions
  onToggleDone={() => onToggleDone(t, t.progress !== 100)}
  onClick={() => onOpenTask(t.no)}
/>
```

  An empty day shows 「この日のタスクと予定はありません」 (secondary color). Under the rows, when `undatedTasks(tasks, section).length > 0` and the panel is not already 「日付なし」, a link button 「日付なし n 件」 that sets `selected` to `"undated"`.

- [ ] **Step 2: Stories** `src/views/CalendarPane.stories.tsx`, `title: "Views/Calendar"`, `parameters: { layout: "fullscreen" }`, frame like `DocsPane.stories.tsx` (AppShell + Sidebar + `ProjectView mode="calendar" onMode={() => undefined}` + the pane), month `"2026-12"`, today from `TODAY` in `src/mock/data` if it falls in that month (else pass `"2026-12-03"` and the month of it). Invented tasks and events (仕事 or 買い物). Stories (names are what the storyboard lists): 「月」 (tasks, bars and events), 「日を選んだ」 (selected day with tasks and an event), 「予定なし」 (no events, `eventsNote` 「「買い物」のカレンダーにはログインが必要です」), 「セクションで絞る」 (`section` set). `onPatch` updates the story's local task state with the patch so dragging works in the story.

- [ ] **Step 3: Check in Storybook**

Open the four stories. Check: switching months; 「今日」 returns; clicking a day fills the panel; a bar dragged two days moves both dates (story state); dragging a bar's right end changes its due only; 「予定を出す」 off hides events; the section chip shows and only that section's tasks are on the grid while events stay.

- [ ] **Step 4: Check types and tests, then commit**

Run: `npx tsc --noEmit && npm run test:web`

```bash
git add src/views/CalendarPane.tsx src/views/CalendarPane.stories.tsx
git commit -m "feat(calendar): desktop calendar pane with the day panel"
```

(`ProjectView mode="calendar"` in the story fails the type check until Task 6; if so, do Task 6 Step 1 first and commit it with this task.)

---

### Task 6: Desktop entry (switch, section icon, `Main.tsx`) and desktop docs

**Files:**
- Modify: `src/views/ProjectView.tsx` (props near line 94; `Segmented` near line 984; section header `trailing` near line 899)
- Modify: `src/app/Main.tsx` (docs state near line 255; the `ProjectView` props near line 989; `DocsPane` near line 999)
- Modify: `docs/03-desktop.md`, `design/storyboard.md`, `scripts/capture-docs-screens.mjs`
- Create: `docs/images/screen-calendar.png` (generated)

**Interfaces:**
- Consumes: `CalendarPane` (Task 5), `useCalendarEventsBetween` (Task 3), `monthRange`, `monthOf`, `projectEvents` (Task 2), `calendarProblems` (existing).
- Produces: `ProjectView` props `mode?: "list" | "docs" | "calendar"`, `onMode?: (m: "list" | "docs" | "calendar") => void`, `onOpenSectionCalendar?: (section: string) => void`.

- [ ] **Step 1: `ProjectView`**

- Widen the `mode` and `onMode` types to include `"calendar"`; options become `[{ value: "list", label: "リスト" }, { value: "docs", label: "ドキュメント" }, { value: "calendar", label: "カレンダー" }]`; the wrapper width `220` becomes `300`.
- In the section header `trailing`, render a fragment: the existing docs button (when `onOpenSectionDocs`), then, when `onOpenSectionCalendar`, the same button with `aria-label="カレンダー"`, `title="このセクションのカレンダー"`, `onClick={() => onOpenSectionCalendar(s.name)}` and `<CalendarDays size={16} />` (import from `lucide-react`).
- `mode === "list"` guards stay; nothing else in `ProjectView` renders for `"calendar"` (the pane is a sibling, like docs).

- [ ] **Step 2: `Main.tsx`**

Replace the `docs` state with one pane state (keep the comment, update it):

```ts
  // Project documents (spec 2026-11-28) and calendar (spec 2026-11-29): the pane under the header and its section.
  // Keyed by project, so switching project goes back to リスト.
  const [pane, setPane] = useState<{ mode: "docs" | "calendar"; project: string; section: string | null } | null>(null);
  // An archived project is read-only: neither documents nor the calendar is offered (the switch is hidden too).
  const paneOpen = pane !== null && pane.project === current && !archived ? pane : null;
  const [calMonth, setCalMonth] = useState(() => monthOf(today));
  const calRange = monthRange(calMonth, settingsPanes.datetime.weekStart);
  const monthCal = useCalendarEventsBetween(calRange.from, calRange.to, paneOpen?.mode === "calendar");
```

Place `calMonth` and `monthCal` after `settingsPanes` is defined (move the block if needed; hooks must stay unconditional). Then:

- `mode={paneOpen?.mode ?? "list"}`
- `onMode={archived ? undefined : (m) => { if (m === "calendar") setCalMonth(monthOf(today)); setPane(m === "list" ? null : { mode: m, project: current, section: null }); }}`
- `onOpenSectionDocs={archived ? undefined : (section) => setPane({ mode: "docs", project: current, section })}`
- `onOpenSectionCalendar={archived ? undefined : (section) => { setCalMonth(monthOf(today)); setPane({ mode: "calendar", project: current, section }); }}`
- Replace `docsOpen &&` / `docs.section` with `paneOpen?.mode === "docs" &&` / `paneOpen.section`, and `setDocs({ project: current, section })` with `setPane({ mode: "docs", project: current, section })`. Grep `docsOpen\|setDocs\|docs\.` in `Main.tsx` and convert every use.
- Add after the docs pane:

```tsx
      {paneOpen?.mode === "calendar" && view && (
        <CalendarPane
          key={current}
          project={current}
          section={paneOpen.section}
          onSection={(section) => setPane({ mode: "calendar", project: current, section })}
          tasks={view.tasks}
          events={projectEvents(monthCal.events, current)}
          eventsNote={calendarProblems(monthCal.events).find((x) => x.project === current)?.text}
          month={calMonth}
          onMonth={setCalMonth}
          today={today}
          weekStart={settingsPanes.datetime.weekStart}
          onOpenTask={(no) => openTaskAt(current, no)}
          onToggleDone={(t, done) => void crossToggle(t, done)}
          onPatch={(t, patch) => void patchTask(t, patch)}
        />
      )}
```

  Check the real name and signature of the toggle function used for project rows (`crossToggle` near line 871, or the project list's own `onToggleDone`), and use the one that also shows the completion toast. `patchTask` (near line 575) already goes through the open project when it is on screen.

- [ ] **Step 3: Run the app**

Quit any installed PowerToDo, then `npm run tauri dev` (in the background). With a test data folder (never the user's real one), open a project, switch to カレンダー, move a task by drag, and confirm in the list that the date changed; open the xlsx copy in the test folder if needed to see H and I. Check the section icon opens the calendar narrowed with the chip. Stop the dev app afterwards.

- [ ] **Step 4: Docs**

- `docs/03-desktop.md`: after the 「ドキュメント」 section, add 「## カレンダー」:

```markdown
## カレンダー

プロジェクトのタスクと Google カレンダーの予定を、月の升目で見る。プロジェクトの画面の題名の下にある「リスト / ドキュメント / カレンダー」で切り替える。

<img src="images/screen-calendar.png" alt="カレンダーの画面" width="640">

- 期限だけのタスクは、期限の日に優先度の色の丸と名前で出る。時刻があれば先頭に出る。開始日と期限のあるタスクは、開始から期限までの帯になる。完了したタスクは薄く、取り消し線が付く。
- プロジェクトに Google カレンダーを結んでいれば、その予定もカレンダーの色で出る。右上の「予定を出す」を外すと、タスクだけになる (開くたびに出す状態に戻る)。
- 1 日に収まらないときは「+n 件」になる。日を押すと、右にその日のタスクと予定が並ぶ。タスクを押すと詳細が開く。
- タスクを別の日へドラッグすると、日付が動く。帯は開始日と期限が同じ日数だけ動く。帯の右端を引くと期限だけ、左端を引くと開始日だけ変わる。予定は動かせない。
- 期限も開始日も無いタスクは升目に出ない。右の「日付なし n 件」で一覧にする。
- セクションの見出しにマウスを乗せて出るカレンダーのアイコンを押すと、そのセクションのタスクだけに絞る (予定はプロジェクトのものすべて)。絞り込みは「セクション: <名前> ×」で外す。
- 繰り返しのタスクは、今の期限の 1 回だけが出る。
```

  Also, in the same file, change 「リスト / ドキュメント」 in the ドキュメント section's first paragraph to 「リスト / ドキュメント / カレンダー」.
- `design/storyboard.md`: add a row after D-16: `| D-17 | D-17 カレンダー (Views/Calendar: 月、日を選んだ、予定なし、セクションで絞る) | (Storybook のみ) | 1440x900 | 6 |`; in the transition table, change the D-01 docs row (line ~122) to mention the calendar too, or add a row: `| D-01 | ヘッダーの「カレンダー」 / セクション見出しのカレンダーのアイコン | D-17 | セクションのアイコンは、そのセクションのタスクに絞る (予定は絞らない) |`, and `| D-17 | タスクをドラッグ / 帯の端を引く | D-17 | 期限 (帯は開始日も) が動く |`; add a 「### D-17 カレンダー」 check block like D-16's: `- 操作: 「‹ ›」「今日」 / 日を押す / 「+n 件」 / タスク、予定を押す / ドラッグ、帯の端 / 「予定を出す」 / 「日付なし n 件」 / 「セクション: <名前> ×」`.
- `scripts/capture-docs-screens.mjs`: add `["views-calendar--day-selected", "screen-calendar", 1440, 900],` next to the docs entry (check the story id in `storybook-static/index.json` after building; the 「日を選んだ」 story's export name decides it, e.g. `DaySelected` gives `views-calendar--day-selected`).
- Run `npm run build-storybook && npm run check:stories && npm run capture:docs && npm run test:docs`. Commit only `docs/images/screen-calendar.png` among the images unless others changed because of this work.

- [ ] **Step 5: Commit**

```bash
git add src/views/ProjectView.tsx src/app/Main.tsx docs/03-desktop.md design/storyboard.md scripts/capture-docs-screens.mjs docs/images/screen-calendar.png
git commit -m "feat(calendar): desktop calendar tab with the month's events and task drag"
```

---

### Task 7: iPhone calendar screen

**Files:**
- Modify: `src/app/mobileNav.ts`, `src/app/mobileNav.test.ts`
- Create: `src/views/mobile/MobileCalendar.tsx`, `src/views/mobile/MobileCalendar.stories.tsx`
- Modify: `src/views/mobile/ProjectMenuSheet.tsx`, `src/app/MobileMain.tsx`
- Modify: `docs/04-iphone.md`, `design/storyboard.md`

**Interfaces:**
- Consumes: `MonthCalendar` (variant `"mobile"`), `calendarItems`, `dayItems`, `undatedTasks`, `monthTitle`, `addMonths`, `monthOf`, `monthRange`, `projectEvents`, `useCalendarEventsBetween`; `MobileShell` (as in `MobileDocs.tsx`), `TaskRow variant="mobile"`, `CalendarEventRow variant="mobile"`.
- Produces: `BrowseScreen` gains `{ kind: "calendar"; project: string; section: string | null }`; `ProjectMenuSheetProps.onCalendarView?: () => void`;

```ts
export function MobileCalendar(p: {
  fill?: boolean; onBack?: () => void; today: string; onTabChange?: (t: MobileTab) => void; overlay?: React.ReactNode; banner?: React.ReactNode;
  project: string; section: string | null; tasks: Task[]; events: ShownEvent[]; eventsNote?: string;
  month: string; onMonth: (m: string) => void; weekStart: WeekStart;
  onOpenTask: (no: number) => void; onToggleDone: (t: Task, done: boolean) => void;
}): JSX.Element;
```

- [ ] **Step 1: Failing tests in `mobileNav.test.ts`**

```ts
test("the calendar screen belongs to its project: rename follows it, removal pops it, projectOf reads it", () => {
  const s = go({ type: "push", screen: { kind: "project", name: "仕事" } }, { type: "push", screen: { kind: "calendar", project: "仕事", section: "設計" } });
  assert.deepEqual(screenOf(s), { kind: "calendar", project: "仕事", section: "設計" });
  assert.equal(projectOf(s, "受信トレイ"), "仕事");
  assert.deepEqual(screenOf(reduceNav(s, { type: "renamed", from: "仕事", to: "業務" })), { kind: "calendar", project: "業務", section: "設計" });
  assert.deepEqual(reduceNav(s, { type: "removed", project: "仕事" }).browse, []);
});
```

Run: `node --test src/app/mobileNav.test.ts` — Expected: FAIL (type error or wrong project).

- [ ] **Step 2: `mobileNav.ts`**

Add to `BrowseScreen`:

```ts
  /** A project's calendar (spec 2026-11-29), all of its tasks or one section's. */
  | { kind: "calendar"; project: string; section: string | null };
```

In `renamed`, `projectOfScreen` and `projectOf`, treat `"calendar"` like `"docs"` (`x.kind === "docs" || x.kind === "doc" || x.kind === "calendar"`). Run the tests: PASS.

- [ ] **Step 3: `MobileCalendar.tsx`**

`MobileShell` with `title="カレンダー"`, `subtitle={section === null ? project : `${project} · ${section}`}`, `largeTitle`, `tab="browse"`, `onBack`, no FAB. Content, top to bottom:

- A row: `‹` (`aria-label="前の月"`), `monthTitle(month)`, `›` (`aria-label="次の月"`), 「今日」, and at the right the 「予定を出す」 toggle (local state, initial `true`). Buttons at least 44px tall.
- `eventsNote` line when set and events are shown.
- `<MonthCalendar variant="mobile" ... selected={selected} onSelectDay={setSelected} />` in a box of fixed height `min(52vh, 360px)`.
- Under it, the heading of the selected day (`eventDayTitle`) and its rows (`dayItems`): events as `<CalendarEventRow variant="mobile" event={x.event} />`, tasks as `<TaskRow variant="mobile" title=.. done=.. priority=.. date={dateLabel(t.due, today)} recurring={!!t.rrule} onToggleDone=.. onClick={() => onOpenTask(t.no)} />`. Empty: 「この日のタスクと予定はありません」. Then 「日付なし n 件」 like desktop.

- [ ] **Step 4: Menus and `MobileMain.tsx`**

- `ProjectMenuSheet`: new optional prop `onCalendarView`; row `{onCalendarView && <SheetRow icon={<CalendarRange size={18} />} label="カレンダー" onClick={onCalendarView} />}` right after the 「ドキュメント」 row (the existing 「Google カレンダー」 row stays; `CalendarRange` from `lucide-react`, check it exists in the installed version: `grep -l "CalendarRange" node_modules/lucide-react/dist/lucide-react.d.ts`, else use `CalendarDays`).
- `MobileMain.tsx`:
  - State `const [calMonth, setCalMonth] = useState(() => monthOf(today));` and, after the screen is known, `const calRange = monthRange(calMonth, settingsPanes.datetime.weekStart); const monthCal = useCalendarEventsBetween(calRange.from, calRange.to, screen.kind === "calendar");` (hooks unconditional, before any early `return`).
  - Project sheet: `onCalendarView={archivedCurrent ? undefined : () => { setProjectSheet(null); setCalMonth(monthOf(today)); push({ kind: "calendar", project: navCurrent, section: null }); }}` (use the name of the archived flag this file already uses for hiding 「ドキュメント」; if it hides nothing for archived projects, check how `MobileProjectView` is read-only and follow it).
  - Section sheet: after the 「ドキュメント」 row, a 「カレンダー」 row that pushes `{ kind: "calendar", project: navCurrent, section: name }` (also resetting `calMonth`).
  - `drawerActive`: treat `"calendar"` like `"docs"`.
  - Render, next to the `docs` screen:

```tsx
  if (screen.kind === "calendar") {
    return (
      <MobileCalendar
        key={`${screen.project}\u0000${screen.section ?? ""}`}
        fill banner={banner} overlay={layers} onBack={back} today={today} onTabChange={goTab}
        project={screen.project}
        section={screen.section}
        tasks={view?.tasks ?? []}
        events={projectEvents(monthCal.events, screen.project)}
        eventsNote={calendarProblems(monthCal.events).find((x) => x.project === screen.project)?.text}
        month={calMonth}
        onMonth={setCalMonth}
        weekStart={settingsPanes.datetime.weekStart}
        onOpenTask={(no) => setDetail({ project: screen.project, no })}
        onToggleDone={(t, done) => /* the same call the project screen's rows use, with its toast */}
      />
    );
  }
```

  Find the project screen's row toggle in `MobileMain.tsx` (`grep -n "onToggleDone" src/app/MobileMain.tsx`) and call the same function. `view` is the current project because `projectOf` now returns the calendar's project; confirm the task detail sheet (`MobileTaskDetail`, near line 503) opens over the calendar screen.

- [ ] **Step 5: Stories** `MobileCalendar.stories.tsx`, `title: "Views/Mobile/Calendar"`, 390x844 frame like `MobileDocs.stories.tsx`: 「升目と一覧」 (selected day with an event and tasks), 「予定なし」, 「セクションで絞る」. Check in Storybook at 390px: the grid fits without horizontal scroll, dots are visible, tapping a day changes the list.

- [ ] **Step 6: Docs**

- `docs/04-iphone.md`: after 「## ドキュメント」, add:

```markdown
## カレンダー

プロジェクトのタスクと予定を月の升目で見る ([カレンダー](03-desktop.md#カレンダー))。

- プロジェクトの上の帯の「…」→「カレンダー」で開く。セクションの見出しの「…」→「カレンダー」なら、そのセクションのタスクだけになる (予定はプロジェクトのものすべて)。
- 升目には、タスクや予定のある日に色の点が付く。日を押すと、下にその日のタスクと予定が並ぶ。タスクを押すと詳細が開く。
- iPhone ではドラッグで日付を動かさない。日付はタスクの詳細で直す。
- 「予定を出す」を外すと、タスクだけになる。
```

- `design/storyboard.md`: row `| M-17 | M-17 カレンダー (Views/Mobile/Calendar: 升目と一覧、予定なし、セクションで絞る) | (Storybook のみ) | 390x844 | 6 |`; transitions `| M-01 | 上の帯の「…」→「カレンダー」 / セクションの「…」→「カレンダー」 | M-17 | セクションから開くと、そのセクションのタスクだけ (2026-11-29) |` and `| M-17 | 日を押す / タスクの行 | M-17 / タスクの詳細 | 一覧がその日に変わる |`; a 「### M-17 カレンダー (iPhone)」 block: `- 操作: 「‹ ›」「今日」 / 日を押す / タスク、予定の行 / 「予定を出す」 / 「日付なし n 件」 / 戻る`.

- [ ] **Step 7: Check and commit**

Run: `npm run test:web && npx tsc --noEmit && npm run build-storybook && npm run check:stories && npm run test:docs`

```bash
git add src/app/mobileNav.ts src/app/mobileNav.test.ts src/views/mobile/MobileCalendar.tsx src/views/mobile/MobileCalendar.stories.tsx src/views/mobile/ProjectMenuSheet.tsx src/app/MobileMain.tsx docs/04-iphone.md design/storyboard.md
git commit -m "feat(calendar): iPhone calendar screen with dots and the day list"
```

---

### Task 8: Whole-branch checks

- [ ] **Step 1:** `npm run test:web && npx tsc --noEmit && npm run test:docs && (cd src-tauri && cargo test && cargo clippy --all-targets -- -D warnings) && npm run build`
- [ ] **Step 2:** iPhone on the device (owner's hands, `scripts/ios-build.sh device`, see `docs/internal/ios-build.md`): the grid's size, the dots, tapping a day, opening a task from the list, the section entry. Record the result in the PR description.
- [ ] **Step 3:** Ask the owner before pushing or opening the PR.

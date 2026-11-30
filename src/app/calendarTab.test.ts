import { test } from "node:test";
import assert from "node:assert/strict";
import {
  addMonths, calendarItems, dayDiff, dayItems, monthOf, monthRange, monthTitle, moveTask, plusDays, projectEvents, resizeTask, selectionForMonth, undatedTasks,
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

test("selectionForMonth picks today in its month, else the 1st", () => {
  assert.equal(selectionForMonth("2026-12", "2026-12-03"), "2026-12-03");
  assert.equal(selectionForMonth("2027-01", "2026-12-03"), "2027-01-01");
  assert.equal(selectionForMonth("2026-12", "2027-12-03"), "2026-12-01");
});

test("resizing a one-day bar without a start turns it into a span, never shorter than one day", () => {
  const t = task(1, { due: "2026-12-03" });
  assert.deepEqual(resizeTask(t, "end", "2026-12-06"), { start: "2026-12-03", due: "2026-12-06" });
  assert.deepEqual(resizeTask(t, "end", "2026-12-02"), {});
  assert.deepEqual(resizeTask(t, "start", "2026-12-01"), { start: "2026-12-01" });
  assert.deepEqual(resizeTask(t, "start", "2026-12-05"), {});
});

test("resizing a start-only task and a broken row keeps the ends from crossing", () => {
  const s = task(1, { start: "2026-12-04" });
  assert.deepEqual(resizeTask(s, "end", "2026-12-08"), { due: "2026-12-08" });
  assert.deepEqual(resizeTask(s, "end", "2026-12-01"), { due: "2026-12-04" });
  assert.deepEqual(resizeTask(s, "start", "2026-12-02"), { start: "2026-12-02" });
  const b = task(2, { start: "2026-12-10", due: "2026-12-05" });
  // the gantt never sends these (a broken row is not resizable there); the calendar helper still never crosses the ends
  assert.deepEqual(resizeTask(b, "end", "2026-12-07"), { due: "2026-12-10" });
  assert.deepEqual(resizeTask(b, "end", "2026-12-20"), { due: "2026-12-20" });
  assert.deepEqual(resizeTask(b, "start", "2026-12-01"), { start: "2026-12-01" });
  assert.deepEqual(resizeTask(b, "start", "2026-12-07"), { start: "2026-12-05" });
});

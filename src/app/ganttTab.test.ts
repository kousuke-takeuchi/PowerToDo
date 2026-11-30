import { test } from "node:test";
import assert from "node:assert/strict";
import { eventRange, ganttRange, ganttRows, scaleText } from "./ganttTab.ts";
import type { Section, Task } from "../types/model.ts";
import type { ShownEvent } from "./calendarEvents.ts";

const task = (no: number, over: Partial<Task> = {}): Task => ({
  no, project: "仕事", category: null, title: `t${no}`, assignee: "", priority: 4, progress: 0, labels: [], reminders: [], order: no, createdAt: "2026-11-01", ...over,
});
const ev = (id: string, date: string, over: Partial<ShownEvent> = {}): ShownEvent => ({ id, title: id, date, allDay: true, project: "仕事", color: "#16a765", calendar: "c", ...over });
const sections: Section[] = [{ project: "仕事", name: "試験", order: 1 }, { project: "仕事", name: "設計", order: 0 }];
const ALL = { section: null, showEvents: true, showDone: true };
const ids = (r: { id: string }[]) => r.map((x) => x.id);

test("rows: events group first, then tasks without a section, then sections in their order with subtasks under parents", () => {
  const tasks = [
    task(1, { due: "2026-12-03" }),
    task(2, { category: "設計", start: "2026-12-01", due: "2026-12-05" }),
    task(3, { category: "設計", parentNo: 2, due: "2026-12-08" }),
    task(4, { category: "試験", due: "2026-12-10" }),
    task(5, { category: "試験" }),
  ];
  const { rows, undated } = ganttRows(tasks, sections, [ev("mtg", "2026-12-02")], ALL);
  assert.deepEqual(ids(rows), ["events", "event:仕事:mtg", "task:1", "section:設計", "task:2", "task:3", "section:試験", "task:4"]);
  assert.deepEqual(rows.map((r) => [r.parent, r.depth]), [[null, 0], ["events", 1], [null, 0], [null, 0], ["section:設計", 1], ["task:2", 2], [null, 0], ["section:試験", 1]]);
  assert.deepEqual(undated.map((t) => t.no), [5]);
  const design = rows.find((r) => r.id === "section:設計")!;
  assert.deepEqual([design.start, design.end, design.editable, design.text], ["2026-12-01", "2026-12-09", false, "設計"]);
  assert.equal(rows[0].text, "予定");
});

test("bars: due only is one day, start and due a span, start only one day, a broken row its due day", () => {
  const { rows } = ganttRows(
    [task(1, { due: "2026-12-03" }), task(2, { start: "2026-12-01", due: "2026-12-04" }), task(3, { start: "2026-12-06" }), task(4, { start: "2026-12-10", due: "2026-12-05" })],
    [], [], ALL,
  );
  assert.deepEqual(rows.map((r) => [r.start, r.end]), [["2026-12-03", "2026-12-04"], ["2026-12-01", "2026-12-05"], ["2026-12-06", "2026-12-07"], ["2026-12-05", "2026-12-06"]]);
});

test("a broken row (start after due) can be moved but not resized", () => {
  const { rows } = ganttRows([task(1, { start: "2026-12-10", due: "2026-12-05" })], [], [], ALL);
  assert.deepEqual([rows[0].editable, rows[0].resizable], [true, false]);
});

test("a task row carries its progress, priority color and done state; done tasks cannot be dragged", () => {
  const { rows } = ganttRows([task(1, { due: "2026-12-03", progress: 40, priority: 2 }), task(2, { due: "2026-12-03", progress: 100 })], [], [], ALL);
  assert.deepEqual([rows[0].progress, rows[0].color, rows[0].editable, rows[0].resizable], [40, "var(--color-priority-2)", true, true]);
  assert.deepEqual([rows[1].done, rows[1].editable, rows[1].resizable], [true, false, false]);
});

test("a parent without dates shows (no bar) when a subtask has dates, and is not listed as undated", () => {
  const { rows, undated } = ganttRows([task(1), task(2, { parentNo: 1, due: "2026-12-03" })], [], [], ALL);
  assert.deepEqual(ids(rows), ["task:1", "task:2"]);
  assert.equal(rows[0].start, undefined);
  assert.equal(rows[0].editable, false);
  assert.deepEqual(undated, []);
});

test("hiding done tasks lifts an open subtask of a done parent to the parent's level", () => {
  const tasks = [task(1, { category: "設計", due: "2026-12-03", progress: 100 }), task(2, { category: "設計", parentNo: 1, due: "2026-12-04" })];
  const { rows } = ganttRows(tasks, sections, [], { ...ALL, showDone: false });
  assert.deepEqual(rows.map((r) => [r.id, r.parent, r.depth]), [["section:設計", null, 0], ["task:2", "section:設計", 1]]);
});

test("a section narrows the tasks but keeps all events; showEvents off drops the events group", () => {
  const tasks = [task(1, { due: "2026-12-03" }), task(2, { category: "設計", due: "2026-12-03" }), task(3, { category: "試験", due: "2026-12-03" })];
  const events = [ev("e", "2026-12-03")];
  assert.deepEqual(ids(ganttRows(tasks, sections, events, { ...ALL, section: "設計" }).rows), ["events", "event:仕事:e", "section:設計", "task:2"]);
  assert.deepEqual(ids(ganttRows(tasks, sections, events, { ...ALL, section: "設計", showEvents: false }).rows), ["section:設計", "task:2"]);
});

test("sections with no shown rows are left out; a category missing from the section list comes after the known ones", () => {
  const tasks = [task(1, { category: "試験" }), task(2, { category: "旧", due: "2026-12-03" }), task(3, { category: "設計", due: "2026-12-04" })];
  assert.deepEqual(ids(ganttRows(tasks, sections, [], ALL).rows), ["section:設計", "task:3", "section:旧", "task:2"]);
});

test("an all-day event over several days is one bar; a timed one carries its time in the text", () => {
  const rows = ["2026-12-01", "2026-12-02"].map((d) => ev("trip", d, { endDate: "2026-12-02" }));
  const { rows: out } = ganttRows([], [], [...rows, ev("mtg", "2026-12-03", { allDay: false, startTime: "10:00", endTime: "11:00" })], ALL);
  assert.deepEqual(out.map((r) => [r.id, r.start, r.end, r.text]), [
    ["events", undefined, undefined, "予定"],
    ["event:仕事:trip", "2026-12-01", "2026-12-03", "trip"],
    ["event:仕事:mtg", "2026-12-03", "2026-12-04", "10:00 mtg"],
  ]);
  assert.ok(out.every((r) => !r.editable && !r.resizable));
});

test("the range snaps outward to whole months around the rows and today", () => {
  const { rows } = ganttRows([task(1, { start: "2026-12-01", due: "2026-12-08" })], [], [], ALL);
  assert.deepEqual(ganttRange(rows, "2026-11-30"), { from: "2026-11-01", to: "2026-12-31" });
  assert.deepEqual(ganttRange([], "2026-12-25"), { from: "2026-11-01", to: "2027-01-31" });
  // A small date change inside the same months keeps the same range (no refetch of events).
  const moved = ganttRows([task(1, { start: "2026-12-02", due: "2026-12-09" })], [], [], ALL).rows;
  assert.deepEqual(ganttRange(moved, "2026-11-30"), ganttRange(rows, "2026-11-30"));
});

test("the event range is cut to a year around today", () => {
  assert.deepEqual(eventRange({ from: "2025-01-01", to: "2026-12-31" }, "2026-11-30"), { from: "2025-11-30", to: "2026-12-31" });
  assert.deepEqual(eventRange({ from: "2026-11-01", to: "2028-01-31" }, "2026-11-30"), { from: "2026-11-01", to: "2027-11-30" });
});

test("scale texts in Japanese", () => {
  assert.equal(scaleText("year", "2026-12-07"), "2026年");
  assert.equal(scaleText("month", "2026-12-07"), "12月");
  assert.equal(scaleText("month", "2026-12-07", true), "2026年12月");
  assert.equal(scaleText("week", "2026-12-07"), "12/7");
  assert.equal(scaleText("day", "2026-12-07"), "7");
});

test("a parent loop in hand-edited data never throws; dated tasks in it are top-level rows, dateless ones are undated", () => {
  const self = ganttRows([task(1, { parentNo: 1, due: "2026-12-03" }), task(2, { parentNo: 2 })], [], [], ALL);
  assert.deepEqual(ids(self.rows), ["task:1"]);
  assert.deepEqual(self.undated.map((t) => t.no), [2]);
  const two = ganttRows([task(1, { parentNo: 2, due: "2026-12-03" }), task(2, { parentNo: 1, due: "2026-12-04" }), task(3, { parentNo: 4 }), task(4, { parentNo: 3 })], [], [], ALL);
  assert.deepEqual(ids(two.rows), ["task:1", "task:2"]);
  assert.deepEqual(two.rows.map((r) => [r.parent, r.depth]), [[null, 0], [null, 0]]);
  assert.deepEqual(two.undated.map((t) => t.no), [3, 4]);
  // a task hanging off a loop keeps its parent link
  const tail = ganttRows([task(1, { parentNo: 2 }), task(2, { parentNo: 1 }), task(3, { parentNo: 1, due: "2026-12-05" })], [], [], ALL);
  assert.deepEqual(ids(tail.rows), ["task:1", "task:3"]);
  assert.equal(tail.rows[1].parent, "task:1");
});

test("a subtask in another section than its parent is top-level in its own section, with or without a filter", () => {
  const tasks = [task(1, { category: "設計", start: "2026-12-01", due: "2026-12-05" }), task(2, { category: "試験", parentNo: 1, due: "2026-12-08" })];
  const filtered = ganttRows(tasks, sections, [], { ...ALL, section: "試験" });
  assert.deepEqual(ids(filtered.rows), ["section:試験", "task:2"]);
  const all = ganttRows(tasks, sections, [], ALL);
  assert.deepEqual(ids(all.rows), ["section:設計", "task:1", "section:試験", "task:2"]);
  assert.equal(all.rows[3].parent, "section:試験");
});

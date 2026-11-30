import type { Section, Task } from "../types/model.ts";
import type { ShownEvent } from "./calendarEvents.ts";
import { addMonths, calendarItems, plusDays, PRIORITY_CSS } from "./calendarTab.ts";

/**
 * The project gantt tab (spec 2026-11-30), pure: the rows (events group, tasks without a section, sections with their
 * tasks and subtasks), the bars, the shown range and the scale texts. Dates are `YYYY-MM-DD` strings; `end` is exclusive.
 */
export type GanttScale = "day" | "week" | "month";
export type GanttRow = {
  id: string;
  kind: "events" | "event" | "section" | "task";
  parent: string | null;
  depth: number;
  text: string;
  start?: string;
  end?: string;
  progress: number;
  color: string;
  done: boolean;
  editable: boolean;
  resizable: boolean;
  task?: Task;
  event?: ShownEvent;
};
export type GanttOptions = { section: string | null; showEvents: boolean; showDone: boolean };

const GROUP_COLOR = "var(--color-text-secondary)";
const isDone = (t: Task) => t.progress === 100;
const byOrder = (a: Task, b: Task) => a.order - b.order || a.no - b.no;

/** The days a task's bar covers, or null. A broken row (start after due) is its due day; a start alone is one day. */
function span(t: Task): { start: string; end: string } | null {
  if (t.start && t.due && t.start < t.due) return { start: t.start, end: plusDays(t.due, 1) };
  const day = t.due ?? t.start;
  return day ? { start: day, end: plusDays(day, 1) } : null;
}

export function ganttRows(tasks: Task[], sections: Section[], events: ShownEvent[], opts: GanttOptions): { rows: GanttRow[]; undated: Task[] } {
  const rows: GanttRow[] = [];
  if (opts.showEvents) {
    const items = calendarItems([], events, { section: null, showEvents: true }).sort((a, b) => a.start.localeCompare(b.start) || a.order - b.order);
    if (items.length > 0) {
      rows.push({ id: "events", kind: "events", parent: null, depth: 0, text: "予定", progress: 0, color: GROUP_COLOR, done: false, editable: false, resizable: false });
      for (const x of items) {
        if (x.kind !== "event") continue;
        rows.push({ id: x.id, kind: "event", parent: "events", depth: 1, text: x.time ? `${x.time} ${x.title}` : x.title, start: x.start, end: x.end, progress: 0, color: x.color, done: false, editable: false, resizable: false, event: x.event });
      }
    }
  }

  const visible = tasks.filter((t) => opts.showDone || !isDone(t));
  const byNo = new Map(visible.map((t) => [t.no, t]));
  // The parent link a row is built from: the parent must be shown, in the same section (a subtask in another section is
  // top-level in its own), and not part of a loop (hand-edited data: a task that is its own ancestor is top-level).
  const inLoop = (t: Task): boolean => {
    let cur: Task | undefined = t;
    for (let i = 0; i <= visible.length; i++) {
      cur = cur.parentNo === undefined ? undefined : byNo.get(cur.parentNo);
      if (!cur) return false;
      if (cur === t) return true;
    }
    return false;
  };
  const parentOf = new Map<number, number>();
  for (const t of visible) {
    if (t.parentNo === undefined) continue;
    const par = byNo.get(t.parentNo);
    if (par && par.category === t.category && !inLoop(t)) parentOf.set(t.no, par.no);
  }
  const children = new Map<number, Task[]>();
  for (const t of visible) {
    const par = parentOf.get(t.no);
    if (par !== undefined) children.set(par, [...(children.get(par) ?? []), t]);
  }
  // A task is a row when it has dates, or when one of its shown descendants has.
  const shownMemo = new Map<number, boolean>();
  const isShown = (t: Task): boolean => {
    const known = shownMemo.get(t.no);
    if (known !== undefined) return known;
    shownMemo.set(t.no, false); // backstop against a cycle
    const v = span(t) !== null || (children.get(t.no) ?? []).some(isShown);
    shownMemo.set(t.no, v);
    return v;
  };
  const emit = (t: Task, parent: string | null, depth: number) => {
    const s = span(t);
    const done = isDone(t);
    rows.push({ id: `task:${t.no}`, kind: "task", parent, depth, text: t.title, start: s?.start, end: s?.end, progress: t.progress, color: PRIORITY_CSS[t.priority], done, editable: !done && s !== null, resizable: !done && s !== null && !(t.start && t.due && t.start > t.due), task: t });
    for (const c of [...(children.get(t.no) ?? [])].sort(byOrder)) if (isShown(c)) emit(c, `task:${t.no}`, depth + 1);
  };

  const known = [...sections].sort((a, b) => a.order - b.order).map((s) => s.name);
  const extra = [...new Set(visible.map((t) => t.category).filter((c): c is string => c !== null && !known.includes(c)))];
  const groups: (string | null)[] = opts.section !== null ? [opts.section] : [null, ...known, ...extra];
  const undated: Task[] = [];
  for (const g of groups) {
    const members = visible.filter((t) => t.category === g);
    undated.push(...members.filter((t) => !isDone(t) && !isShown(t)).sort(byOrder));
    const top = members.filter((t) => !parentOf.has(t.no) && isShown(t)).sort(byOrder);
    if (top.length === 0) continue;
    if (g === null) {
      for (const t of top) emit(t, null, 0);
      continue;
    }
    const at = rows.length;
    rows.push({ id: `section:${g}`, kind: "section", parent: null, depth: 0, text: g, progress: 0, color: GROUP_COLOR, done: false, editable: false, resizable: false });
    for (const t of top) emit(t, `section:${g}`, 1);
    const dated = rows.slice(at + 1).filter((r) => r.start !== undefined && r.end !== undefined);
    if (dated.length > 0) {
      rows[at].start = dated.reduce((m, r) => (r.start! < m ? r.start! : m), dated[0].start!);
      rows[at].end = dated.reduce((m, r) => (r.end! > m ? r.end! : m), dated[0].end!);
    }
  }
  return { rows, undated };
}

const monthEnd = (month: string) => plusDays(`${addMonths(month, 1)}-01`, -1);

/** What the chart shows: from 7 days before the first bar (or today) to 14 days after the last (or today), in whole months. */
export function ganttRange(rows: GanttRow[], today: string): { from: string; to: string } {
  const dated = rows.filter((r) => r.start !== undefined && r.end !== undefined);
  if (dated.length === 0) return { from: `${addMonths(today.slice(0, 7), -1)}-01`, to: monthEnd(addMonths(today.slice(0, 7), 1)) };
  const first = dated.reduce((m, r) => (r.start! < m ? r.start! : m), today);
  const last = dated.reduce((m, r) => {
    const l = plusDays(r.end!, -1);
    return l > m ? l : m;
  }, today);
  return { from: `${plusDays(first, -7).slice(0, 7)}-01`, to: monthEnd(plusDays(last, 14).slice(0, 7)) };
}

/** The events to fetch: the shown range, cut to a year before and after today. */
export function eventRange(range: { from: string; to: string }, today: string): { from: string; to: string } {
  const lo = plusDays(today, -365);
  const hi = plusDays(today, 365);
  return { from: range.from < lo ? lo : range.from, to: range.to > hi ? hi : range.to };
}

/** The label of a scale cell: 「2026年」「12月」 (「2026年12月」 with `withYear`), 「12/7」 for a week, 「7」 for a day. */
export function scaleText(unit: "year" | "month" | "week" | "day", ymd: string, withYear = false): string {
  const y = +ymd.slice(0, 4);
  const m = +ymd.slice(5, 7);
  const d = +ymd.slice(8, 10);
  if (unit === "year") return `${y}年`;
  if (unit === "month") return withYear ? `${y}年${m}月` : `${m}月`;
  if (unit === "week") return `${m}/${d}`;
  return `${d}`;
}

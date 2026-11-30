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

/** The day to select after moving to `month`: today when it is in that month, else the 1st (so the list never shows a day off the grid). */
export const selectionForMonth = (month: string, today: string): string => (monthOf(today) === month ? today : `${month}-01`);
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

/**
 * A bar's end dragged to `date` (the new last day, or the new first day), kept on its side of the other end.
 * A one-day bar without a start (due only) becomes a span: its old day becomes the other end (spec 2026-11-30 §5).
 */
export function resizeTask(task: Task, edge: "start" | "end", date: string): TaskPatch {
  if (!task.start && task.due) {
    if (edge === "end") return date > task.due ? { start: task.due, due: date } : {};
    return date < task.due ? { start: date } : {};
  }
  if (edge === "end") return { due: task.start && date < task.start ? task.start : date };
  return { start: task.due && date > task.due ? task.due : date };
}

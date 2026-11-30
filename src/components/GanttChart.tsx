import { useCallback, useEffect, useMemo, useRef, useState, type FC } from "react";
import { createPortal } from "react-dom";
import { Gantt, Willow, type IApi, type IScaleConfig, type ITask } from "@svar-ui/react-gantt";
import { Locale } from "@svar-ui/react-core";
import "@svar-ui/react-gantt/style.css";
import "./GanttChart.css";
import type { Task, TaskPatch } from "../types/model";
import { scaleText, type GanttRow, type GanttScale } from "../app/ganttTab";
import { moveTask, plusDays, resizeTask } from "../app/calendarTab";

export type GanttChartProps = {
  rows: GanttRow[];
  range: { from: string; to: string }; // inclusive
  scale: GanttScale;
  today: string;
  variant: "desktop" | "mobile"; // mobile: read only (no drag), narrow name column
  onOpenRow: (row: GanttRow) => void; // task rows open the task detail, event rows the event detail
  onPatch?: (task: Task, patch: TaskPatch) => void | Promise<boolean>; // desktop drag result; resolves false when the save failed
  scrollToTodayKey?: number; // bump to scroll today into view
};

/** `YYYY-MM-DD` to a local-midnight Date, and back with local getters (never `toISOString`, which is UTC). */
const toDate = (ymd: string): Date => new Date(+ymd.slice(0, 4), +ymd.slice(5, 7) - 1, +ymd.slice(8, 10));
const toYmd = (d: Date): string => `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;

/** SVAR switches to a one-panel "compact mode" at 650px wide or less (`gantt-store`: `dr = 650`). */
const COMPACT_LIMIT = 650;
const NAME_WIDTH = { desktop: 260, mobile: 120 } as const;
const weekend = (date: Date, unit: string) => (unit === "day" && (date.getDay() === 0 || date.getDay() === 6) ? "ptd-weekend" : "");
const CELL_WIDTH: Record<GanttScale, number> = { day: 32, week: 72, month: 96 };

function scalesFor(scale: GanttScale): IScaleConfig[] {
  const text = (unit: "year" | "month" | "week" | "day", withYear = false) => (d: Date) => scaleText(unit, toYmd(d), withYear);
  if (scale === "day") return [{ unit: "month", step: 1, format: text("month", true) }, { unit: "day", step: 1, format: text("day") }];
  if (scale === "week") return [{ unit: "month", step: 1, format: text("month", true) }, { unit: "week", step: 1, format: text("week") }];
  return [{ unit: "year", step: 1, format: text("year") }, { unit: "month", step: 1, format: text("month") }];
}

/** Edits the chart must never make by itself: nothing is added, deleted, reordered, linked or edited inline. */
// `hotkey` carries the arrow keys (they would select a row and so open its detail), copy/cut/paste/duplicate, backspace and undo.
const BLOCKED = ["add-task", "delete-task", "move-task", "copy-task", "cut-task", "paste-task", "indent-task", "add-link", "update-link", "delete-link", "hotkey"] as const;

/** The dated rows to SVAR tasks; a row without dates is given a placeholder day and no bar (see `ptd-nobar`). */
function toTasks(rows: GanttRow[], closed: ReadonlySet<string>): ITask[] {
  return rows.map((r) => {
    const dated = r.start !== undefined && r.end !== undefined;
    return {
      id: r.id,
      parent: r.parent ?? 0,
      text: r.text,
      type: r.kind === "events" || r.kind === "section" ? "summary" : "task",
      open: !closed.has(r.id),
      progress: r.progress,
      start: dated ? toDate(r.start!) : undefined,
      end: dated ? toDate(r.end!) : undefined,
    };
  });
}

/** The x of the middle of today's column from the chart's fresh state, or null before the chart has its scales. */
function todayPosition(api: IApi, today: string): number | null {
  const st = api.getState();
  const sc = st._scales;
  if (!sc || !st.cellWidth) return null;
  return ((sc.diff(toDate(today), sc.start, "hour") + sc.diff(toDate(plusDays(today, 1)), sc.start, "hour")) / 2) * st.cellWidth;
}

export function GanttChart(p: GanttChartProps) {
  const { rows, range, scale, today, variant, onOpenRow, onPatch, scrollToTodayKey } = p;
  const readonly = variant === "mobile";
  const byId = useMemo(() => new Map(rows.map((r) => [r.id, r])), [rows]);
  // Groups the user has closed (from SVAR's `open-task`), kept so an edit's refresh does not reopen them. Not kept across mounts.
  const closed = useRef(new Set<string>());
  // Bumped when a drop was saved nowhere, so the chart is given its rows again and draws the saved dates.
  const [redraw, setRedraw] = useState(0);
  // eslint-disable-next-line react-hooks/exhaustive-deps
  const tasks = useMemo(() => toTasks(rows, closed.current), [rows, redraw]);
  const scales = useMemo(() => scalesFor(scale), [scale]);
  const start = useMemo(() => toDate(range.from), [range.from]);
  const end = useMemo(() => toDate(plusDays(range.to, 1)), [range.to]);
  const columns = useMemo(() => [{ id: "text", header: "名前", width: NAME_WIDTH[variant], flexgrow: 1 }], [variant]);

  // The handlers read the latest props through a ref, so `init` (run once) never goes stale.
  const live = useRef({ byId, onOpenRow, onPatch, readonly });
  live.current = { byId, onOpenRow, onPatch, readonly };
  const apiRef = useRef<IApi | null>(null);
  const [host, setHost] = useState<HTMLElement | null>(null);
  const [ready, setReady] = useState(false);
  const [innerW, setInnerW] = useState(COMPACT_LIMIT + 1);
  const scroller = useRef<HTMLDivElement>(null);
  const wrap = useRef<HTMLDivElement>(null);

  const init = useCallback((api: IApi) => {
    apiRef.current = api;
    setReady(true);
    let dragged = 0; // time of the last drag activity: a click right after a drag is not a click
    for (const a of BLOCKED) api.intercept(a, () => false);
    // A double click opens SVAR's editor; here it opens nothing (the first click already opened the detail).
    api.intercept("show-editor", () => false);
    // In-progress `drag-task` moves the bar's geometry in the store; the geometry at the first move is kept so that a
    // drop that saves nothing (or is refused) puts the bar back (the dates are cancelled by `update-task` -> false).
    const start0 = new Map<string, { x: number; w: number }>();
    const restore = (id: string | number) => {
      const o = start0.get(String(id));
      start0.clear();
      if (o) void api.exec("drag-task", { id, left: o.x, width: o.w, inProgress: false });
    };
    api.on("open-task", (ev) => {
      if (ev.mode) closed.current.delete(String(ev.id));
      else closed.current.add(String(ev.id));
    });
    api.intercept("drag-task", (ev) => {
      const row = live.current.byId.get(String(ev.id));
      if (live.current.readonly || !row?.editable) return false;
      dragged = Date.now();
      if (ev.inProgress && !start0.has(String(ev.id))) {
        const t = api.getTask(ev.id);
        start0.set(String(ev.id), { x: t.$x, w: t.$w });
      }
      // A drag that ends without `update-task` (shorter than half a cell) must not leave a stale position behind.
      if (!ev.inProgress) start0.delete(String(ev.id));
      return true;
    });
    // A drag end arrives as `update-task` with `diff` (days: the chart's length unit is always "day") and a `task` holding
    // the OLD dates of the edge(s) being dragged: both for a move, only `start` or only `end` for a resize.
    api.intercept("update-task", (ev) => {
      if (ev.inProgress) return true;
      dragged = Date.now();
      const row = live.current.byId.get(String(ev.id));
      const diff = ev.diff;
      const t = ev.task;
      if (live.current.readonly || !diff || !row?.editable || !row.task || !row.start || !row.end || (!(t.start && t.end) && !row.resizable)) {
        restore(ev.id);
        return false;
      }
      let patch: TaskPatch = {};
      if (t.start && t.end) patch = moveTask(row.task, diff);
      else if (t.start) patch = resizeTask(row.task, "start", plusDays(row.start, diff));
      else if (t.end) patch = resizeTask(row.task, "end", plusDays(row.end, diff - 1));
      if (Object.keys(patch).length === 0 || !live.current.onPatch) {
        restore(ev.id);
        return false;
      }
      // Saved: the next `rows` draw the new dates, so the bar stays where it was dropped (no jump back). A failed save
      // (the parent resolves false) puts the bar back by giving the chart its unchanged rows again.
      start0.clear();
      void Promise.resolve(live.current.onPatch(row.task, patch)).then(
        (ok) => ok === false && setRedraw((n) => n + 1),
        () => setRedraw((n) => n + 1),
      );
      return false;
    });
    api.on("select-task", (ev) => {
      if (Date.now() - dragged < 400) return;
      const row = live.current.byId.get(String(ev.id));
      if (row && (row.kind === "task" || row.kind === "event")) live.current.onOpenRow(row);
    });
  }, []);

  const Bar: FC<{ data: ITask }> = useCallback(
    ({ data }) => {
      const row = live.current.byId.get(String(data.id));
      if (!row) return null;
      if (row.start === undefined) return <span className="ptd-nobar" />;
      const grey = row.kind === "events" || row.kind === "section";
      return (
        <div className={`ptd-bar${grey ? " ptd-bar-group" : ""}${row.done ? " ptd-bar-done" : ""}`} style={{ ["--ptd-bar" as string]: row.color }}>
          {!grey && <div className="ptd-bar-fill" style={{ width: `${row.progress}%` }} />}
          {!grey && <span className="ptd-bar-text">{row.text}</span>}
        </div>
      );
    },
    [],
  );

  // The free edition ignores `markers`, so the today line is our own element in the chart's scrolling area:
  // it scrolls with the bars, and its position comes from the chart's own scale (`_scales.diff` x `cellWidth`).
  const [todayX, setTodayX] = useState<number | null>(null);
  useEffect(() => {
    const api = apiRef.current;
    if (!api) return;
    const place = () => {
      const st = api.getState();
      const sc = st._scales;
      const x = todayPosition(api, today);
      if (x === null || !sc || !st.cellWidth) return;
      setTodayX(x);
      if (variant === "mobile") {
        // The chart stretches its cells to fill a wider box (`_cellWidth` is the asked width), so size the box from the asked width.
        const nominal = (sc.width * (st._cellWidth ?? st.cellWidth)) / st.cellWidth;
        setInnerW(Math.max(COMPACT_LIMIT + 1, NAME_WIDTH.mobile + Math.ceil(nominal) + (st._scrollSize ?? 16) + 1));
      }
    };
    place();
    const off = api.getReactiveState()._scales?.subscribe(place);
    return () => off?.();
  }, [today, scale, range.from, range.to, ready, variant]);

  // The chart's scrolling content (`.wx-area`) can be replaced on a re-render, so look it up again on DOM changes.
  useEffect(() => {
    const el = wrap.current;
    if (!el) return;
    const find = () => setHost((cur) => {
      const next = el.querySelector<HTMLElement>(".wx-chart > .wx-area");
      return next === cur ? cur : next;
    });
    find();
    const mo = new MutationObserver(find);
    mo.observe(el, { childList: true, subtree: true });
    return () => mo.disconnect();
  }, []);

  // Scroll today into view when asked, once on mount and after a scale change. The position is read from the chart's
  // fresh state (not the stored `todayX`, which can still hold the old scale's cell width) and again after two frames,
  // when the chart has applied the new (possibly stretched) cell width.
  useEffect(() => {
    const api = apiRef.current;
    if (!api || !ready) return;
    const go = () => {
      const x = todayPosition(api, today);
      if (x === null) return;
      if (variant === "mobile") {
        const box = scroller.current;
        if (box) box.scrollLeft = Math.max(0, Math.round(x - (box.clientWidth - NAME_WIDTH.mobile) / 3));
      } else {
        void api.exec("scroll-chart", { left: Math.max(0, Math.round(x - (api.getState()._chartWidth ?? 600) / 3)) });
      }
    };
    go();
    let r2 = 0;
    const r1 = requestAnimationFrame(() => {
      r2 = requestAnimationFrame(go);
    });
    return () => {
      cancelAnimationFrame(r1);
      cancelAnimationFrame(r2);
    };
    // Not when `today` or the range moves (the chart keeps its place then), only on these triggers.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [scrollToTodayKey, scale, ready, innerW]);

  const chart = (
    <>
      <Locale words={{ calendar: { weekStart: 1 } }}>
        <Willow>
          <Gantt
            tasks={tasks}
            scales={scales}
            start={start}
            end={end}
            cellWidth={CELL_WIDTH[scale]}
            cellHeight={36}
            scaleHeight={32}
            columns={columns}
            readonly={readonly}
            taskTemplate={Bar}
            highlightTime={weekend}
            init={init}
          />
        </Willow>
      </Locale>
      {host && todayX !== null && createPortal(<div className="ptd-today" style={{ left: todayX }} />, host)}
    </>
  );

  return (
    <div className={`ptd-gantt ptd-gantt-${variant}`} ref={wrap}>
      {variant === "mobile" ? (
        <div className="ptd-gantt-scroll" ref={scroller} onScroll={(e) => wrap.current?.style.setProperty("--ptd-sx", `${e.currentTarget.scrollLeft}px`)}>
          <div className="ptd-gantt-wide" style={{ width: innerW }}>{chart}</div>
        </div>
      ) : (
        chart
      )}
    </div>
  );
}

import { useContext, useMemo, useState } from "react";
import { ChevronLeft, ChevronRight, X } from "lucide-react";
import { OpenCalendarEventContext } from "../app/CalendarEventContext";
import { addMonths, calendarItems, dayItems, monthOf, monthTitle, selectionForMonth, moveTask, resizeTask, undatedTasks, type WeekStart } from "../app/calendarTab";
import type { ShownEvent } from "../app/calendarEvents";
import { CalendarEventRow } from "../components/CalendarEventRow";
import { eventDayTitle } from "../components/CalendarEventsBlock";
import { MonthCalendar } from "../components/MonthCalendar";
import { TaskRow } from "../components/TaskRow";
import { dateLabel } from "../mock/data";
import type { Task, TaskPatch } from "../types/model";

export type CalendarPaneProps = {
  project: string;
  section: string | null;
  onSection: (s: string | null) => void;
  tasks: Task[]; // the whole project's tasks
  events: ShownEvent[]; // this project's events of the visible range
  eventsNote?: string; // why the calendar shows nothing new
  month: string; // "YYYY-MM"
  onMonth: (m: string) => void;
  today: string;
  weekStart: WeekStart;
  onOpenTask: (no: number) => void;
  onToggleDone: (task: Task, done: boolean) => void;
  onPatch: (task: Task, patch: TaskPatch) => void;
  /** Storybook only: the day (or "undated") chosen at the first draw. */
  initialSelected?: string;
};

const navButton = { width: 28, height: 28, display: "grid", placeItems: "center", padding: 0, border: 0, borderRadius: 6, background: "none", color: "var(--color-text-secondary)", cursor: "pointer" } as const;
const textButton = { padding: "4px 10px", border: "1px solid var(--color-border)", borderRadius: 6, background: "none", fontFamily: "var(--font-body)", fontSize: 13, lineHeight: "19px", color: "var(--color-text-primary)", cursor: "pointer" } as const;

/** The project's calendar tab on desktop (spec 2026-11-29): toolbar, month grid, and the chosen day's list below it. */
export function CalendarPane(p: CalendarPaneProps) {
  const { tasks, section, today } = p;
  const [selected, setSelected] = useState<string>(p.initialSelected ?? selectionForMonth(p.month, today)); // a day, or "undated"
  const [showEvents, setShowEvents] = useState(true);
  // Moving to another month selects today when it is in that month, else the 1st, so the panel never shows a day off the grid.
  const goMonth = (m: string) => {
    p.onMonth(m);
    setSelected(selectionForMonth(m, today));
  };
  const openEvent = useContext(OpenCalendarEventContext);
  const items = useMemo(() => calendarItems(tasks, p.events, { section, showEvents }), [tasks, p.events, section, showEvents]);
  const undated = useMemo(() => undatedTasks(tasks, section), [tasks, section]);
  const isUndated = selected === "undated";
  const rows = isUndated ? [] : dayItems(items, selected);
  const taskRow = (t: Task) => (
    <TaskRow
      key={t.no}
      title={t.title}
      done={t.progress === 100}
      priority={t.priority}
      date={dateLabel(t.due, today)}
      recurring={!!t.rrule}
      hideActions
      onToggleDone={() => p.onToggleDone(t, t.progress !== 100)}
      onClick={() => p.onOpenTask(t.no)}
    />
  );
  return (
    <div style={{ display: "flex", flexDirection: "column", paddingBottom: "var(--space-4)", marginTop: "var(--space-4)", fontFamily: "var(--font-body)" }}>
      <div style={{ display: "flex", alignItems: "center", gap: 8, minHeight: 36 }}>
        <button type="button" aria-label="前の月" onClick={() => goMonth(addMonths(p.month, -1))} style={navButton}>
          <ChevronLeft size={18} />
        </button>
        <h2 style={{ margin: 0, fontSize: 16, lineHeight: "24px", fontWeight: 700, color: "var(--color-text-primary)" }}>{monthTitle(p.month)}</h2>
        <button type="button" aria-label="次の月" onClick={() => goMonth(addMonths(p.month, 1))} style={navButton}>
          <ChevronRight size={18} />
        </button>
        <button
          type="button"
          onClick={() => {
            goMonth(monthOf(today));
          }}
          style={textButton}
        >
          今日
        </button>
        {section !== null && (
          <button
            type="button"
            onClick={() => p.onSection(null)}
            aria-label={`セクション: ${section} の絞り込みを外す`}
            style={{ display: "inline-flex", alignItems: "center", gap: 4, maxWidth: 240, padding: "2px 8px", border: 0, borderRadius: 12, background: "var(--color-accent-soft)", color: "var(--color-text-primary)", fontFamily: "var(--font-body)", fontSize: 12, lineHeight: "18px", cursor: "pointer" }}
          >
            <span style={{ overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>セクション: {section}</span>
            <X size={12} />
          </button>
        )}
        <label style={{ marginLeft: "auto", display: "inline-flex", alignItems: "center", gap: 6, fontSize: 13, lineHeight: "19px", color: "var(--color-text-primary)", cursor: "pointer" }}>
          <input type="checkbox" checked={showEvents} onChange={(e) => setShowEvents(e.target.checked)} />
          予定を出す
        </label>
      </div>
      {p.eventsNote && showEvents && (
        <div role="status" style={{ fontSize: 13, lineHeight: "19px", color: "var(--color-text-secondary)", margin: "4px 0 var(--space-2)" }}>
          {p.eventsNote}
        </div>
      )}
      <div style={{ display: "flex", flexDirection: "column", gap: 16, marginTop: 8 }}>
        <div style={{ height: 720 }}>
          <MonthCalendar
            month={p.month}
            weekStart={p.weekStart}
            today={today}
            items={items}
            selected={isUndated ? null : selected}
            variant="desktop"
            dayMaxEvents={3}
            onSelectDay={setSelected}
            onOpenItem={(x) => (x.kind === "task" ? p.onOpenTask(x.task.no) : openEvent?.(x.event))}
            onMoveTask={(t, d) => p.onPatch(t, moveTask(t, d))}
            onResizeTask={(t, e, d) => p.onPatch(t, resizeTask(t, e, d))}
          />
        </div>
        <aside aria-label="選んだ日" style={{ display: "flex", flexDirection: "column", borderTop: "1px solid var(--color-border)", paddingTop: 8 }}>
          <h3 style={{ margin: 0, display: "flex", alignItems: "center", height: 36, fontSize: 14, lineHeight: "20px", fontWeight: 700, color: "var(--color-text-primary)" }}>{isUndated ? "日付なし" : eventDayTitle(selected, today)}</h3>
          {isUndated ? undated.map(taskRow) : rows.map((x) => (x.kind === "task" ? taskRow(x.task) : <CalendarEventRow key={x.id} event={x.event} />))}
          {!isUndated && rows.length === 0 && <div style={{ padding: "8px 0", fontSize: 13, lineHeight: "19px", color: "var(--color-text-secondary)" }}>この日のタスクと予定はありません</div>}
          {isUndated && undated.length === 0 && <div style={{ padding: "8px 0", fontSize: 13, lineHeight: "19px", color: "var(--color-text-secondary)" }}>日付のないタスクはありません</div>}
          {!isUndated && undated.length > 0 && (
            <button type="button" onClick={() => setSelected("undated")} style={{ ...textButton, alignSelf: "flex-start", marginTop: 12, border: 0, padding: "4px 0", color: "var(--color-accent)" }}>
              日付なし {undated.length} 件
            </button>
          )}
        </aside>
      </div>
    </div>
  );
}

import type React from "react";
import { useMemo, useState } from "react";
import { ChevronLeft, ChevronRight } from "lucide-react";
import { addMonths, calendarItems, dayItems, monthOf, monthTitle, selectionForMonth, undatedTasks, type WeekStart } from "../../app/calendarTab";
import type { ShownEvent } from "../../app/calendarEvents";
import type { MobileTab } from "../../app/mobileNav";
import { CalendarEventRow } from "../../components/CalendarEventRow";
import { eventDayTitle } from "../../components/CalendarEventsBlock";
import { MonthCalendar } from "../../components/MonthCalendar";
import { TaskRow } from "../../components/TaskRow";
import { dateLabel } from "../../mock/data";
import type { Task } from "../../types/model";
import { MobileShell } from "./MobileShell";

export type MobileCalendarProps = {
  fill?: boolean;
  onBack?: () => void;
  today: string;
  onTabChange?: (t: MobileTab) => void;
  overlay?: React.ReactNode;
  banner?: React.ReactNode;
  project: string;
  section: string | null;
  tasks: Task[]; // the whole project's tasks
  events: ShownEvent[]; // this project's events of the visible range
  eventsNote?: string; // why the calendar shows nothing new
  month: string; // "YYYY-MM"
  onMonth: (m: string) => void;
  weekStart: WeekStart;
  onOpenTask: (no: number) => void;
  onToggleDone: (t: Task, done: boolean) => void;
};

const navButton = { minWidth: 44, height: 44, display: "grid", placeItems: "center", padding: 0, border: 0, borderRadius: 8, background: "none", color: "var(--color-text-secondary)", cursor: "pointer" } as const;
const textButton = { minHeight: 44, padding: "0 12px", border: 0, background: "none", fontFamily: "var(--font-body)", fontSize: 15, color: "var(--color-accent)", cursor: "pointer" } as const;

/**
 * 「カレンダー」 on iPhone (spec 2026-11-29): a month grid with dots, and the chosen day's tasks and events under it. No drag; dates
 * are changed in the task's detail. The day list mirrors CalendarPane's (desktop) with the iPhone row variants.
 */
export function MobileCalendar(p: MobileCalendarProps) {
  const { tasks, section, today } = p;
  const [selected, setSelected] = useState<string>(today); // a day, or "undated"
  const [showEvents, setShowEvents] = useState(true);
  // Moving to another month selects today when it is in that month, else the 1st, so the list never shows a day off the grid.
  const goMonth = (m: string) => {
    p.onMonth(m);
    setSelected(selectionForMonth(m, today));
  };
  const items = useMemo(() => calendarItems(tasks, p.events, { section, showEvents }), [tasks, p.events, section, showEvents]);
  const undated = useMemo(() => undatedTasks(tasks, section), [tasks, section]);
  const isUndated = selected === "undated";
  const rows = isUndated ? [] : dayItems(items, selected);
  const taskRow = (t: Task) => (
    <TaskRow
      key={t.no}
      variant="mobile"
      title={t.title}
      done={t.progress === 100}
      priority={t.priority}
      date={dateLabel(t.due, today)}
      recurring={!!t.rrule}
      onToggleDone={() => p.onToggleDone(t, t.progress !== 100)}
      onClick={() => p.onOpenTask(t.no)}
    />
  );
  const note = { padding: "12px 0", fontSize: 14, color: "var(--color-text-secondary)" } as const;
  return (
    <MobileShell
      banner={p.banner}
      fill={p.fill}
      title="カレンダー"
      subtitle={section === null ? p.project : `${p.project} · ${section}`}
      largeTitle
      onBack={p.onBack}
      tab="browse"
      today={today}
      onTabChange={p.onTabChange}
      overlay={p.overlay}
    >
      <div style={{ padding: "0 15px 24px", fontFamily: "var(--font-body)" }}>
        <div style={{ display: "flex", alignItems: "center", gap: 2 }}>
          <button type="button" aria-label="前の月" onClick={() => goMonth(addMonths(p.month, -1))} style={navButton}>
            <ChevronLeft size={20} />
          </button>
          <h2 style={{ margin: 0, fontSize: 16, lineHeight: "24px", fontWeight: 700, color: "var(--color-text-primary)" }}>{monthTitle(p.month)}</h2>
          <button type="button" aria-label="次の月" onClick={() => goMonth(addMonths(p.month, 1))} style={navButton}>
            <ChevronRight size={20} />
          </button>
          <button type="button" onClick={() => goMonth(monthOf(today))} style={textButton}>
            今日
          </button>
          <label style={{ marginLeft: "auto", minHeight: 44, display: "inline-flex", alignItems: "center", gap: 6, fontSize: 14, color: "var(--color-text-primary)", cursor: "pointer" }}>
            <input type="checkbox" checked={showEvents} onChange={(e) => setShowEvents(e.target.checked)} />
            予定を出す
          </label>
        </div>
        {p.eventsNote && showEvents && (
          <div role="status" style={{ fontSize: 13, lineHeight: "19px", color: "var(--color-text-secondary)", marginBottom: 8 }}>
            {p.eventsNote}
          </div>
        )}
        <div style={{ height: "min(52vh, 360px)" }}>
          <MonthCalendar month={p.month} weekStart={p.weekStart} today={today} items={items} selected={isUndated ? null : selected} variant="mobile" onSelectDay={setSelected} />
        </div>
        <h3 style={{ margin: "16px 0 0", fontSize: 15, lineHeight: "22px", fontWeight: 700, color: "var(--color-text-primary)" }}>{isUndated ? "日付なし" : eventDayTitle(selected, today)}</h3>
        {isUndated ? undated.map(taskRow) : rows.map((x) => (x.kind === "task" ? taskRow(x.task) : <CalendarEventRow key={x.id} variant="mobile" event={x.event} />))}
        {!isUndated && rows.length === 0 && <div style={note}>この日のタスクと予定はありません</div>}
        {isUndated && undated.length === 0 && <div style={note}>日付のないタスクはありません</div>}
        {!isUndated && undated.length > 0 && (
          <button type="button" onClick={() => setSelected("undated")} style={{ ...textButton, padding: 0, marginTop: 4 }}>
            日付なし {undated.length} 件
          </button>
        )}
      </div>
    </MobileShell>
  );
}

import type React from "react";
import { useContext, useEffect, useMemo, useRef, useState } from "react";
import { OpenCalendarEventContext } from "../../app/CalendarEventContext";
import type { ShownEvent } from "../../app/calendarEvents";
import { ganttRange, ganttRows, type GanttScale } from "../../app/ganttTab";
import type { MobileTab } from "../../app/mobileNav";
import { GanttChart } from "../../components/GanttChart";
import { Segmented } from "../../components/Segmented";
import { TaskRow } from "../../components/TaskRow";
import { dateLabel } from "../../mock/data";
import type { Section, Task } from "../../types/model";
import { MobileShell } from "./MobileShell";

export type MobileGanttProps = {
  fill?: boolean;
  onBack?: () => void;
  today: string;
  onTabChange?: (t: MobileTab) => void;
  overlay?: React.ReactNode;
  banner?: React.ReactNode;
  project: string;
  section: string | null;
  tasks: Task[]; // the whole project's tasks
  sections: Section[];
  events: ShownEvent[]; // this project's events of the fetched range
  eventsNote?: string; // why the chart shows no events
  onOpenTask: (no: number) => void;
  /** The undated list's done toggle (like the calendar's). */
  onToggleDone?: (t: Task, done: boolean) => void;
  /** The range the screen draws from its tasks, reported so the parent fetches its events. */
  onRange: (range: { from: string; to: string }) => void;
};

const textButton = { minHeight: 44, padding: "0 12px", border: 0, background: "none", fontFamily: "var(--font-body)", fontSize: 15, color: "var(--color-accent)", cursor: "pointer" } as const;
const toggleLabel = { minHeight: 44, display: "inline-flex", alignItems: "center", gap: 6, fontSize: 14, color: "var(--color-text-primary)", cursor: "pointer" } as const;

/**
 * 「ガント」 on iPhone (spec 2026-11-30): a read-only chart that scrolls sideways (no drag; dates are changed in the task's
 * detail), and the undated tasks under it. Rows and range follow GanttPane (desktop).
 */
export function MobileGantt(p: MobileGanttProps) {
  const { tasks, sections, events, section, today, onRange } = p;
  const [scale, setScale] = useState<GanttScale>("day");
  const [showEvents, setShowEvents] = useState(true);
  const [showDone, setShowDone] = useState(true);
  const [todayKey, setTodayKey] = useState(0);
  const openEvent = useContext(OpenCalendarEventContext);
  const { rows, undated } = useMemo(() => ganttRows(tasks, sections, events, { section, showEvents, showDone }), [tasks, sections, events, section, showEvents, showDone]);
  const range = useMemo(() => ganttRange(rows, today), [rows, today]);
  // The range reported for fetching events comes from the task rows only: events fetched for a range must not widen
  // that range (the events hook clears them when it changes, which would loop).
  const fetchRange = useMemo(() => ganttRange(ganttRows(tasks, sections, [], { section, showEvents: false, showDone: true }).rows, today), [tasks, sections, section, today]);
  // Only a change of the range reports, whatever identity `onRange` has.
  const report = useRef(onRange);
  report.current = onRange;
  useEffect(() => report.current({ from: fetchRange.from, to: fetchRange.to }), [fetchRange.from, fetchRange.to]);
  return (
    <MobileShell
      banner={p.banner}
      fill={p.fill}
      title="ガント"
      subtitle={section === null ? p.project : `${p.project} · ${section}`}
      largeTitle
      onBack={p.onBack}
      tab="browse"
      today={today}
      onTabChange={p.onTabChange}
      overlay={p.overlay}
    >
      <div style={{ padding: "0 15px 24px", fontFamily: "var(--font-body)" }}>
        <div style={{ display: "flex", alignItems: "center", flexWrap: "wrap", columnGap: 8 }}>
          <div style={{ width: 150 }}>
            <Segmented
              ariaLabel="目盛り"
              options={[
                { value: "day", label: "日" },
                { value: "week", label: "週" },
                { value: "month", label: "月" },
              ]}
              value={scale}
              onChange={setScale}
            />
          </div>
          <button type="button" onClick={() => setTodayKey((k) => k + 1)} style={textButton}>
            今日
          </button>
        </div>
        <div style={{ display: "flex", alignItems: "center", flexWrap: "wrap", columnGap: 16 }}>
          <label style={toggleLabel}>
            <input type="checkbox" checked={showEvents} onChange={(e) => setShowEvents(e.target.checked)} />
            予定を出す
          </label>
          <label style={toggleLabel}>
            <input type="checkbox" checked={showDone} onChange={(e) => setShowDone(e.target.checked)} />
            完了を出す
          </label>
        </div>
        {p.eventsNote && showEvents && (
          <div role="status" style={{ fontSize: 13, lineHeight: "19px", color: "var(--color-text-secondary)", marginBottom: 8 }}>
            {p.eventsNote}
          </div>
        )}
        <div style={{ height: "min(56vh, 480px)", minHeight: 320, marginTop: 4 }}>
          <GanttChart
            variant="mobile"
            rows={rows}
            range={range}
            scale={scale}
            today={today}
            onOpenRow={(r) => (r.task ? p.onOpenTask(r.task.no) : r.event && openEvent?.(r.event))}
            scrollToTodayKey={todayKey}
          />
        </div>
        {undated.length > 0 && (
          <section aria-label="日付なし" style={{ marginTop: 16 }}>
            <h3 style={{ margin: 0, fontSize: 15, lineHeight: "22px", fontWeight: 700, color: "var(--color-text-primary)" }}>日付なし {undated.length} 件</h3>
            {undated.map((t) => (
              <TaskRow
                key={t.no}
                variant="mobile"
                title={t.title}
                done={t.progress === 100}
                priority={t.priority}
                date={dateLabel(t.due, today)}
                recurring={!!t.rrule}
                onToggleDone={() => p.onToggleDone?.(t, t.progress !== 100)}
                onClick={() => p.onOpenTask(t.no)}
              />
            ))}
          </section>
        )}
      </div>
    </MobileShell>
  );
}

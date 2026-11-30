import { useContext, useEffect, useMemo, useRef, useState } from "react";
import { X } from "lucide-react";
import { OpenCalendarEventContext } from "../app/CalendarEventContext";
import type { ShownEvent } from "../app/calendarEvents";
import { ganttRange, ganttRows, type GanttScale } from "../app/ganttTab";
import { GanttChart } from "../components/GanttChart";
import { Segmented } from "../components/Segmented";
import { TaskRow } from "../components/TaskRow";
import { dateLabel } from "../mock/data";
import type { Section, Task, TaskPatch } from "../types/model";

export type GanttPaneProps = {
  project: string;
  section: string | null;
  onSection: (s: string | null) => void;
  tasks: Task[];
  sections: Section[];
  events: ShownEvent[];
  eventsNote?: string;
  today: string;
  onOpenTask: (no: number) => void;
  onToggleDone: (task: Task, done: boolean) => void;
  onPatch: (task: Task, patch: TaskPatch) => void | Promise<boolean>;
  /** The range the pane shows, reported so the parent fetches its events. */
  onRange: (range: { from: string; to: string }) => void;
  /** Storybook only: the scale chosen at the first draw. */
  initialScale?: GanttScale;
  /** Storybook only: whether completed tasks are shown at the first draw. */
  initialShowDone?: boolean;
};

const textButton = { padding: "4px 10px", border: "1px solid var(--color-border)", borderRadius: 6, background: "none", fontFamily: "var(--font-body)", fontSize: 13, lineHeight: "19px", color: "var(--color-text-primary)", cursor: "pointer" } as const;
const toggleLabel = { display: "inline-flex", alignItems: "center", gap: 6, fontSize: 13, lineHeight: "19px", color: "var(--color-text-primary)", cursor: "pointer" } as const;

/** The project's gantt tab on desktop (spec 2026-11-30): toolbar, the chart filling the height, and the undated tasks below it. */
export function GanttPane(p: GanttPaneProps) {
  const { tasks, sections, events, section, today, onRange } = p;
  const [scale, setScale] = useState<GanttScale>(p.initialScale ?? "day");
  const [showEvents, setShowEvents] = useState(true);
  const [showDone, setShowDone] = useState(p.initialShowDone ?? true);
  const [todayKey, setTodayKey] = useState(0);
  const [undatedOpen, setUndatedOpen] = useState(false);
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
    <div style={{ display: "flex", flexDirection: "column", flex: 1, minHeight: 0, paddingBottom: "var(--space-4)", marginTop: "var(--space-4)", fontFamily: "var(--font-body)" }}>
      <div style={{ display: "flex", alignItems: "center", gap: 8, minHeight: 36 }}>
        <div style={{ width: 180 }}>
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
        <div style={{ marginLeft: "auto", display: "inline-flex", alignItems: "center", gap: 16 }}>
          <label style={toggleLabel}>
            <input type="checkbox" checked={showEvents} onChange={(e) => setShowEvents(e.target.checked)} />
            予定を出す
          </label>
          <label style={toggleLabel}>
            <input type="checkbox" checked={showDone} onChange={(e) => setShowDone(e.target.checked)} />
            完了を出す
          </label>
        </div>
      </div>
      {p.eventsNote && showEvents && (
        <div role="status" style={{ fontSize: 13, lineHeight: "19px", color: "var(--color-text-secondary)", margin: "4px 0 var(--space-2)" }}>
          {p.eventsNote}
        </div>
      )}
      <div style={{ flex: 1, minHeight: 360, marginTop: 8 }}>
        <GanttChart
          variant="desktop"
          rows={rows}
          range={range}
          scale={scale}
          today={today}
          onOpenRow={(r) => (r.task ? p.onOpenTask(r.task.no) : r.event && openEvent?.(r.event))}
          onPatch={p.onPatch}
          scrollToTodayKey={todayKey}
        />
      </div>
      {undated.length > 0 && (
        <aside aria-label="日付なし" style={{ display: "flex", flexDirection: "column", borderTop: "1px solid var(--color-border)", marginTop: 8, paddingTop: 4 }}>
          <button type="button" aria-expanded={undatedOpen} onClick={() => setUndatedOpen((o) => !o)} style={{ ...textButton, alignSelf: "flex-start", border: 0, padding: "4px 0", color: "var(--color-accent)" }}>
            日付なし {undated.length} 件
          </button>
          {undatedOpen &&
            undated.map((t) => (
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
            ))}
        </aside>
      )}
    </div>
  );
}

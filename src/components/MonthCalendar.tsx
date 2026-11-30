import { useEffect, useMemo, useRef } from "react";
import FullCalendar, { type CalendarRef } from "@fullcalendar/react";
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

export type MonthCalendarProps = {
  month: string; // "YYYY-MM"
  weekStart: WeekStart;
  today: string;
  items: CalItem[];
  selected: string | null; // the chosen day, highlighted
  /** Desktop only: the most event rows a day shows before 「+n 件」; omitted fits as many as the cell holds. */
  dayMaxEvents?: number;
  variant: "desktop" | "mobile"; // mobile: no event rows, up to 3 dots per day, no drag
  onSelectDay: (date: string) => void;
  onOpenItem?: (item: CalItem) => void;
  onMoveTask?: (task: Task, delta: number) => void; // desktop drag
  onResizeTask?: (task: Task, edge: "start" | "end", date: string) => void; // desktop end drag
};

/**
 * A FullCalendar v7 date (a `Date` at local midnight of the day; the default `timeZone` is local) as `YYYY-MM-DD`.
 * The UTC fields are the previous day east of Greenwich, so read the local ones.
 */
const ymd = (d: Date) => `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;

/**
 * The month grid of the project calendar (spec 2026-11-29). FullCalendar draws and reports; every date decision is in
 * `calendarTab.ts`. Desktop: rows and bars, 「+n 件」, drag (move, and both ends of a bar). iPhone: dots only, no drag.
 */
export function MonthCalendar(p: MonthCalendarProps) {
  const ref = useRef<CalendarRef>(null);
  useEffect(() => {
    ref.current?.getApi().gotoDate(`${p.month}-01`);
  }, [p.month]);
  const monthRef = useRef(p.month);
  monthRef.current = p.month;
  const mobile = p.variant === "mobile";
  const byId = useMemo(() => new Map(p.items.map((x) => [x.id, x])), [p.items]);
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
        dayMaxEvents={mobile ? false : (p.dayMaxEvents ?? true)}
        events={
          mobile
            ? []
            : p.items.map((x) => ({
                id: x.id,
                title: x.title,
                start: x.start,
                end: x.end,
                allDay: true,
                startEditable: x.editable,
                durationEditable: x.resizable,
                order: x.order,
              }))
        }
        eventOrder="order"
        editable={!mobile && !!p.onMoveTask}
        eventResizableFromStart
        dayCellClass={(arg) => (p.selected === ymd(arg.date) ? "ptd-day-selected" : "")}
        dayCellTopContent={(arg) => {
          const day = ymd(arg.date);
          const dots = mobile ? dayItems(p.items, day).slice(0, 3) : [];
          return (
            <span className="ptd-day-top">
              <span className={day === p.today ? "ptd-day-today" : undefined}>{arg.date.getDate()}</span>
              {dots.length > 0 && (
                <span className="ptd-dots" aria-hidden>
                  {dots.map((x) => (
                    <span key={x.id} style={{ background: x.color }} />
                  ))}
                </span>
              )}
            </span>
          );
        }}
        eventContent={(arg) => {
          const x = byId.get(arg.event.id);
          if (!x) return null;
          return (
            <span
              className={`ptd-ev ${x.bar ? "ptd-ev-bar" : ""} ${x.done ? "ptd-ev-done" : ""}`}
              style={{ ["--ptd-ev" as string]: x.color }}
            >
              {!x.bar && <span className="ptd-ev-dot" />}
              {x.time && <span className="ptd-ev-time">{x.time}</span>}
              <span className="ptd-ev-title">{x.title}</span>
            </span>
          );
        }}
        dateClick={(info) => p.onSelectDay(ymd(info.date))}
        moreLinkText={(n) => `+${n} 件`}
        moreLinkClick={(info) => {
          p.onSelectDay(ymd(info.date));
          // No popover (an undefined return opens it). An unknown action name makes FullCalendar jump to that date,
          // which can leave the month on a trailing-week day, so put the grid back on the month it was given.
          setTimeout(() => ref.current?.getApi().gotoDate(`${monthRef.current}-01`), 0);
          return "none";
        }}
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

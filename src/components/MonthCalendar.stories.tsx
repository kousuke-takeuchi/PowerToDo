import { useState } from "react";
import type { Meta, StoryObj } from "@storybook/react-vite";
import { MonthCalendar, type MonthCalendarProps } from "./MonthCalendar";
import { calendarItems } from "../app/calendarTab";
import type { ShownEvent } from "../app/calendarEvents";
import type { Task } from "../types/model";

const task = (no: number, title: string, o: Partial<Task> = {}): Task => ({
  no, project: "買い物", category: null, title, assignee: "", priority: 4, progress: 0, labels: [], reminders: [], order: no, createdAt: "2026-11-01T00:00:00+09:00", ...o,
});

const tasks: Task[] = [
  task(1, "牛乳を買う", { due: "2026-12-03", dueTime: "18:00", priority: 2 }),
  task(2, "年賀状の準備", { start: "2026-12-10", due: "2026-12-12", priority: 1 }),
  task(3, "大掃除の道具", { start: "2026-12-04", due: "2026-12-07", priority: 3 }),
  task(4, "靴を受け取る", { due: "2026-12-05", progress: 100 }),
  ...["洗剤", "電球", "ゴミ袋", "スポンジ", "ラップ"].map((t, i) => task(10 + i, t, { due: "2026-12-15", priority: 3 })),
  ...["A", "B", "C", "D", "E"].map((t, i) => task(20 + i, `来月の用事 ${t}`, { due: "2027-01-05", priority: 3 })),
];
const events: ShownEvent[] = [
  { id: "e1", title: "家族旅行", date: "2026-12-20", endDate: "2026-12-22", allDay: true, project: "買い物", color: "#4073FF" },
  { id: "e2", title: "歯医者", date: "2026-12-08", startTime: "10:30", allDay: false, project: "買い物", color: "#058527" },
];
const items = calendarItems(tasks, events, { section: null, showEvents: true });

const meta = { title: "Components/MonthCalendar", component: MonthCalendar, parameters: { layout: "fullscreen" } } satisfies Meta<typeof MonthCalendar>;
export default meta;
type Story = StoryObj<typeof meta>;

function DesktopDemo(args: MonthCalendarProps) {
  const [sel, setSel] = useState<string | null>("2026-12-03");
  return (
    <div style={{ height: 640, padding: 16 }}>
      <MonthCalendar
        {...args}
        selected={sel}
        onSelectDay={(d) => {
          console.log("select", d);
          setSel(d);
        }}
        onOpenItem={(x) => console.log("open", x.id)}
        onMoveTask={(t, d) => console.log("move", t.no, d)}
        onResizeTask={(t, edge, date) => console.log("resize", t.no, edge, date)}
      />
    </div>
  );
}

function MobileDemo(args: MonthCalendarProps) {
  const [sel, setSel] = useState<string | null>("2026-12-15");
  return (
    <div style={{ width: 390, height: 460, padding: 8 }}>
      <MonthCalendar {...args} selected={sel} onSelectDay={setSel} />
    </div>
  );
}

const base = { month: "2026-12", weekStart: "mon" as const, today: "2026-12-03", items };

export const Desktop: Story = {
  name: "デスクトップ",
  args: { ...base, selected: null, variant: "desktop", onSelectDay: () => undefined },
  render: (args) => <DesktopDemo {...args} />,
};

export const Mobile: Story = {
  name: "iPhone",
  args: { ...base, selected: null, variant: "mobile", onSelectDay: () => undefined },
  render: (args) => <MobileDemo {...args} />,
};

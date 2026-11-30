import { useMemo, useState } from "react";
import type { Meta, StoryObj } from "@storybook/react-vite";
import { GanttChart } from "./GanttChart";
import { ganttRange, ganttRows, type GanttScale } from "../app/ganttTab";
import type { ShownEvent } from "../app/calendarEvents";
import type { Section, Task, TaskPatch } from "../types/model";

const task = (no: number, title: string, o: Partial<Task> = {}): Task => ({
  no, project: "引っ越し", category: null, title, assignee: "", priority: 4, progress: 0, labels: [], reminders: [], order: no, createdAt: "2026-11-01T00:00:00+09:00", ...o,
});
const sections: Section[] = [
  { project: "引っ越し", name: "手続き", order: 1 },
  { project: "引っ越し", name: "荷造り", order: 2 },
];
const tasks0: Task[] = [
  task(1, "鍵を受け取る", { due: "2026-12-02", priority: 2 }),
  task(2, "転出届を出す", { category: "手続き", start: "2026-12-01", due: "2026-12-04", priority: 1, progress: 40 }),
  task(3, "住民票を取る", { category: "手続き", parentNo: 2, start: "2026-12-02", due: "2026-12-03", priority: 3 }),
  task(4, "電気とガスの手続き", { category: "手続き", start: "2026-12-10", due: "2026-12-09", priority: 3 }),
  task(5, "本を箱に詰める", { category: "荷造り", start: "2026-12-04", due: "2026-12-06", priority: 2 }),
  task(6, "食器を包む", { category: "荷造り", due: "2026-12-05", progress: 100 }),
  task(7, "大きな家具の処分", { category: "荷造り", priority: 3 }),
  task(8, "粗大ごみの予約", { category: "荷造り", parentNo: 7, due: "2026-12-12", priority: 3 }),
];
const events: ShownEvent[] = [
  { id: "e1", title: "引っ越し当日", date: "2026-12-07", endDate: "2026-12-08", allDay: true, project: "引っ越し", color: "#4073FF" },
  { id: "e2", title: "管理会社との立ち会い", date: "2026-12-11", startTime: "10:30", allDay: false, project: "引っ越し", color: "#058527" },
];

const meta = { title: "Components/GanttChart", component: GanttChart, parameters: { layout: "fullscreen" } } satisfies Meta<typeof GanttChart>;
export default meta;
type Story = StoryObj<typeof meta>;

function Demo({ scale, variant, save = true }: { scale: GanttScale; variant: "desktop" | "mobile"; save?: boolean }) {
  const [tasks, setTasks] = useState(tasks0);
  const { rows } = useMemo(() => ganttRows(tasks, sections, events, { section: null, showEvents: true, showDone: true }), [tasks]);
  const range = useMemo(() => ganttRange(rows, "2026-12-03"), [rows]);
  const [key, setKey] = useState(0);
  const [log, setLog] = useState<string[]>([]);
  const say = (m: string) => {
    console.log(m);
    setLog((l) => [...l.slice(-4), m]);
  };
  const chart = (
    <GanttChart
      rows={rows}
      range={range}
      scale={scale}
      today="2026-12-03"
      variant={variant}
      scrollToTodayKey={key}
      onOpenRow={(r) => say(`open ${r.id}`)}
      onPatch={(t, patch: TaskPatch) => {
        say(`patch ${t.no} ${JSON.stringify(patch)}`);
        if (save) setTasks((all) => all.map((x) => (x.no === t.no ? ({ ...x, ...patch } as Task) : x)));
        return Promise.resolve(save); // false: the save failed, the bar goes back
      }}
    />
  );
  return (
    <div style={{ height: variant === "mobile" ? 520 : 640, width: variant === "mobile" ? 390 : undefined, padding: variant === "mobile" ? 0 : 16, boxSizing: "border-box" }}>
      <button onClick={() => setKey((k) => k + 1)} style={{ marginBottom: 8 }}>今日</button>
      <div style={{ height: "calc(100% - 100px)" }}>{chart}</div>
      <pre data-testid="log" style={{ margin: 0, height: 72, fontSize: 11, overflow: "hidden" }}>{log.join("\n")}</pre>
    </div>
  );
}

const args = { rows: [], range: { from: "2026-11-01", to: "2027-01-31" }, scale: "day" as const, today: "2026-12-03", variant: "desktop" as const, onOpenRow: () => {} };
export const Day: Story = { name: "日", args, render: () => <Demo scale="day" variant="desktop" /> };
export const Week: Story = { name: "週", args, render: () => <Demo scale="week" variant="desktop" /> };
export const Month: Story = { name: "月", args, render: () => <Demo scale="month" variant="desktop" /> };
export const NoSave: Story = { name: "保存しない", args, render: () => <Demo scale="day" variant="desktop" save={false} /> };
export const IPhone: Story = { name: "iPhone", args, render: () => <Demo scale="day" variant="mobile" /> };

import { useState } from "react";
import type { Meta, StoryObj } from "@storybook/react-vite";
import type { ShownEvent } from "../../app/calendarEvents";
import { sections } from "../../mock/data";
import type { Task } from "../../types/model";
import { MobileGantt } from "./MobileGantt";

const meta = { title: "Views/Mobile/Gantt", parameters: { layout: "fullscreen" }, globals: { viewport: { value: "mobile", isRotated: false } } } satisfies Meta;
export default meta;
type Story = StoryObj<typeof meta>;

const TODAY = "2026-12-03"; // Thursday
const mk = (no: number, title: string, category: string, extra: Partial<Task>): Task => ({
  no, project: "買い物", category, title, assignee: "たろう", priority: 4, progress: 0, labels: [], reminders: [], order: no, createdAt: "2026-11-20T09:00", ...extra,
});
const TASKS: Task[] = [
  mk(1, "牛乳と卵を買う", "今週", { priority: 1, due: "2026-12-03" }),
  mk(2, "洗剤の詰め替え", "今週", { priority: 3, due: "2026-12-05" }),
  mk(3, "年末の買い出し (3 日間)", "未定", { priority: 2, start: "2026-12-08", due: "2026-12-10" }),
  mk(4, "おせちの注文", "未定", { priority: 2, start: "2026-12-15", due: "2026-12-22" }),
  mk(5, "お歳暮を送る", "今週", { priority: 3, due: "2026-12-12", rrule: "FREQ=YEARLY" }),
  mk(6, "新しいフライパン", "未定", { priority: 4 }),
  mk(7, "カレンダーを買う", "未定", { progress: 100, due: "2026-12-01" }),
];
const ev = (id: string, title: string, date: string, extra: Partial<ShownEvent> = {}): ShownEvent => ({ id, project: "買い物", color: "#16a765", title, date, allDay: true, ...extra });
const EVENTS: ShownEvent[] = [
  ev("a", "町内会の集まり", "2026-12-03"),
  ev("c", "歯医者", "2026-12-07", { allDay: false, startTime: "15:30", endTime: "16:30" }),
  ev("d", "家族の誕生日", "2026-12-18"),
];

function Frame({ events = EVENTS, section = null }: { events?: ShownEvent[]; section?: string | null }) {
  const [list, setList] = useState(TASKS);
  return (
    <MobileGantt
      project="買い物"
      section={section}
      tasks={list}
      sections={sections}
      events={events}
      today={TODAY}
      onBack={() => undefined}
      onOpenTask={() => undefined}
      onToggleDone={(t, done) => setList((cur) => cur.map((x) => (x.no === t.no ? { ...x, progress: done ? 100 : 0 } : x)))}
      onRange={() => undefined}
    />
  );
}

/** The chart scrolls sideways inside its box; the undated tasks are under it. */
export const Scroll: Story = { name: "横スクロール", render: () => <Frame /> };

/** Opened from a section's 「…」: only that section's tasks (events stay). */
export const BySection: Story = { name: "セクションで絞る", render: () => <Frame section="今週" /> };

export const NoEvents: Story = { name: "予定なし", render: () => <Frame events={[]} /> };

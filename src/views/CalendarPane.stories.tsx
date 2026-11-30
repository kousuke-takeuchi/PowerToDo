import type { Meta, StoryObj } from "@storybook/react-vite";
import { useState } from "react";
import type { ShownEvent } from "../app/calendarEvents";
import { monthOf } from "../app/calendarTab";
import { Toast } from "../components/Toast";
import { counts, projects, sections } from "../mock/data";
import type { Task, TaskPatch } from "../types/model";
import { AppShell } from "./AppShell";
import { CalendarPane } from "./CalendarPane";
import { ProjectView } from "./ProjectView";
import { Sidebar } from "./Sidebar";

const TODAY = "2026-12-03"; // 木曜
const mk = (no: number, title: string, category: string, extra: Partial<Task>): Task => ({
  no, project: "買い物", category, title, assignee: "たろう", priority: 4, progress: 0, labels: [], reminders: [], order: no, createdAt: "2026-11-20T09:00", ...extra,
});
const TASKS: Task[] = [
  mk(1, "牛乳と卵を買う", "今週", { priority: 1, due: "2026-12-03" }),
  mk(2, "洗剤の詰め替え", "今週", { priority: 3, due: "2026-12-05" }),
  mk(3, "年末の買い出し (3 日間)", "未定", { priority: 2, start: "2026-12-08", due: "2026-12-10" }),
  mk(4, "おせちの注文", "未定", { priority: 2, start: "2026-12-15", due: "2026-12-22" }),
  mk(5, "お歳暮を送る", "今週", { priority: 3, due: "2026-12-12", rrule: "FREQ=YEARLY" }),
  mk(6, "電池のストック", "今週", { due: "2026-12-03" }),
  mk(7, "ゴミ袋を買う", "今週", { due: "2026-12-03" }),
  mk(8, "ティッシュ", "今週", { due: "2026-12-03" }),
  mk(9, "新しいフライパン", "未定", { priority: 4 }),
  mk(10, "カレンダーを買う", "未定", { progress: 100, due: "2026-12-01" }),
];
const ev = (id: string, title: string, date: string, extra: Partial<ShownEvent> = {}): ShownEvent => ({ id, project: "買い物", color: "#16a765", title, date, allDay: true, ...extra });
const EVENTS: ShownEvent[] = [
  ev("a", "町内会の集まり", "2026-12-03"),
  ev("b", "スーパーの特売", "2026-12-03", { allDay: false, startTime: "10:00", endTime: "11:30", location: "駅前のスーパー" }),
  ev("c", "歯医者", "2026-12-07", { allDay: false, startTime: "15:30", endTime: "16:30" }),
  ev("d", "家族の誕生日", "2026-12-18"),
];

function Frame({ events = EVENTS, eventsNote, section = null, initialSelected }: { events?: ShownEvent[]; eventsNote?: string; section?: string | null; initialSelected?: string }) {
  const [list, setList] = useState(TASKS);
  const [sec, setSec] = useState<string | null>(section);
  const [month, setMonth] = useState(monthOf(TODAY));
  const [note, setNote] = useState<string | null>(null);
  const patch = (t: Task, p: TaskPatch) =>
    setList((cur) => cur.map((x) => (x.no === t.no ? ({ ...x, ...Object.fromEntries(Object.entries(p).map(([k, v]) => [k, v === null ? undefined : v])) } as Task) : x)));
  return (
    <AppShell
      sidebar={<Sidebar active={{ kind: "project", name: "買い物" }} counts={counts} projects={projects} syncState="synced" lastSyncedAt="09:41" />}
      syncState="synced"
      fill
    >
      <ProjectView project="買い物" tasks={list} sections={sections} today={TODAY} mode="calendar" onMode={() => undefined} />
      <CalendarPane
        project="買い物"
        section={sec}
        onSection={setSec}
        tasks={list}
        events={events}
        eventsNote={eventsNote}
        month={month}
        onMonth={setMonth}
        today={TODAY}
        weekStart="mon"
        onOpenTask={(no) => setNote(`タスク ${no} を開く`)}
        onToggleDone={(t, done) => patch(t, { progress: done ? 100 : 0 })}
        onPatch={patch}
        initialSelected={initialSelected}
      />
      {note && <Toast text={note} actionLabel="閉じる" onAction={() => setNote(null)} onClose={() => setNote(null)} />}
    </AppShell>
  );
}

const meta = { title: "Views/Calendar", parameters: { layout: "fullscreen" } } satisfies Meta;
export default meta;
type Story = StoryObj<typeof meta>;

export const Month: Story = {
  name: "月",
  render: () => <Frame />,
};

export const DaySelected: Story = {
  name: "日を選んだ",
  // A day with a multi-day task (12-08 to 12-10) is chosen, unlike 「月」 where today (four tasks, two events) is.
  render: () => <Frame initialSelected="2026-12-09" />,
};

export const NoEvents: Story = {
  name: "予定なし",
  render: () => <Frame events={[]} eventsNote="「買い物」のカレンダーにはログインが必要です" />,
};

export const BySection: Story = {
  name: "セクションで絞る",
  render: () => <Frame section="今週" />,
};

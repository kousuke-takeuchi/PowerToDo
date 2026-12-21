import type { Meta, StoryObj } from "@storybook/react-vite";
import { useState } from "react";
import { applyPatch, emptyDay } from "../app/journal";
import { counts, projects } from "../mock/data";
import { JOURNAL_AUTO, JOURNAL_DAYS, JOURNAL_EVENTS, JOURNAL_HEALTH, JOURNAL_RATING_DAYS, JOURNAL_TODAY, JOURNAL_TOMORROW_EVENTS } from "../mock/journal";
import type { JournalDay } from "../types/model";
import { AppShell } from "./AppShell";
import { DailyReport, type DailyReportProps } from "./DailyReport";
import { Sidebar } from "./Sidebar";

/** The page inside the app shell with the sidebar, keeping the edits in state as the app does. */
function Frame(props: Partial<DailyReportProps>) {
  const [date, setDate] = useState(JOURNAL_TODAY);
  const [edits, setEdits] = useState<Record<string, JournalDay>>({});
  const days = props.days ?? [...JOURNAL_RATING_DAYS, ...JOURNAL_DAYS];
  const base = days.find((d) => d.date === date) ?? emptyDay(date);
  const day = edits[date] ?? base;
  return (
    <AppShell
      sidebar={<Sidebar active={{ kind: "journal" }} counts={counts} projects={projects} syncState="synced" lastSyncedAt="09:41" onProductivity={() => undefined} onJournal={() => undefined} />}
      syncState="synced"
      fill
      fullWidth
    >
      <DailyReport
        today={JOURNAL_TODAY}
        date={date}
        day={day}
        days={days}
        auto={JOURNAL_AUTO}
        autoFailed={false}
        health={JOURNAL_HEALTH}
        events={JOURNAL_EVENTS}
        tomorrowEvents={JOURNAL_TOMORROW_EVENTS}
        onDate={setDate}
        onSave={(p) => setEdits((e) => ({ ...e, [date]: applyPatch(day, p) }))}
        onBlur={() => undefined}
        {...props}
      />
    </AppShell>
  );
}

const meta = {
  title: "Views/DailyReport",
  component: Frame,
  parameters: { layout: "fullscreen" },
  decorators: [
    (Story) => (
      <div style={{ width: 1440, height: 900 }}>
        <Story />
      </div>
    ),
  ],
} satisfies Meta<typeof Frame>;
export default meta;
type Story = StoryObj<typeof meta>;

export const Day: Story = { name: "D-21 日報", args: { initialMode: "day" } };
export const ByDate: Story = { name: "D-21b 日報の一覧 (日付ごと)", args: { initialMode: "byDate", days: JOURNAL_DAYS } };
export const ByItem: Story = { name: "D-21c 日報の一覧 (項目ごと)", args: { initialMode: "byItem", days: JOURNAL_DAYS } };
export const Empty: Story = { name: "D-21 日報 (書いていない日)", args: { initialMode: "day", days: [], auto: { done: [], points: null, tomorrow: [] }, health: null, events: [], tomorrowEvents: [] } };

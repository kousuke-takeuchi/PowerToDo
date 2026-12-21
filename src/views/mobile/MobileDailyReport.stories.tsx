import { useState } from "react";
import type { Meta, StoryObj } from "@storybook/react-vite";
import { applyPatch, emptyDay } from "../../app/journal";
import { JOURNAL_AUTO, JOURNAL_DAYS, JOURNAL_EVENTS, JOURNAL_HEALTH, JOURNAL_RATING_DAYS, JOURNAL_TODAY, JOURNAL_TOMORROW_EVENTS } from "../../mock/journal";
import type { JournalDay } from "../../types/model";
import type { DailyReportProps } from "../DailyReport";
import { MobileDailyReport } from "./MobileDailyReport";

// invented data only (src/mock/journal.ts). M-25 is a long page: the frame is 390x1560 as in the design.
function Frame(props: Partial<DailyReportProps> & { tall?: boolean }) {
  const { tall, ...rest } = props;
  const [date, setDate] = useState(JOURNAL_TODAY);
  const [edits, setEdits] = useState<Record<string, JournalDay>>({});
  const days = rest.days ?? [...JOURNAL_RATING_DAYS, ...JOURNAL_DAYS];
  const day = edits[date] ?? days.find((d) => d.date === date) ?? emptyDay(date);
  return (
    <div style={{ position: "relative", width: 390, height: tall ? 1560 : 844, overflow: "hidden", background: "var(--color-bg)", fontFamily: "var(--font-body)" }}>
      <MobileDailyReport
        contained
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
        onBack={() => undefined}
        {...rest}
      />
    </div>
  );
}

const meta = {
  title: "Views/Mobile/DailyReport",
  component: Frame,
  parameters: { layout: "fullscreen" },
  globals: { viewport: { value: "mobile", isRotated: false } },
} satisfies Meta<typeof Frame>;
export default meta;
type Story = StoryObj<typeof meta>;

export const Day: Story = { name: "M-25 日報", args: { initialMode: "day", tall: true } };
export const ByDate: Story = { name: "M-25b 日報の一覧 (日付ごと)", args: { initialMode: "byDate", days: JOURNAL_DAYS } };
export const ByItem: Story = { name: "M-25c 日報の一覧 (項目ごと)", args: { initialMode: "byItem", days: JOURNAL_DAYS } };

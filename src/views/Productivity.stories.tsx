import { useState } from "react";
import type { Meta, StoryObj } from "@storybook/react-vite";
import { fn } from "storybook/test";
import { Productivity } from "./Productivity";
import type { ProductivitySettings, ProductivitySummary } from "../types/model";

// invented data only
const TODAY = "2026-12-14";
const colors = { 仕事: "var(--color-priority-3)", 買い物: "var(--color-priority-2)", 家のこと: "var(--color-success)", 読書: "var(--color-priority-4)" };
const day = (start: string, parts: [string, number][]) => ({ start, total: parts.reduce((n, p) => n + p[1], 0), byProject: parts });

const summary: ProductivitySummary = {
  since: "2026-10-01",
  totalDone: 214,
  today: 3,
  week: 18,
  dailyStreak: { current: 4, best: 12, bestFrom: "2026-11-02", bestTo: "2026-11-13" },
  weeklyStreak: { current: 2, best: 3, bestFrom: "2026-11-02", bestTo: "2026-11-16" },
  last7: [
    day("2026-12-14", [["仕事", 1], ["買い物", 2]]),
    day("2026-12-13", [["家のこと", 1]]),
    day("2026-12-12", [["仕事", 3], ["買い物", 1], ["家のこと", 1], ["読書", 1]]),
    day("2026-12-11", [["仕事", 4], ["家のこと", 1]]),
    day("2026-12-10", [["仕事", 5], ["買い物", 1], ["読書", 1]]),
    day("2026-12-09", [["仕事", 2], ["買い物", 1], ["家のこと", 1]]),
    day("2026-12-08", [["仕事", 3], ["家のこと", 2]]),
  ],
  last4: [
    day("2026-12-14", [["仕事", 12], ["買い物", 4], ["家のこと", 2]]),
    day("2026-12-07", [["仕事", 14], ["買い物", 6], ["家のこと", 5], ["読書", 2]]),
    day("2026-11-30", [["仕事", 9], ["買い物", 3], ["家のこと", 4]]),
    day("2026-11-23", [["仕事", 18], ["買い物", 5], ["家のこと", 3], ["読書", 1]]),
  ],
  karma: {
    points: 812,
    level: 2,
    levelName: "新米",
    nextName: "中級者",
    toNext: 1688,
    trend: [["2026-12-08", 700], ["2026-12-09", 722], ["2026-12-10", 752], ["2026-12-11", 752], ["2026-12-12", 782], ["2026-12-13", 782], ["2026-12-14", 812]],
    updates: [["2026-12-14", 812, 30], ["2026-12-12", 782, 30], ["2026-12-10", 752, 30], ["2026-12-09", 722, 22], ["2026-12-08", 700, -30]],
  },
};
const settings: ProductivitySettings = { karma: true, dailyGoal: 5, weeklyGoal: 25, celebrate: true, daysOff: [6, 7], vacation: false };

const meta = {
  title: "Views/Productivity",
  component: Productivity,
  parameters: { layout: "fullscreen" },
  args: { open: true, summary, settings, projectColors: colors, today: TODAY, onChangeSettings: fn(), onClose: fn() },
  decorators: [
    (Story) => (
      <div style={{ position: "relative", width: "100%", height: 900, background: "var(--color-bg)" }}>
        <div style={{ position: "absolute", inset: 0, pointerEvents: "none" }}>
          <Story />
        </div>
      </div>
    ),
  ],
} satisfies Meta<typeof Productivity>;
export default meta;
type Story = StoryObj<typeof meta>;

export const Day: Story = { name: "1日" };
export const Week: Story = { name: "1週間", args: { initialTab: "week" } };
export const Karma: Story = { name: "カルマ", args: { initialTab: "karma" } };
export const Settings: Story = { name: "設定", args: { initialPane: "settings" } };
export const Levels: Story = { name: "カルマ レベル", args: { initialPane: "levels" } };
export const KarmaOff: Story = { name: "カルマを使用しない", args: { summary: { ...summary, karma: null }, settings: { ...settings, karma: false } } };

/** The settings change at once, as in the app. */
export const SettingsInteractive: Story = {
  name: "設定を変える",
  render: (args) => {
    const [s, setS] = useState(args.settings);
    return <Productivity {...args} settings={s} onChangeSettings={(n) => { setS(n); args.onChangeSettings(n); }} initialPane="settings" />;
  },
};

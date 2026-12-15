import { useState } from "react";
import type { Meta, StoryObj } from "@storybook/react-vite";
import { fn } from "storybook/test";
import { Productivity } from "./Productivity";
import { PRODUCTIVITY_COLORS, PRODUCTIVITY_SETTINGS, PRODUCTIVITY_SUMMARY, PRODUCTIVITY_TODAY } from "../mock/productivity";

const TODAY = PRODUCTIVITY_TODAY;
const colors = PRODUCTIVITY_COLORS;
const summary = PRODUCTIVITY_SUMMARY;
const settings = PRODUCTIVITY_SETTINGS;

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
export const LevelsBreakdown: Story = { name: "カルマ レベル (内訳)", args: { initialPane: "levels", initialOpenDays: ["2026-12-13"] } };
export const KarmaOff: Story = { name: "カルマを使用しない", args: { summary: { ...summary, karma: null }, settings: { ...settings, karma: false } } };

/** The settings change at once, as in the app. */
export const SettingsInteractive: Story = {
  name: "設定を変える",
  render: (args) => {
    const [s, setS] = useState(args.settings);
    return <Productivity {...args} settings={s} onChangeSettings={(n) => { setS(n); args.onChangeSettings(n); }} initialPane="settings" />;
  },
};

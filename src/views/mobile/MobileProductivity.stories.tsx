import { useState } from "react";
import type { Meta, StoryObj } from "@storybook/react-vite";
import { fn } from "storybook/test";
import { projects as mockProjects } from "../../mock/data";
import { PRODUCTIVITY_COLORS, PRODUCTIVITY_SETTINGS, PRODUCTIVITY_SUMMARY, PRODUCTIVITY_TODAY } from "../../mock/productivity";
import { MobileProductivity, type MobileProductivityProps } from "./MobileProductivity";

// 幅 390x844 (Screens/Mobile と同じ)。invented data only (src/mock/productivity.ts)。
const meta = {
  title: "Views/Mobile/Productivity",
  parameters: { layout: "fullscreen" },
  globals: { viewport: { value: "mobile", isRotated: false } },
  decorators: [
    (Story) => (
      <div style={{ position: "relative", width: 390, height: 844, overflow: "hidden", background: "var(--color-bg-hover)", fontFamily: "var(--font-body)" }}>
        <Story />
      </div>
    ),
  ],
} satisfies Meta;
export default meta;
type Story = StoryObj<typeof meta>;

// The bars are coloured by project: the mock projects take the names and colours of the summary.
const projects = Object.entries(PRODUCTIVITY_COLORS).map(([name, color]) => ({ ...mockProjects[0], name, color, inbox: false }));

const base: MobileProductivityProps = {
  open: true,
  summary: PRODUCTIVITY_SUMMARY,
  settings: PRODUCTIVITY_SETTINGS,
  projects,
  today: PRODUCTIVITY_TODAY,
  onSettingsChange: fn(),
  onClose: fn(),
};

export const Day: Story = { name: "M-19 生産性 (1日)", render: () => <MobileProductivity {...base} /> };
export const Week: Story = { name: "M-19b 生産性 (1週間)", render: () => <MobileProductivity {...base} initialTab="week" /> };
export const Karma: Story = { name: "M-19c 生産性 (カルマ)", render: () => <MobileProductivity {...base} initialTab="karma" /> };
export const Settings: Story = {
  name: "M-20 生産性の設定",
  render: () => {
    const [s, setS] = useState(base.settings);
    return <MobileProductivity {...base} settings={s} onSettingsChange={setS} initialPane="settings" />;
  },
};
export const Levels: Story = { name: "M-21 カルマ レベル", render: () => <MobileProductivity {...base} initialPane="levels" /> };
export const LevelsBreakdown: Story = { name: "M-21b カルマ レベル (内訳)", render: () => <MobileProductivity {...base} initialPane="levels" initialOpenDays={["2026-12-14"]} /> };
export const Rules: Story = { name: "M-21 点の決まり", render: () => <MobileProductivity {...base} initialPane="levels" initialRules /> };

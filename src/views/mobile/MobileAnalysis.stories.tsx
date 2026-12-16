import type { Meta, StoryObj } from "@storybook/react-vite";
import { fn } from "storybook/test";
import { HEALTH_DAYS, HEALTH_TODAY } from "../../mock/health";
import { MobileAnalysis, type MobileAnalysisProps } from "./MobileAnalysis";

// 幅 390x844 (Screens/Mobile と同じ)。invented data only (src/mock/health.ts)。
const meta = {
  title: "Views/Mobile/Analysis",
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

const base: MobileAnalysisProps = {
  open: true,
  status: "unnecessary",
  days: HEALTH_DAYS,
  today: HEALTH_TODAY,
  weekStart: "mon",
  onAllow: () => new Promise(() => undefined),
  onClose: fn(),
};

export const Analysis: Story = { name: "M-22 分析", render: () => <MobileAnalysis {...base} /> };
export const Items: Story = { name: "M-22b 分析 (項目ごと)", render: () => <MobileAnalysis {...base} initialScroll="items" /> };
export const Permission: Story = { name: "M-23 ヘルスケアの許可", render: () => <MobileAnalysis {...base} status="shouldRequest" days={[]} /> };

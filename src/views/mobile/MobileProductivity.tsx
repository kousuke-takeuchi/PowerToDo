import { useEffect, useState } from "react";
import { Check, ChevronLeft, Info, X } from "lucide-react";
import { toggleDayOff, WEEKDAYS } from "../../app/productivity";
import { Glass } from "../../components/Glass";
import { Switch } from "../../components/Switch";
import type { Project, ProductivitySettings, ProductivitySummary } from "../../types/model";
import { BottomSheet, SheetCard, sheetRound } from "./BottomSheet";
import { GoalField, LevelsPane, SummaryBody, type ProductivityTab } from "../productivityParts";

export type MobileProductivityPane = "summary" | "settings" | "levels";

export type MobileProductivityProps = {
  open: boolean;
  /** null while it is being read. */
  summary: ProductivitySummary | null;
  settings: ProductivitySettings;
  projects: Project[];
  today: string;
  /** A settings change is saved at once (no save button). */
  onSettingsChange(s: ProductivitySettings): void;
  onClose(): void;
  /** Stories: where the sheet starts. */
  initialPane?: MobileProductivityPane;
  initialTab?: ProductivityTab;
  /** Stories: the points rule opens at once. */
  initialRules?: boolean;
  /** Stories: days of 「前回の更新」 whose breakdown starts open. */
  initialOpenDays?: string[];
};

const roundButton = (label: string, onClick: () => void, icon: React.ReactNode, accent = false) => {
  const button = (
    <button type="button" aria-label={label} onClick={onClick} style={{ ...sheetRound, background: accent ? "var(--color-accent)" : "none", color: accent ? "#FFFFFF" /* white on accent */ : "var(--color-text-primary)" }}>
      {icon}
    </button>
  );
  return accent ? button : <Glass radius={18} style={{ flex: "0 0 auto" }}>{button}</Glass>;
};

const line: React.CSSProperties = { display: "flex", alignItems: "center", gap: "var(--space-3)", minHeight: 52, padding: "0 16px", fontSize: 16 };
const note: React.CSSProperties = { padding: "0 16px", fontSize: 13, lineHeight: "19px", color: "var(--color-text-secondary)" };
const groupLabel: React.CSSProperties = { padding: "0 16px", fontSize: 14, lineHeight: "20px", fontWeight: 600, color: "var(--color-text-secondary)" };

function Line({ label, children }: { label: string; children: React.ReactNode }) {
  return (
    <div style={line}>
      <span style={{ flex: 1 }}>{label}</span>
      {children}
    </div>
  );
}

/** M-20: cards on the sheet's grey ground. A change is saved at once; a goal is saved on blur or Enter (GoalField). */
function Settings({ settings, onChange }: { settings: ProductivitySettings; onChange(s: ProductivitySettings): void }) {
  const set = (patch: Partial<ProductivitySettings>) => onChange({ ...settings, ...patch });
  return (
    <>
      <SheetCard>
        <Line label="カルマを使用">
          <Switch ariaLabel="カルマを使用" checked={settings.karma} onChange={(v) => set({ karma: v })} />
        </Line>
      </SheetCard>
      <div style={groupLabel}>ゴールを設定</div>
      <SheetCard>
        <Line label="1日のゴール">
          <GoalField plain label="1日のゴール" value={settings.dailyGoal} max={99} onChange={(n) => set({ dailyGoal: n })} />
        </Line>
        <Line label="1週間のゴール">
          <GoalField plain label="1週間のゴール" value={settings.weeklyGoal} max={999} onChange={(n) => set({ weeklyGoal: n })} />
        </Line>
      </SheetCard>
      <SheetCard>
        <Line label="目標達成のお祝い">
          <Switch ariaLabel="目標達成のお祝い" checked={settings.celebrate} onChange={(v) => set({ celebrate: v })} />
        </Line>
      </SheetCard>
      <div style={note}>1日と1週間のタスクの目標達成をお祝いする。</div>
      <div style={groupLabel}>休日</div>
      <div style={{ height: 52, borderRadius: 26, background: "var(--color-sheet-card)", display: "flex", overflow: "hidden" }}>
        {WEEKDAYS.map((w, i) => {
          const on = settings.daysOff.includes(i + 1);
          return (
            <button
              key={w}
              type="button"
              aria-pressed={on}
              onClick={() => set({ daysOff: toggleDayOff(settings.daysOff, i + 1) })}
              style={{ flex: 1, border: 0, padding: 0, fontFamily: "var(--font-body)", fontSize: 16, fontWeight: 600, cursor: "pointer", background: on ? "var(--color-accent)" : "transparent", color: on ? "#FFFFFF" /* white on accent */ : "var(--color-text-primary)" }}
            >
              {w}
            </button>
          );
        })}
      </div>
      <div style={note}>休日の間はデイリー ストリークが停止します。</div>
      <SheetCard>
        <Line label="バケーション モード">
          <Switch ariaLabel="バケーション モード" checked={settings.vacation} onChange={(v) => set({ vacation: v })} />
        </Line>
      </SheetCard>
      <div style={note}>バケーション モードがオンの間は、ゴールを達成しなくてもストリークやカルマに影響しません。</div>
      <div style={note}>この設定はほかの端末と共有します。</div>
    </>
  );
}

/** The points rule of PowerToDo (the same as the tables in docs/03-desktop.md 「点の決まり」); Todoist's own rule differs. */
const PER_COMPLETION: [string, string][] = [
  ["完了", "1 点"],
  ["重さ", "重さの値 (未設定は 1 点)"],
  ["期限内 (期限日以前に完了)", "1 点 (期限が無いタスクは付きません)"],
  ["見積もり", "30 分ごとに 1 点 (最大 4 点)"],
];
const PER_DAY: [string, string][] = [
  ["1日のゴールを達成した日", "+5 点"],
  ["1週間のゴールを達成した週", "+20 点 (週の最後の日に付きます)"],
  ["期限を 4 日以上過ぎた未完了のタスクがある日", "-30 点 (1日に 1 回まで)"],
];

function RuleCard({ label, rows }: { label: string; rows: [string, string][] }) {
  return (
    <SheetCard label={label}>
      {rows.map(([name, value]) => (
        <div key={name} style={{ ...line, minHeight: 48, padding: "8px 16px", fontSize: 15 }}>
          <span style={{ flex: 1 }}>{name}</span>
          <span style={{ color: "var(--color-text-secondary)", textAlign: "right" }}>{value}</span>
        </div>
      ))}
    </SheetCard>
  );
}

function Rules() {
  return (
    <>
      <div style={groupLabel}>1 回の完了で付く点</div>
      <RuleCard label="完了の点" rows={PER_COMPLETION} />
      <div style={groupLabel}>日と週の点</div>
      <RuleCard label="日と週の点" rows={PER_DAY} />
      <div style={note}>ゴールを 0 にすると、そのゴールの達成の点は付きません。休日の完了には点が付かず、減点もしません。点は記録から毎回計算し、0 点より小さくなりません。</div>
    </>
  );
}

/**
 * M-19 / M-20 / M-21 生産性 (D-19 の iPhone 版)。一つのシートの中で、集計 (1日 / 1週間 / カルマ)、設定、カルマ レベルを切り替える。
 * 「ⓘ」は PowerToDo の点の決まりを小さなシートで開く。設定は変えるたびに保存する。集計の取得は親 (MobileMain) の仕事。
 */
export function MobileProductivity({ open, summary, settings, projects, today, onSettingsChange, onClose, initialPane = "summary", initialTab = "day", initialRules = false, initialOpenDays }: MobileProductivityProps) {
  const [pane, setPane] = useState<MobileProductivityPane>(initialPane);
  const [tab, setTab] = useState<ProductivityTab>(initialTab);
  const [rules, setRules] = useState(initialRules);
  // Each time it opens: the first page.
  useEffect(() => {
    if (open) {
      setPane(initialPane);
      setTab(initialTab);
      setRules(initialRules);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open]);

  const karma = summary?.karma ?? null;
  const shownPane = pane === "levels" && !karma ? "summary" : pane;
  const back = () => setPane("summary");
  const colors = Object.fromEntries(projects.map((x) => [x.name, x.color]));

  let title = "生産性";
  let leading: React.ReactNode;
  let trailing: React.ReactNode;
  let body: React.ReactNode = null;
  if (shownPane === "settings") {
    leading = roundButton("戻る", back, <X size={18} />);
    body = <Settings settings={settings} onChange={onSettingsChange} />;
  } else if (shownPane === "levels" && karma) {
    title = "カルマ レベル";
    leading = roundButton("戻る", back, <ChevronLeft size={18} />);
    trailing = roundButton("点の決まり", () => setRules(true), <Info size={18} />);
    body = (
      <LevelsPane karma={karma} today={today} gutter={0} initialOpenDays={initialOpenDays} />
    );
  } else {
    leading = (
      <Glass radius={18} style={{ flex: "0 0 auto" }}>
        <button type="button" onClick={() => setPane("settings")} style={{ height: 36, padding: "0 14px", border: 0, borderRadius: 18, background: "none", color: "var(--color-text-primary)", fontFamily: "var(--font-body)", fontSize: 15, fontWeight: 500, cursor: "pointer" }}>
          設定
        </button>
      </Glass>
    );
    trailing = roundButton("閉じる", onClose, <Check size={18} />, true);
    if (summary) {
      body = (
        <SummaryBody summary={summary} settings={settings} projectColors={colors} tab={tab} onTab={setTab} onEditGoals={() => setPane("settings")} onOpenLevels={() => setPane("levels")} gutter={0} compact />
      );
    }
  }

  return (
    <>
      <BottomSheet fill size="large" open={open} title={title} ground={shownPane === "settings" ? "grey" : "card"} onClose={onClose} leading={leading} trailing={trailing}>
        {body}
      </BottomSheet>
      <BottomSheet fill open={open && rules} title="点の決まり" onClose={() => setRules(false)}>
        <Rules />
      </BottomSheet>
    </>
  );
}

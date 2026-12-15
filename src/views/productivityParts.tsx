import { useEffect, useId, useState } from "react";
import { ChevronDown, ChevronRight, ChevronUp, Medal, Trophy } from "lucide-react";
import { isImeKey } from "../app/keys";
import { agoLabel, barLabel, barMax, bestLine, clampGoal, itemLabel, itemPoints, jaDate, LEVELS, levelLine, levelProgress, levelRange, nextLevelLine, partsLine, ringFraction, signed, toggleDayOff, WEEKDAYS } from "../app/productivity";
import { Segmented } from "../components/Segmented";
import { Switch } from "../components/Switch";
import type { Bar, Karma, ProductivitySettings, ProductivitySummary } from "../types/model";

/** The pieces of the productivity screens that the desktop dialog (Productivity) and the iPhone sheet (MobileProductivity) share. */

export const link: React.CSSProperties = { border: 0, background: "none", padding: 0, fontFamily: "var(--font-body)", fontSize: 14, lineHeight: "20px", fontWeight: 500, color: "var(--color-accent)", cursor: "pointer", textAlign: "left" };

export function Section({ title, children }: { title: string; children: React.ReactNode }) {
  return (
    <section style={{ display: "flex", flexDirection: "column", gap: "var(--space-3)", padding: "18px 0 16px", borderBottom: "1px solid var(--color-border)" }}>
      <h3 style={{ margin: 0, fontSize: 14, lineHeight: "20px", fontWeight: 600, color: "var(--color-text-secondary)" }}>{title}</h3>
      {children}
    </section>
  );
}

export function Ring({ fraction, color = "var(--color-accent)", children }: { fraction: number; color?: string; children?: React.ReactNode }) {
  const r = 28;
  const c = 2 * Math.PI * r;
  return (
    <div aria-hidden style={{ position: "relative", flex: "0 0 auto", width: 66, height: 66, color: "var(--color-text-muted)", display: "grid", placeItems: "center" }}>
      <svg viewBox="0 0 66 66" width={66} height={66} style={{ position: "absolute", inset: 0 }}>
        <circle cx={33} cy={33} r={r} fill="none" stroke="var(--color-border)" strokeWidth={5} />
        <circle cx={33} cy={33} r={r} fill="none" stroke={color} strokeWidth={5} strokeLinecap="round" strokeDasharray={`${c * fraction} ${c}`} transform="rotate(-90 33 33)" />
      </svg>
      {children}
    </div>
  );
}

export function Bars({ bars, kind, goal, colors, labelWidth = 64 }: { bars: Bar[]; kind: "day" | "week"; goal: number; colors: Record<string, string>; labelWidth?: number }) {
  const max = barMax(bars, goal);
  const LABEL = labelWidth;
  return (
    <div style={{ position: "relative", display: "flex", flexDirection: "column", gap: 6 }}>
      {bars.map((b) => (
        <div key={b.start} style={{ display: "flex", alignItems: "center", gap: 8, height: 16, fontSize: 13 }}>
          <div style={{ flex: `0 0 ${LABEL}px`, boxSizing: "border-box", borderLeft: "1px solid var(--color-border)", paddingLeft: 8, whiteSpace: "nowrap" }}>{barLabel(b, kind)}</div>
          <div style={{ flex: 1, minWidth: 0 }}>
            <div style={{ display: "flex", width: `${(b.total / max) * 100}%`, height: 10, borderRadius: 5, overflow: "hidden" }}>
              {b.byProject.map(([name, n]) => (
                <div key={name} style={{ flex: n, background: colors[name] ?? "var(--color-priority-4)" }} />
              ))}
            </div>
          </div>
        </div>
      ))}
      {goal > 0 && (
        <div aria-hidden style={{ position: "absolute", top: -4, bottom: -4, left: LABEL + 8, right: 0, pointerEvents: "none" }}>
          <div style={{ position: "absolute", top: 0, bottom: 0, left: `${(goal / max) * 100}%`, width: 2, background: "#B5B5B5" /* 目標の線 (デザインの固定のグレー) */ }} />
        </div>
      )}
    </div>
  );
}

export function GoalSection({ title, count, goal, message, icon, onEdit }: { title: string; count: number; goal: number; message: string; icon: React.ReactNode; onEdit(): void }) {
  return (
    <Section title={title}>
      <div style={{ display: "flex", alignItems: "center", gap: "var(--space-3)" }}>
        <div style={{ flex: 1, minWidth: 0, display: "flex", flexDirection: "column", gap: 4 }}>
          <div style={{ fontSize: 21, lineHeight: "30px" }}>
            <b>{count}/{goal}</b> 件のタスク
          </div>
          <div style={{ fontSize: 14, lineHeight: "21px" }}>{message}</div>
          <div style={{ marginTop: 10 }}>
            <button type="button" style={link} onClick={onEdit}>
              ゴールを編集
            </button>
          </div>
        </div>
        <Ring fraction={ringFraction(count, goal)}>{icon}</Ring>
      </div>
    </Section>
  );
}

export function StreakSection({ title, value, unit, best, bestUnit }: { title: string; value: number; unit: string; best: ProductivitySummary["dailyStreak"]; bestUnit: "日間" | "週間" }) {
  return (
    <Section title={title}>
      <div style={{ fontSize: 21, lineHeight: "30px", fontWeight: 700 }}>
        {value} <span style={{ fontWeight: 400 }}>{unit}</span>
      </div>
      <div style={{ fontSize: 14, lineHeight: "20px" }}>{bestLine(best, bestUnit)}</div>
    </Section>
  );
}

const WEEKDAY_LETTER = (iso: string) => WEEKDAYS[(new Date(`${iso}T00:00:00Z`).getUTCDay() + 6) % 7];

export function Trend({ karma }: { karma: Karma }) {
  const pts = karma.trend;
  if (pts.length === 0) return null;
  const W = 336;
  const H = 96;
  const lo = Math.min(...pts.map((p) => p[1]));
  const hi = Math.max(...pts.map((p) => p[1]));
  const x = (i: number) => (pts.length === 1 ? W / 2 : (i / (pts.length - 1)) * (W - 24) + 12);
  const y = (v: number) => (hi === lo ? H / 2 : H - 8 - ((v - lo) / (hi - lo)) * (H - 16));
  const line = pts.map((p, i) => `${x(i)},${y(p[1])}`).join(" ");
  return (
    <div role="img" aria-label="カルマの傾向">
      <svg viewBox={`0 0 ${W} ${H}`} width="100%" style={{ display: "block", color: "var(--color-accent)" }}>
        <polygon points={`${x(0)},${H} ${line} ${x(pts.length - 1)},${H}`} fill="var(--color-accent-soft)" />
        <polyline points={line} fill="none" stroke="var(--color-accent)" strokeWidth={2} strokeLinejoin="round" strokeLinecap="round" />
      </svg>
      <div style={{ display: "flex", justifyContent: "space-between", padding: "4px 4px 0", fontSize: 12, color: "var(--color-text-muted)" }}>
        {pts.map((p) => (
          <span key={p[0]}>{WEEKDAY_LETTER(p[0])}</span>
        ))}
      </div>
    </div>
  );
}

export function LevelMark({ level, size = 28 }: { level: number; size?: number }) {
  return (
    <span aria-hidden style={{ flex: "0 0 auto", width: size, height: size, borderRadius: size / 2, background: "var(--color-accent)", color: "#FFFFFF" /* アクセント上の白 */, display: "grid", placeItems: "center", fontSize: size * 0.42, fontWeight: 700 }}>
      {level}
    </span>
  );
}

/** `gutter`: the side margin of the rows (the iPhone sheet has its own padding). `initialOpenDays`: stories, days whose breakdown starts open. */
export function LevelsPane({ karma, today, gutter = 16, initialOpenDays = [] }: { karma: Karma; today: string; gutter?: number; initialOpenDays?: string[] }) {
  const [open, setOpen] = useState<Set<string>>(() => new Set(initialOpenDays));
  const listId = useId();
  const toggle = (date: string) =>
    setOpen((was) => {
      const next = new Set(was);
      if (next.has(date)) next.delete(date);
      else next.add(date);
      return next;
    });
  return (
    <div style={{ paddingBottom: 16 }}>
      {LEVELS.map(([, name], i) => {
        const level = i + 1;
        const current = karma.level === level;
        const above = level > karma.level; // levels not reached yet are dimmed (M-21)
        return (
          <div key={name} style={{ display: "flex", alignItems: "center", gap: 14, margin: `0 ${gutter}px`, padding: "12px 0", borderBottom: "1px solid var(--color-border)" }}>
            <span aria-hidden style={{ flex: "0 0 auto", width: 46, height: 46, borderRadius: 23, background: above ? "#E9C3BF" /* 未到達のレベルの印 (M-21 の固定色) */ : "var(--color-accent)", color: "#FFFFFF" /* アクセント上の白 */, display: "grid", placeItems: "center", fontSize: 18, fontWeight: 700 }}>{level}</span>
            <div>
              <div style={{ fontSize: 14, lineHeight: "20px", color: "var(--color-text-secondary)" }}>{levelRange(i)}</div>
              <div style={{ fontSize: 17, lineHeight: "24px" }}>{name}</div>
            </div>
            {current && <span style={{ marginLeft: "auto", fontSize: 13, fontWeight: 700 }}>現在のレベル</span>}
          </div>
        );
      })}
      <h3 style={{ margin: `22px ${gutter}px 6px`, fontSize: 15, lineHeight: "22px", fontWeight: 600, color: "var(--color-text-secondary)" }}>前回の更新</h3>
      {karma.updates.map((u) => {
        const isOpen = open.has(u.date);
        return (
          <div key={u.date}>
            <button
              type="button"
              aria-expanded={isOpen}
              aria-controls={`${listId}-${u.date}`}
              onClick={() => toggle(u.date)}
              style={{ display: "flex", alignItems: "center", width: `calc(100% - ${2 * gutter}px)`, margin: `0 ${gutter}px`, padding: "8px 0", border: 0, borderBottom: isOpen ? "none" : "1px solid var(--color-border)", background: "none", fontFamily: "var(--font-body)", color: "inherit", textAlign: "left", cursor: "pointer" }}
            >
              <span style={{ display: "block" }}>
                <span style={{ display: "block", fontSize: 18, lineHeight: "26px", fontWeight: 700 }}>{u.points}</span>
                <span style={{ display: "block", fontSize: 12, lineHeight: "17px", color: "var(--color-text-secondary)" }}>{agoLabel(u.date, today)}</span>
              </span>
              <span style={{ marginLeft: "auto", fontSize: 14, fontWeight: 600, color: u.change < 0 ? "var(--color-danger)" : "var(--color-success)" }}>{signed(u.change)}</span>
              <span style={{ marginLeft: 8, display: "grid", placeItems: "center", color: "var(--color-text-muted)" }}>{isOpen ? <ChevronUp size={16} /> : <ChevronDown size={16} />}</span>
            </button>
            {isOpen && (
              <div id={`${listId}-${u.date}`} style={{ margin: `0 ${gutter}px`, padding: "2px 0 8px 14px", borderBottom: "1px solid var(--color-border)" }}>
                {u.items.map((it, j) => {
                  const sub = partsLine(it);
                  return (
                    <div key={j} style={{ display: "flex", alignItems: "flex-start", padding: "6px 0" }}>
                      <div>
                        <div style={{ fontSize: 14, lineHeight: "20px" }}>{itemLabel(it)}</div>
                        {sub && <div style={{ fontSize: 12, lineHeight: "17px", color: "var(--color-text-secondary)" }}>{sub}</div>}
                      </div>
                      <div style={{ marginLeft: "auto", paddingLeft: 12, fontSize: 14, lineHeight: "20px", fontWeight: 600, color: it.points < 0 ? "var(--color-danger)" : "var(--color-text-primary)" }}>{itemPoints(it.points)}</div>
                    </div>
                  );
                })}
              </div>
            )}
          </div>
        );
      })}
    </div>
  );
}

const groupLabel: React.CSSProperties = { margin: "18px 0 0", fontSize: 15, lineHeight: "22px", fontWeight: 600, color: "var(--color-text-secondary)" };

export function SettingsRow({ label, desc, children }: { label: string; desc?: string; children: React.ReactNode }) {
  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 4, padding: "12px 0", borderBottom: "1px solid var(--color-border)" }}>
      <div style={{ display: "flex", alignItems: "center", gap: "var(--space-3)", minHeight: 32 }}>
        <span style={{ flex: 1, fontSize: 14, fontWeight: 600 }}>{label}</span>
        {children}
      </div>
      {desc && <div style={{ fontSize: 13, lineHeight: "19px", color: "var(--color-text-secondary)" }}>{desc}</div>}
    </div>
  );
}

/** The typed text stays here; the goal is saved on blur or Enter (no save button), so a half-typed number is never saved. */
export function GoalField({ label, value, max, onChange, plain = false }: { label: string; value: number; max: number; onChange(n: number): void; /** The iPhone look (M-20): no border, no background, grey text. */ plain?: boolean }) {
  const [text, setText] = useState(String(value));
  useEffect(() => setText(String(value)), [value]);
  const commit = () => {
    const n = clampGoal(text, max);
    setText(String(n));
    if (n !== value) onChange(n);
  };
  return (
    <input
      type="number"
      aria-label={label}
      min={0}
      max={max}
      value={text}
      onChange={(e) => setText(e.target.value)}
      onBlur={commit}
      onKeyDown={(e) => {
        if (e.key === "Enter" && !isImeKey(e)) e.currentTarget.blur();
      }}
      style={plain ? { width: 72, boxSizing: "border-box", padding: 0, border: 0, outline: "none", background: "transparent", color: "var(--color-text-secondary)", fontFamily: "var(--font-body)", fontSize: 16, textAlign: "right" } : { width: 72, boxSizing: "border-box", padding: "6px 8px", borderRadius: 6, border: "1px solid var(--color-border)", background: "var(--color-bg)", color: "var(--color-text-primary)", fontFamily: "var(--font-body)", fontSize: 14, textAlign: "right" }}
    />
  );
}

export function SettingsPane({ settings, onChange }: { settings: ProductivitySettings; onChange(s: ProductivitySettings): void }) {
  const set = (patch: Partial<ProductivitySettings>) => onChange({ ...settings, ...patch });
  return (
    <div style={{ padding: "0 16px 16px" }}>
      <SettingsRow label="カルマを使用">
        <Switch ariaLabel="カルマを使用" checked={settings.karma} onChange={(v) => set({ karma: v })} />
      </SettingsRow>
      <div style={groupLabel}>ゴールを設定</div>
      <SettingsRow label="1日のゴール">
        <GoalField label="1日のゴール" value={settings.dailyGoal} max={99} onChange={(n) => set({ dailyGoal: n })} />
      </SettingsRow>
      <SettingsRow label="1週間のゴール">
        <GoalField label="1週間のゴール" value={settings.weeklyGoal} max={999} onChange={(n) => set({ weeklyGoal: n })} />
      </SettingsRow>
      <div style={{ height: 8 }} />
      <SettingsRow label="目標達成のお祝い" desc="1日と1週間のタスクの目標達成をお祝いする。">
        <Switch ariaLabel="目標達成のお祝い" checked={settings.celebrate} onChange={(v) => set({ celebrate: v })} />
      </SettingsRow>
      <div style={groupLabel}>休日</div>
      <div style={{ padding: "8px 0 12px", borderBottom: "1px solid var(--color-border)", display: "flex", flexDirection: "column", gap: 8 }}>
        <div style={{ display: "flex", gap: 6 }}>
          {WEEKDAYS.map((w, i) => {
            const on = settings.daysOff.includes(i + 1);
            return (
              <button
                key={w}
                type="button"
                aria-pressed={on}
                onClick={() => set({ daysOff: toggleDayOff(settings.daysOff, i + 1) })}
                style={{ flex: 1, height: 36, borderRadius: 8, border: 0, fontFamily: "var(--font-body)", fontSize: 14, cursor: "pointer", background: on ? "var(--color-accent)" : "var(--color-bg-hover)", color: on ? "#FFFFFF" /* アクセント上の白 */ : "var(--color-text-primary)" }}
              >
                {w}
              </button>
            );
          })}
        </div>
        <div style={{ fontSize: 13, lineHeight: "19px", color: "var(--color-text-secondary)" }}>休日の間はデイリー ストリークが停止します。</div>
      </div>
      <SettingsRow label="バケーション モード" desc="バケーション モードがオンの間は、ゴールを達成しなくてもストリークやカルマに影響しません。">
        <Switch ariaLabel="バケーション モード" checked={settings.vacation} onChange={(v) => set({ vacation: v })} />
      </SettingsRow>
      <div style={{ paddingTop: 12, fontSize: 13, lineHeight: "19px", color: "var(--color-text-secondary)" }}>この設定はほかの端末と共有します。</div>
    </div>
  );
}

export type ProductivityTab = "day" | "week" | "karma";

/**
 * The summary page: the level line, the tabs (1日 / 1週間 / カルマ) and the tab's sections. `gutter` is the side margin
 * (the iPhone sheet has its own padding); `compact` is the iPhone's tighter karma level button (M-19); it no longer sets bar label widths.
 * The caller keeps the tab, so a tab can be chosen from outside (stories).
 */
export function SummaryBody({ summary, settings, projectColors, tab, onTab, onEditGoals, onOpenLevels, gutter = 16, compact = false }: { summary: ProductivitySummary; settings: ProductivitySettings; projectColors: Record<string, string>; tab: ProductivityTab; onTab(t: ProductivityTab): void; onEditGoals(): void; onOpenLevels(): void; gutter?: number; compact?: boolean }) {
  const s = summary;
  const karma = s.karma;
  const shownTab = tab === "karma" && !karma ? "day" : tab;
  const tabs = [
    { value: "day" as const, label: "1日" },
    { value: "week" as const, label: "1週間" },
    ...(karma ? [{ value: "karma" as const, label: "カルマ" }] : []),
  ];
  // The design only has the form with a date; with no completion yet there is no date, so the line is left out.
  const sinceLine = s.since ? `${jaDate(s.since)} 以降に完了したタスク ${s.totalDone} 件` : null;
  return (
    <>
      {(karma || sinceLine) && (
        <div style={{ display: "flex", alignItems: "center", gap: "var(--space-3)", padding: `12px ${gutter}px` }}>
          {karma && <LevelMark level={karma.level} size={52} />}
          <div style={{ flex: 1, minWidth: 0 }}>
            {karma && <div style={{ fontSize: 18, lineHeight: "26px", fontWeight: 700 }}>{levelLine(karma)}</div>}
            {sinceLine && <div style={{ fontSize: 13, lineHeight: "19px", color: "var(--color-text-secondary)" }}>{sinceLine}</div>}
          </div>
          {karma && (
            <button type="button" aria-label="カルマ レベル" onClick={onOpenLevels} style={{ width: compact ? 18 : 32, margin: compact ? "0 -3px 0 -4px" : undefined, height: 32, display: "grid", placeItems: "center", border: 0, borderRadius: 6, background: "transparent", color: "var(--color-text-muted)", cursor: "pointer" }}>
              <ChevronRight size={18} />
            </button>
          )}
        </div>
      )}
      <div style={{ padding: karma || sinceLine ? `0 ${gutter}px` : `12px ${gutter}px 0` }}>
        <Segmented ariaLabel="期間" options={tabs} value={shownTab} onChange={onTab} />
      </div>
      <div style={{ margin: `14px ${gutter}px 0`, borderTop: "1px solid var(--color-border)" }}>
        {shownTab === "day" && (
          <>
            <GoalSection title="1日のゴール" count={s.today} goal={settings.dailyGoal} message="まずは何に集中しますか？" icon={<Medal size={24} />} onEdit={onEditGoals} />
            <StreakSection title="デイリー ストリーク" value={s.dailyStreak.current} unit="日" best={s.dailyStreak} bestUnit="日間" />
            <Section title="過去 7 日間に完了したタスク">
              <Bars bars={s.last7} kind="day" goal={settings.dailyGoal} colors={projectColors} labelWidth={44} />
            </Section>
          </>
        )}
        {shownTab === "week" && (
          <>
            <GoalSection title="1週間のゴール" count={s.week} goal={settings.weeklyGoal} message="一つずつ丁寧に取り組めば、大きな成果に繋がります。" icon={<Trophy size={24} />} onEdit={onEditGoals} />
            <StreakSection title="ウィークリー ストリーク" value={s.weeklyStreak.current} unit="週間" best={s.weeklyStreak} bestUnit="週間" />
            <Section title="過去 4 週間に完了したタスク">
              <Bars bars={s.last4} kind="week" goal={settings.weeklyGoal} colors={projectColors} labelWidth={110} />
            </Section>
          </>
        )}
        {shownTab === "karma" && karma && (
          <>
            <Section title="カルマ ゴール">
              <div style={{ display: "flex", alignItems: "center", gap: "var(--space-3)" }}>
                <div style={{ flex: 1, minWidth: 0, display: "flex", flexDirection: "column", gap: 4 }}>
                  <div style={{ fontSize: 21, lineHeight: "30px", fontWeight: 700 }}>{levelLine(karma)}</div>
                  {nextLevelLine(karma) && <div style={{ fontSize: 14, lineHeight: "21px" }}>{nextLevelLine(karma)}</div>}
                  <div style={{ marginTop: 10 }}>
                    <button type="button" style={link} onClick={onOpenLevels}>
                      カルマ レベルについて
                    </button>
                  </div>
                </div>
                <Ring fraction={levelProgress(karma)}>
                  <LevelMark level={karma.level} size={32} />
                </Ring>
              </div>
            </Section>
            <Section title="カルマの傾向">
              <Trend karma={karma} />
            </Section>
          </>
        )}
      </div>
    </>
  );
}

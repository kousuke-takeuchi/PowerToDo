import { useEffect, useRef, useState } from "react";
import { ChevronLeft, ChevronRight, Medal, Trophy, X } from "lucide-react";
import { AnimatePresence, motion } from "motion/react";
import { useMotionTiming } from "../motion";
import { isImeKey } from "../app/keys";
import { useEscLayer } from "../app/layers";
import { agoLabel, barLabel, barMax, bestLine, clampGoal, jaDate, LEVELS, levelLine, levelProgress, levelRange, nextLevelLine, ringFraction, signed, toggleDayOff, WEEKDAYS } from "../app/productivity";
import { Segmented } from "../components/Segmented";
import { Switch } from "../components/Switch";
import type { Bar, Karma, ProductivitySettings, ProductivitySummary } from "../types/model";

export type ProductivityTab = "day" | "week" | "karma";
export type ProductivityPane = "summary" | "settings" | "levels";

export type ProductivityProps = {
  open: boolean;
  /** null while it is being read. */
  summary: ProductivitySummary | null;
  settings: ProductivitySettings;
  /** Project name to colour (a CSS value); a project that is gone gets grey. */
  projectColors: Record<string, string>;
  today: string;
  /** A settings change is saved at once (no save button). */
  onChangeSettings(s: ProductivitySettings): void;
  onClose(): void;
  /** Stories: where the dialog starts. */
  initialPane?: ProductivityPane;
  initialTab?: ProductivityTab;
};

const link: React.CSSProperties = { border: 0, background: "none", padding: 0, fontFamily: "var(--font-body)", fontSize: 14, lineHeight: "20px", fontWeight: 500, color: "var(--color-accent)", cursor: "pointer", textAlign: "left" };

function Section({ title, children }: { title: string; children: React.ReactNode }) {
  return (
    <section style={{ display: "flex", flexDirection: "column", gap: "var(--space-3)", padding: "18px 0 16px", borderBottom: "1px solid var(--color-border)" }}>
      <h3 style={{ margin: 0, fontSize: 14, lineHeight: "20px", fontWeight: 600, color: "var(--color-text-secondary)" }}>{title}</h3>
      {children}
    </section>
  );
}

function Ring({ fraction, color = "var(--color-accent)", children }: { fraction: number; color?: string; children?: React.ReactNode }) {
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

function Bars({ bars, kind, goal, colors }: { bars: Bar[]; kind: "day" | "week"; goal: number; colors: Record<string, string> }) {
  const max = barMax(bars, goal);
  const LABEL = 64;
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

function GoalSection({ title, count, goal, message, icon, onEdit }: { title: string; count: number; goal: number; message: string; icon: React.ReactNode; onEdit(): void }) {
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

function StreakSection({ title, value, unit, best, bestUnit }: { title: string; value: number; unit: string; best: ProductivitySummary["dailyStreak"]; bestUnit: "日間" | "週間" }) {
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

function Trend({ karma }: { karma: Karma }) {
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

function LevelMark({ level, size = 28 }: { level: number; size?: number }) {
  return (
    <span aria-hidden style={{ flex: "0 0 auto", width: size, height: size, borderRadius: size / 2, background: "var(--color-accent)", color: "#FFFFFF" /* アクセント上の白 */, display: "grid", placeItems: "center", fontSize: size * 0.42, fontWeight: 700 }}>
      {level}
    </span>
  );
}

function LevelsPane({ karma, today }: { karma: Karma; today: string }) {
  return (
    <div style={{ paddingBottom: 16 }}>
      {LEVELS.map(([, name], i) => {
        const level = i + 1;
        const current = karma.level === level;
        const above = level > karma.level; // levels not reached yet are dimmed (M-21)
        return (
          <div key={name} style={{ display: "flex", alignItems: "center", gap: 14, margin: "0 16px", padding: "12px 0", borderBottom: "1px solid var(--color-border)" }}>
            <span aria-hidden style={{ flex: "0 0 auto", width: 46, height: 46, borderRadius: 23, background: above ? "#E9C3BF" /* 未到達のレベルの印 (M-21 の固定色) */ : "var(--color-accent)", color: "#FFFFFF" /* アクセント上の白 */, display: "grid", placeItems: "center", fontSize: 18, fontWeight: 700 }}>{level}</span>
            <div>
              <div style={{ fontSize: 14, lineHeight: "20px", color: "var(--color-text-secondary)" }}>{levelRange(i)}</div>
              <div style={{ fontSize: 17, lineHeight: "24px" }}>{name}</div>
            </div>
            {current && <span style={{ marginLeft: "auto", fontSize: 13, fontWeight: 700 }}>現在のレベル</span>}
          </div>
        );
      })}
      <h3 style={{ margin: "22px 16px 6px", fontSize: 15, lineHeight: "22px", fontWeight: 600, color: "var(--color-text-secondary)" }}>前回の更新</h3>
      {karma.updates.map(([date, points, change]) => (
        <div key={date} style={{ display: "flex", alignItems: "center", margin: "0 16px", padding: "8px 0", borderBottom: "1px solid var(--color-border)" }}>
          <div>
            <div style={{ fontSize: 18, lineHeight: "26px", fontWeight: 700 }}>{points}</div>
            <div style={{ fontSize: 12, lineHeight: "17px", color: "var(--color-text-secondary)" }}>{agoLabel(date, today)}</div>
          </div>
          <div style={{ marginLeft: "auto", fontSize: 14, fontWeight: 600, color: change < 0 ? "var(--color-danger)" : "var(--color-success)" }}>{signed(change)}</div>
        </div>
      ))}
    </div>
  );
}

const groupLabel: React.CSSProperties = { margin: "18px 0 0", fontSize: 15, lineHeight: "22px", fontWeight: 600, color: "var(--color-text-secondary)" };

function SettingsRow({ label, desc, children }: { label: string; desc?: string; children: React.ReactNode }) {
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
function GoalField({ label, value, max, onChange }: { label: string; value: number; max: number; onChange(n: number): void }) {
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
      style={{ width: 72, boxSizing: "border-box", padding: "6px 8px", borderRadius: 6, border: "1px solid var(--color-border)", background: "var(--color-bg)", color: "var(--color-text-primary)", fontFamily: "var(--font-body)", fontSize: 14, textAlign: "right" }}
    />
  );
}

function SettingsPane({ settings, onChange }: { settings: ProductivitySettings; onChange(s: ProductivitySettings): void }) {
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

/**
 * 生産性ダイアログ (D-19)。AppShell の overlay スロットに入れる。三つの画面: 集計 (タブ 1日 / 1週間 / カルマ)、設定、カルマ レベル。
 * 設定は変えるたびに onChangeSettings で保存する (保存ボタンなし)。集計の取得は親 (Main) の仕事で、ここは props だけで描画する。
 */
export function Productivity({ open, summary, settings, projectColors, today, onChangeSettings, onClose, initialPane = "summary", initialTab = "day" }: ProductivityProps) {
  const { reduced, t } = useMotionTiming();
  const [pane, setPane] = useState<ProductivityPane>(initialPane);
  const [tab, setTab] = useState<ProductivityTab>(initialTab);
  const dialogRef = useRef<HTMLDivElement>(null);
  const karma = summary?.karma ?? null;
  const shownPane = pane === "levels" && !karma ? "summary" : pane;
  const shownTab = tab === "karma" && !karma ? "day" : tab;

  // 開くたびに最初の画面から。
  useEffect(() => {
    if (open) {
      setPane(initialPane);
      setTab(initialTab);
      dialogRef.current?.focus();
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open]);

  const back = () => setPane("summary");
  useEscLayer(open, () => (shownPane === "summary" ? onClose() : back()));

  const tabs = [
    { value: "day" as const, label: "1日" },
    { value: "week" as const, label: "1週間" },
    ...(karma ? [{ value: "karma" as const, label: "カルマ" }] : []),
  ];
  const iconBtn: React.CSSProperties = { width: 32, height: 32, display: "grid", placeItems: "center", border: 0, borderRadius: 6, background: "transparent", color: "var(--color-text-secondary)", cursor: "pointer" };

  const header =
    shownPane === "summary" ? (
      <>
        <button type="button" onClick={() => setPane("settings")} style={{ border: 0, borderRadius: 6, padding: "6px 10px", background: "var(--color-bg-hover)", color: "var(--color-text-primary)", fontFamily: "var(--font-body)", fontSize: 13, cursor: "pointer" }}>
          設定
        </button>
        <span style={{ fontSize: 16, fontWeight: 700 }}>生産性</span>
        <button type="button" aria-label="閉じる" onClick={onClose} style={iconBtn}>
          <X size={18} />
        </button>
      </>
    ) : shownPane === "settings" ? (
      <>
        <button type="button" aria-label="閉じる" onClick={back} style={iconBtn}>
          <X size={18} />
        </button>
        <span style={{ fontSize: 16, fontWeight: 700 }}>生産性</span>
        <span style={{ width: 32 }} />
      </>
    ) : (
      <>
        <button type="button" aria-label="戻る" onClick={back} style={iconBtn}>
          <ChevronLeft size={18} />
        </button>
        <span style={{ fontSize: 16, fontWeight: 700 }}>カルマ レベル</span>
        <span style={{ width: 32 }} />
      </>
    );

  let body: React.ReactNode = null;
  if (shownPane === "settings") body = <SettingsPane settings={settings} onChange={onChangeSettings} />;
  else if (shownPane === "levels" && karma) body = <LevelsPane karma={karma} today={today} />;
  else if (summary) {
    const s = summary;
    const toSettings = () => setPane("settings");
    // The design only has the form with a date; with no completion yet there is no date, so the line is left out.
    const sinceLine = s.since ? `${jaDate(s.since)} 以降に完了したタスク ${s.totalDone} 件` : null;
    body = (
      <>
        {(karma || sinceLine) && (
        <div style={{ display: "flex", alignItems: "center", gap: "var(--space-3)", padding: "12px 16px" }}>
          {karma && <LevelMark level={karma.level} size={52} />}
          <div style={{ flex: 1, minWidth: 0 }}>
            {karma && <div style={{ fontSize: 18, lineHeight: "26px", fontWeight: 700 }}>{levelLine(karma)}</div>}
            {sinceLine && <div style={{ fontSize: 13, lineHeight: "19px", color: "var(--color-text-secondary)" }}>{sinceLine}</div>}
          </div>
          {karma && (
            <button type="button" aria-label="カルマ レベル" onClick={() => setPane("levels")} style={{ ...iconBtn, color: "var(--color-text-muted)" }}>
              <ChevronRight size={18} />
            </button>
          )}
        </div>
        )}
        <div style={{ padding: karma || sinceLine ? "0 16px" : "12px 16px 0" }}>
          <Segmented ariaLabel="期間" options={tabs} value={shownTab} onChange={setTab} />
        </div>
        <div style={{ margin: "14px 16px 0", borderTop: "1px solid var(--color-border)" }}>
          {shownTab === "day" && (
            <>
              <GoalSection title="1日のゴール" count={s.today} goal={settings.dailyGoal} message="まずは何に集中しますか？" icon={<Medal size={24} />} onEdit={toSettings} />
              <StreakSection title="デイリー ストリーク" value={s.dailyStreak.current} unit="日" best={s.dailyStreak} bestUnit="日間" />
              <Section title="過去 7 日間に完了したタスク">
                <Bars bars={s.last7} kind="day" goal={settings.dailyGoal} colors={projectColors} />
              </Section>
            </>
          )}
          {shownTab === "week" && (
            <>
              <GoalSection title="1週間のゴール" count={s.week} goal={settings.weeklyGoal} message="一つずつ丁寧に取り組めば、大きな成果に繋がります。" icon={<Trophy size={24} />} onEdit={toSettings} />
              <StreakSection title="ウィークリー ストリーク" value={s.weeklyStreak.current} unit="週間" best={s.weeklyStreak} bestUnit="週間" />
              <Section title="過去 4 週間に完了したタスク">
                <Bars bars={s.last4} kind="week" goal={settings.weeklyGoal} colors={projectColors} />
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
                      <button type="button" style={link} onClick={() => setPane("levels")}>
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

  return (
    <AnimatePresence initial={false}>
      {open && (
        <motion.div
          key="productivity"
          role="presentation"
          initial={{ opacity: 0 }}
          animate={{ opacity: 1 }}
          exit={{ opacity: 0 }}
          transition={t(0.15)}
          onClick={(e) => {
            if (e.target === e.currentTarget) onClose();
          }}
          style={{ boxSizing: "border-box", width: "100%", height: "100%", display: "flex", alignItems: "center", justifyContent: "center", background: "var(--color-scrim)", pointerEvents: "auto", fontFamily: "var(--font-body)" }}
        >
          <motion.div
            ref={dialogRef}
            role="dialog"
            aria-modal="true"
            aria-label="生産性"
            tabIndex={-1}
            initial={{ opacity: 0, scale: reduced ? 1 : 0.96, y: reduced ? 0 : -8 }}
            animate={{ opacity: 1, scale: 1, y: 0 }}
            exit={{ opacity: 0, scale: reduced ? 1 : 0.96, y: reduced ? 0 : -8 }}
            transition={t(0.18)}
            style={{ boxSizing: "border-box", width: "min(400px, calc(100vw - 32px))", height: "min(700px, calc(100vh - 32px))", display: "flex", flexDirection: "column", overflow: "hidden", background: "var(--color-bg)", borderRadius: 12, boxShadow: "var(--shadow-dialog)", color: "var(--color-text-primary)", outline: "none" }}
          >
            <div style={{ flex: "0 0 56px", display: "flex", alignItems: "center", justifyContent: "space-between", padding: "0 16px", borderBottom: "1px solid var(--color-border)" }}>{header}</div>
            <div style={{ flex: 1, minHeight: 0, overflowY: "auto" }}>{body}</div>
          </motion.div>
        </motion.div>
      )}
    </AnimatePresence>
  );
}

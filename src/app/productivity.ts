/** Pure helpers of the productivity screens (desktop D-19, iPhone M-19 to M-21). Tested with node --test. */
import type { Bar, Karma, KarmaItem, ProductivitySettings, ProductivitySummary, Streak } from "../types/model";

/** Monday first, as the 休日 buttons; `daysOff` holds 1 (Monday) to 7 (Sunday). */
export const WEEKDAYS = ["月", "火", "水", "木", "金", "土", "日"];

/** Level names and their first points (the same as the Rust side). */
export const LEVELS: [number, string][] = [
  [0, "初心者"],
  [500, "新米"],
  [2500, "中級者"],
  [5000, "プロフェッショナル"],
  [7500, "エキスパート"],
  [10000, "マスター"],
  [20000, "グランド マスター"],
  [50000, "達人"],
];

const parts = (iso: string) => {
  const [y, m, d] = iso.split("-").map(Number);
  return { y, m, d };
};
const dayNumber = (iso: string) => {
  const { y, m, d } = parts(iso);
  return Date.UTC(y, m - 1, d) / 86_400_000;
};

/** 「2026年11月2日」 */
export function jaDate(iso: string): string {
  const { y, m, d } = parts(iso);
  return `${y}年${m}月${d}日`;
}

/** 「最長: 12 日間 (2026年11月2日 - 2026年11月13日)」; the dates are left out while there is no best streak yet. */
export function bestLine(s: Streak, unit: "日間" | "週間"): string {
  const range = s.bestFrom && s.bestTo ? ` (${jaDate(s.bestFrom)} - ${jaDate(s.bestTo)})` : "";
  return `最長: ${s.best} ${unit}${range}`;
}

/** 「金・6」 for a day bar, 「12/7 の週・31」 for a week bar. */
export function barLabel(b: Bar, kind: "day" | "week"): string {
  if (kind === "week") {
    const { m, d } = parts(b.start);
    return `${m}/${d} の週・${b.total}`;
  }
  const mondayFirst = (((dayNumber(b.start) + 3) % 7) + 7) % 7; // 1970-01-01 was a Thursday
  return `${WEEKDAYS[mondayFirst]}・${b.total}`;
}

/** The longest bar or goal line in tasks, at least 1 (the chart scale). */
export function barMax(bars: Bar[], goal: number): number {
  return Math.max(1, goal, ...bars.map((b) => b.total));
}

/** 0..1 for the ring; 1 when the goal is 0 (off). */
export function ringFraction(count: number, goal: number): number {
  if (goal <= 0) return 1;
  return Math.min(1, Math.max(0, count / goal));
}

/** 「中級者 まであと 1688 ポイント」, null at the top level. */
export function nextLevelLine(k: Karma): string | null {
  if (k.nextName === null || k.toNext === null) return null;
  return `${k.nextName} まであと ${k.toNext} ポイント`;
}

/** 「今日」「昨日」「n 日前」 */
export function agoLabel(iso: string, today: string): string {
  const n = Math.round(dayNumber(today) - dayNumber(iso));
  if (n <= 0) return "今日";
  if (n === 1) return "昨日";
  return `${n} 日前`;
}

/** The points range of a level (index 0..7): 「0 → 499」, 「50000++」 for the last. */
export function levelRange(i: number): string {
  const next = LEVELS[i + 1];
  return next ? `${LEVELS[i][0]} → ${next[0] - 1}` : `${LEVELS[i][0]}++`;
}

/** 0..1 progress inside the current level (the karma ring); 1 at the top level. */
export function levelProgress(k: Karma): number {
  const from = LEVELS[k.level - 1]?.[0] ?? 0;
  const to = LEVELS[k.level]?.[0];
  if (to === undefined) return 1;
  return Math.min(1, Math.max(0, (k.points - from) / (to - from)));
}

/** 「新米 (812)」; the level line of the header. */
export function levelLine(k: Karma): string {
  return `${k.levelName} (${k.points})`;
}

/** 「+5」 / 「-30」 for the 前回の更新 rows. */
export function signed(n: number): string {
  return n > 0 ? `+${n}` : String(n);
}

/** The left text of a breakdown line. A task without a name in the log shows 「タスク」. */
export function itemLabel(it: KarmaItem): string {
  switch (it.kind) {
    case "task":
      return it.title || "タスク";
    case "dayGoal":
      return "1日のゴール達成";
    case "weekGoal":
      return "1週間のゴール達成";
    case "penalty":
      return "期限切れの減点";
    case "floor":
      return "0 で止まった分";
  }
}

/** The small line under a task: 「基本 1・重さ 2・期限どおり 1・見積もり 2」 (0 parts left out), 「休みの日」 on a day off; null for other kinds. */
export function partsLine(it: KarmaItem): string | null {
  if (it.kind !== "task") return null;
  if (!it.parts) return "休みの日";
  const p = it.parts;
  const parts: [string, number][] = [["基本", p.base], ["重さ", p.weight], ["期限どおり", p.onTime], ["見積もり", p.estimate]];
  return parts.filter(([, n]) => n > 0).map(([label, n]) => `${label} ${n}`).join("・");
}

/** 「+6」 / 「+0」 / 「-30」 for the breakdown lines (always signed). */
export function itemPoints(n: number): string {
  return n >= 0 ? `+${n}` : String(n);
}

/** `daysOff` with weekday `day` (1 = Monday .. 7 = Sunday) switched; sorted, no duplicates. */
export function toggleDayOff(daysOff: number[], day: number): number[] {
  const rest = daysOff.filter((d) => d !== day);
  return (rest.length === daysOff.length ? [...rest, day] : rest).sort((a, b) => a - b);
}

/** A goal typed in a number field, kept inside 0..max (not a number: 0). */
export function clampGoal(text: string, max: number): number {
  const n = Math.floor(Number(text));
  if (!Number.isFinite(n)) return 0;
  return Math.min(max, Math.max(0, n));
}

/**
 * Whether a completion moved today's or this week's count onto the goal. A goal of 0 is off and never celebrates.
 * When one completion reaches both, the week wins (the larger one).
 */
export function celebration(before: ProductivitySummary, after: ProductivitySummary, s: ProductivitySettings): "day" | "week" | null {
  const crossed = (was: number, now: number, goal: number) => goal > 0 && was < goal && now >= goal;
  if (crossed(before.week, after.week, s.weeklyGoal)) return "week";
  if (crossed(before.today, after.today, s.dailyGoal)) return "day";
  return null;
}

/**
 * What a new read of the summary celebrates. `last` is the previous read (null on the first read, which only sets
 * the baseline); nothing is celebrated while the celebration is off.
 */
export function celebrationOnRead(last: ProductivitySummary | null, next: ProductivitySummary, s: ProductivitySettings): "day" | "week" | null {
  if (!last || !s.celebrate) return null;
  return celebration(last, next, s);
}

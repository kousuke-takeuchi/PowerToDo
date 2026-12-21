import type { HealthDay, HealthStatus } from "../types/model.ts";

export type AnalysisPeriod = "week" | "month" | "year" | "all";
export type Bucket = { key: string; label: string; from: string; to: string };
export type HealthItem = "sleep" | "regularity" | "steps" | "heartRate" | "activeEnergy";

export const HEALTH_ITEMS: { id: HealthItem; label: string; color: string }[] = [
  { id: "sleep", label: "睡眠", color: "#246FE0" },
  { id: "regularity", label: "規則正しさ", color: "#8E7CC3" },
  { id: "steps", label: "歩数", color: "#058527" },
  { id: "heartRate", label: "心拍数", color: "#DC4C3E" },
  { id: "activeEnergy", label: "アクティブエネルギー", color: "#EB8909" },
];

const Q = {
  steps: "HKQuantityTypeIdentifierStepCount",
  heartRate: "HKQuantityTypeIdentifierHeartRate",
  activeEnergy: "HKQuantityTypeIdentifierActiveEnergyBurned",
} as const;

const pad = (n: number) => String(n).padStart(2, "0");
const iso = (d: Date) => `${d.getUTCFullYear()}-${pad(d.getUTCMonth() + 1)}-${pad(d.getUTCDate())}`;
const parse = (s: string) => new Date(`${s}T00:00:00Z`);
const addDays = (s: string, n: number) => {
  const d = parse(s);
  d.setUTCDate(d.getUTCDate() + n);
  return iso(d);
};
const monthBucket = (y: number, m: number): Bucket => {
  const from = `${y}-${pad(m)}-01`;
  const last = new Date(Date.UTC(y, m, 0)).getUTCDate();
  return { key: `${y}-${pad(m)}`, label: `${m}月`, from, to: `${y}-${pad(m)}-${pad(last)}` };
};

export function periodBuckets(period: AnalysisPeriod, today: string, offset: number, weekStart: "mon" | "sun", firstDay: string | null): { title: string; buckets: Bucket[]; canNext: boolean } {
  const t = parse(today);
  const canNext = offset < 0;
  if (period === "week") {
    const dow = t.getUTCDay(); // 0 = Sunday
    const back = weekStart === "mon" ? (dow + 6) % 7 : dow;
    const from = addDays(today, -back + offset * 7);
    const buckets = Array.from({ length: 7 }, (_, i) => {
      const d = addDays(from, i);
      return { key: d, label: String(Number(d.slice(8))), from: d, to: d };
    });
    const f = parse(from);
    const e = parse(buckets[6].from);
    return { title: `${f.getUTCMonth() + 1}月${f.getUTCDate()}日 - ${e.getUTCMonth() + 1}月${e.getUTCDate()}日`, buckets, canNext };
  }
  if (period === "month") {
    const first = new Date(Date.UTC(t.getUTCFullYear(), t.getUTCMonth() + offset, 1));
    const y = first.getUTCFullYear();
    const m = first.getUTCMonth() + 1;
    const last = new Date(Date.UTC(y, m, 0)).getUTCDate();
    const buckets = Array.from({ length: last }, (_, i) => {
      const d = `${y}-${pad(m)}-${pad(i + 1)}`;
      return { key: d, label: String(i + 1), from: d, to: d };
    });
    return { title: `${y}年${m}月`, buckets, canNext };
  }
  if (period === "year") {
    const y = t.getUTCFullYear() + offset;
    return { title: `${y}年`, buckets: Array.from({ length: 12 }, (_, i) => monthBucket(y, i + 1)), canNext };
  }
  const start = parse(firstDay && firstDay < today ? firstDay : today);
  const buckets: Bucket[] = [];
  for (let y = start.getUTCFullYear(), m = start.getUTCMonth() + 1; y < t.getUTCFullYear() || (y === t.getUTCFullYear() && m <= t.getUTCMonth() + 1); m === 12 ? (y++, (m = 1)) : m++) {
    buckets.push(monthBucket(y, m));
  }
  return { title: "すべて", buckets, canNext: false };
}

export function dayValue(item: HealthItem, day: HealthDay): number | null {
  switch (item) {
    case "sleep":
      return day.sleep ? day.sleep.asleep : null;
    case "steps":
      return day.q?.[Q.steps]?.sum ?? null;
    case "heartRate":
      return day.q?.[Q.heartRate]?.avg ?? null;
    case "activeEnergy":
      return day.q?.[Q.activeEnergy]?.sum ?? null;
    case "regularity":
      return null;
  }
}

export function average(values: (number | null)[]): number | null {
  const v = values.filter((x): x is number => x !== null);
  return v.length ? v.reduce((a, b) => a + b, 0) / v.length : null;
}

const inBucket = (days: HealthDay[], b: Bucket) => days.filter((d) => d.date >= b.from && d.date <= b.to);

export function series(item: HealthItem, days: HealthDay[], buckets: Bucket[]): (number | null)[] {
  return buckets.map((b) => average(inBucket(days, b).map((d) => dayValue(item, d))));
}

export const minutesFrom = (date: string, at: string) => (Date.parse(`${at}Z`) - Date.parse(`${date}T00:00:00Z`)) / 60000;

export function sleepWindows(days: HealthDay[], buckets: Bucket[]): ({ bed: number; wake: number } | null)[] {
  return buckets.map((b) => {
    const ws = inBucket(days, b)
      .filter((d) => d.sleep?.start && d.sleep?.end)
      .map((d) => ({ bed: minutesFrom(d.date, d.sleep!.start!), wake: minutesFrom(d.date, d.sleep!.end!) }));
    if (!ws.length) return null;
    return { bed: average(ws.map((w) => w.bed))!, wake: average(ws.map((w) => w.wake))! };
  });
}

const clock = (m: number) => {
  const r = Math.round(m);
  const x = ((r % 1440) + 1440) % 1440;
  return `${Math.floor(x / 60)}:${pad(x % 60)}`;
};

export function formatWindow(w: { bed: number; wake: number }): string {
  return `${clock(w.bed)} - ${clock(w.wake)}`;
}

export function formatItem(item: HealthItem, v: number): string {
  switch (item) {
    case "sleep": {
      const m = Math.round(v);
      return `${Math.floor(m / 60)} 時間 ${m % 60} 分`;
    }
    case "steps":
      return `${Math.round(v).toLocaleString("en-US")} 歩`;
    case "heartRate":
      return `${Math.round(v)} 拍/分`;
    case "activeEnergy":
      return `${Math.round(v)} kcal`;
    case "regularity":
      return "";
  }
}

/**
 * Whether the analysis sheet asks for a HealthKit read now (`health_refresh`, not throttled).
 * Opening reads; a return to the front or a changed file does not (the app's own throttled read
 * on return covers it), unless reading has just become possible (allowed in Settings or the sheet).
 */
export function shouldReadHealth(why: "opened" | "returned" | "allowed" | "changed", before: HealthStatus | null, now: HealthStatus): boolean {
  if (now !== "unnecessary") return false;
  if (why === "opened") return true;
  return before !== "unnecessary";
}

import { test } from "node:test";
import assert from "node:assert/strict";
import type { HealthDay } from "../types/model.ts";
import { average, dayValue, formatItem, formatWindow, periodBuckets, series, shouldReadHealth, sleepWindows } from "./analysis.ts";

const STEPS = "HKQuantityTypeIdentifierStepCount";
const HR = "HKQuantityTypeIdentifierHeartRate";
const day = (date: string, extra: Partial<HealthDay> = {}): HealthDay => ({ date, readAt: `${date}T23:00:00`, device: "dev-a", ...extra });

test("week buckets follow the week start and the offset", () => {
  const w = periodBuckets("week", "2026-12-16", 0, "mon", null);
  assert.equal(w.buckets.length, 7);
  assert.equal(w.buckets[0].from, "2026-12-14");
  assert.equal(w.title, "12月14日 - 12月20日");
  assert.equal(w.canNext, false);
  const prev = periodBuckets("week", "2026-12-16", -1, "sun", null);
  assert.equal(prev.buckets[0].from, "2026-12-06");
  assert.equal(prev.canNext, true);
});

test("month, year and all buckets", () => {
  const m = periodBuckets("month", "2026-12-16", 0, "mon", null);
  assert.equal(m.buckets.length, 31);
  assert.equal(m.title, "2026年12月");
  const y = periodBuckets("year", "2026-12-16", 0, "mon", null);
  assert.equal(y.buckets.length, 12);
  assert.deepEqual([y.buckets[1].from, y.buckets[1].to], ["2026-02-01", "2026-02-28"]);
  const a = periodBuckets("all", "2026-12-16", 0, "mon", "2026-10-05");
  assert.deepEqual(a.buckets.map((b) => b.key), ["2026-10", "2026-11", "2026-12"]);
  assert.equal(a.title, "すべて");
});

test("a missing value is null, not 0", () => {
  assert.equal(dayValue("heartRate", day("2026-12-15")), null);
  assert.equal(dayValue("steps", day("2026-12-15", { q: { [STEPS]: { unit: "count", sum: 0 } } })), 0);
});

test("average ignores missing days", () => {
  assert.equal(average([null, 4, null, 8]), 6);
  assert.equal(average([null, null]), null);
  const days = [day("2026-12-01", { q: { [HR]: { unit: "count/min", avg: 60 } } }), day("2026-12-03", { q: { [HR]: { unit: "count/min", avg: 70 } } })];
  const m = periodBuckets("year", "2026-12-16", 0, "mon", null);
  assert.equal(series("heartRate", days, m.buckets)[11], 65);
  assert.equal(series("heartRate", days, m.buckets)[10], null);
});

test("sleep windows are minutes around the wake day's midnight", () => {
  const d = day("2026-12-15", { sleep: { inBed: 0, asleep: 400, core: 0, deep: 0, rem: 0, awake: 0, start: "2026-12-14T23:30:00", end: "2026-12-15T07:10:00" } });
  const w = sleepWindows([d], periodBuckets("month", "2026-12-16", 0, "mon", null).buckets)[14];
  assert.deepEqual(w, { bed: -30, wake: 430 });
  assert.equal(formatWindow(w!), "23:30 - 7:10");
});

test("values are written in Japanese units", () => {
  assert.equal(formatItem("sleep", 416), "6 時間 56 分");
  assert.equal(formatItem("steps", 7200.4), "7,200 歩");
  assert.equal(formatItem("heartRate", 61.6), "62 拍/分");
  assert.equal(formatItem("activeEnergy", 349.6), "350 kcal");
});

test("the sheet reads HealthKit only on opening or right after the person allowed it", () => {
  assert.equal(shouldReadHealth("opened", null, "unnecessary"), true);
  assert.equal(shouldReadHealth("opened", null, "shouldRequest"), false);
  assert.equal(shouldReadHealth("returned", "unnecessary", "unnecessary"), false, "the app's own throttled read covers a return");
  assert.equal(shouldReadHealth("returned", "shouldRequest", "unnecessary"), true, "allowed in Settings meanwhile");
  assert.equal(shouldReadHealth("allowed", "shouldRequest", "unnecessary"), true);
  assert.equal(shouldReadHealth("changed", "unnecessary", "unnecessary"), false);
});

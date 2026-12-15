import assert from "node:assert/strict";
import test from "node:test";
import { agoLabel, barLabel, barMax, bestLine, celebration, celebrationOnRead, clampGoal, itemLabel, itemPoints, jaDate, levelLine, levelProgress, levelRange, nextLevelLine, partsLine, ringFraction, signed, toggleDayOff, WEEKDAYS } from "./productivity.ts";
import type { Karma, KarmaItem, ProductivitySettings, ProductivitySummary, Streak } from "../types/model";

const streak: Streak = { current: 4, best: 12, bestFrom: "2026-11-02", bestTo: "2026-11-13" };
const karma: Karma = { points: 812, level: 2, levelName: "新米", nextName: "中級者", toNext: 1688, trend: [], updates: [] };
const settings: ProductivitySettings = { karma: true, dailyGoal: 5, weeklyGoal: 25, celebrate: true, daysOff: [6, 7], vacation: false };
const summary = (today: number, week: number): ProductivitySummary => ({
  since: "2026-10-01",
  totalDone: 10,
  today,
  week,
  dailyStreak: streak,
  weeklyStreak: streak,
  last7: [],
  last4: [],
  karma: null,
});

test("weekdays start on Monday", () => {
  assert.deepEqual(WEEKDAYS, ["月", "火", "水", "木", "金", "土", "日"]);
});

test("jaDate writes year, month and day without padding", () => {
  assert.equal(jaDate("2026-11-02"), "2026年11月2日");
});

test("bestLine with and without a range", () => {
  assert.equal(bestLine(streak, "日間"), "最長: 12 日間 (2026年11月2日 - 2026年11月13日)");
  assert.equal(bestLine({ ...streak, best: 3 }, "週間"), "最長: 3 週間 (2026年11月2日 - 2026年11月13日)");
  assert.equal(bestLine({ current: 0, best: 0, bestFrom: null, bestTo: null }, "日間"), "最長: 0 日間");
});

test("barLabel: weekday for a day, month/day of the week start for a week", () => {
  assert.equal(barLabel({ start: "2026-12-11", total: 6, byProject: [] }, "day"), "金・6"); // a Friday
  assert.equal(barLabel({ start: "2026-12-13", total: 0, byProject: [] }, "day"), "日・0");
  assert.equal(barLabel({ start: "2026-12-07", total: 31, byProject: [] }, "week"), "12/7 の週・31");
});

test("barMax is the longest of the bars and the goal, at least 1", () => {
  const bars = [{ start: "2026-12-11", total: 6, byProject: [] }];
  assert.equal(barMax(bars, 5), 6);
  assert.equal(barMax(bars, 9), 9);
  assert.equal(barMax([], 0), 1);
});

test("ringFraction", () => {
  assert.equal(ringFraction(3, 5), 0.6);
  assert.equal(ringFraction(9, 5), 1);
  assert.equal(ringFraction(9, 0), 1);
  assert.equal(ringFraction(0, 5), 0);
});

test("nextLevelLine and levelLine", () => {
  assert.equal(nextLevelLine(karma), "中級者 まであと 1688 ポイント");
  assert.equal(nextLevelLine({ ...karma, nextName: null, toNext: null }), null);
  assert.equal(levelLine(karma), "新米 (812)");
});

test("agoLabel", () => {
  assert.equal(agoLabel("2026-12-14", "2026-12-14"), "今日");
  assert.equal(agoLabel("2026-12-13", "2026-12-14"), "昨日");
  assert.equal(agoLabel("2026-12-12", "2026-12-14"), "2 日前");
  assert.equal(agoLabel("2026-11-30", "2026-12-01"), "昨日");
});

test("levelRange", () => {
  assert.equal(levelRange(0), "0 → 499");
  assert.equal(levelRange(6), "20000 → 49999");
  assert.equal(levelRange(7), "50000++");
});

test("signed", () => {
  assert.equal(signed(5), "+5");
  assert.equal(signed(-30), "-30");
});

test("toggleDayOff adds and removes, kept sorted", () => {
  assert.deepEqual(toggleDayOff([6, 7], 1), [1, 6, 7]);
  assert.deepEqual(toggleDayOff([1, 6, 7], 6), [1, 7]);
  assert.deepEqual(toggleDayOff([], 3), [3]);
});

test("clampGoal keeps the goal in range", () => {
  assert.equal(clampGoal("12", 99), 12);
  assert.equal(clampGoal("150", 99), 99);
  assert.equal(clampGoal("-3", 99), 0);
  assert.equal(clampGoal("", 99), 0);
  assert.equal(clampGoal("abc", 99), 0);
  assert.equal(clampGoal("4.8", 99), 4);
});

test("celebration: crossing the daily goal", () => {
  assert.equal(celebration(summary(4, 10), summary(5, 11), settings), "day");
});

test("celebration: crossing the weekly goal", () => {
  assert.equal(celebration(summary(2, 24), summary(3, 25), settings), "week");
});

test("celebration: not crossing", () => {
  assert.equal(celebration(summary(2, 10), summary(3, 11), settings), null);
  assert.equal(celebration(summary(5, 11), summary(6, 12), settings), null); // already past the goal
  assert.equal(celebration(summary(5, 11), summary(4, 10), settings), null); // an undo
  assert.equal(celebration(summary(4, 10), summary(5, 11), { ...settings, dailyGoal: 0 }), null); // goal off
});

test("celebration: both at once is the week", () => {
  assert.equal(celebration(summary(4, 24), summary(5, 25), settings), "week");
});

test("levelProgress is the share of the way to the next level", () => {
  assert.equal(levelProgress({ ...karma, points: 1500 }), 0.5); // 500 -> 2500
  assert.equal(levelProgress({ ...karma, level: 8, points: 60000 }), 1);
  assert.equal(levelProgress({ ...karma, level: 1, points: 0 }), 0);
});

test("celebrationOnRead: no celebration on the first read", () => {
  assert.equal(celebrationOnRead(null, summary(5, 25), settings), null);
});

test("celebrationOnRead: only on crossing, and only with the celebration on", () => {
  assert.equal(celebrationOnRead(summary(4, 10), summary(5, 11), settings), "day");
  assert.equal(celebrationOnRead(summary(5, 11), summary(5, 11), settings), null);
  assert.equal(celebrationOnRead(summary(4, 10), summary(5, 11), { ...settings, celebrate: false }), null);
});

const taskItem = (parts: KarmaItem["parts"], points: number, title: string | null = "議事録をまとめる"): KarmaItem => ({ kind: "task", points, title, parts });

test("itemLabel names each kind", () => {
  assert.equal(itemLabel(taskItem({ base: 1, weight: 2, onTime: 1, estimate: 2 }, 6)), "議事録をまとめる");
  assert.equal(itemLabel(taskItem(null, 0, null)), "タスク");
  assert.equal(itemLabel({ kind: "dayGoal", points: 5, title: null, parts: null }), "1日のゴール達成");
  assert.equal(itemLabel({ kind: "weekGoal", points: 20, title: null, parts: null }), "1週間のゴール達成");
  assert.equal(itemLabel({ kind: "penalty", points: -30, title: null, parts: null }), "期限切れの減点");
  assert.equal(itemLabel({ kind: "floor", points: 20, title: null, parts: null }), "0 で止まった分");
});

test("partsLine lists the non-zero parts", () => {
  assert.equal(partsLine(taskItem({ base: 1, weight: 2, onTime: 1, estimate: 2 }, 6)), "基本 1・重さ 2・期限どおり 1・見積もり 2");
  assert.equal(partsLine(taskItem({ base: 1, weight: 1, onTime: 0, estimate: 0 }, 2)), "基本 1・重さ 1");
  assert.equal(partsLine({ kind: "dayGoal", points: 5, title: null, parts: null }), null);
});

test("partsLine says 休みの日 for a day-off task", () => {
  assert.equal(partsLine(taskItem(null, 0)), "休みの日");
});

test("itemPoints always shows the sign", () => {
  assert.equal(itemPoints(6), "+6");
  assert.equal(itemPoints(0), "+0");
  assert.equal(itemPoints(-30), "-30");
});

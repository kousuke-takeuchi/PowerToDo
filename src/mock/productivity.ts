import type { ProductivitySettings, ProductivitySummary } from "../types/model";

// invented data only
export const PRODUCTIVITY_TODAY = "2026-12-14";
export const PRODUCTIVITY_COLORS = { 仕事: "var(--color-priority-3)", 買い物: "var(--color-priority-2)", 家のこと: "var(--color-success)", 読書: "var(--color-priority-4)" };
const day = (start: string, parts: [string, number][]) => ({ start, total: parts.reduce((n, p) => n + p[1], 0), byProject: parts });

export const PRODUCTIVITY_SUMMARY: ProductivitySummary = {
  since: "2026-10-01",
  totalDone: 214,
  today: 3,
  week: 18,
  dailyStreak: { current: 4, best: 12, bestFrom: "2026-11-02", bestTo: "2026-11-13" },
  weeklyStreak: { current: 2, best: 3, bestFrom: "2026-11-02", bestTo: "2026-11-16" },
  last7: [
    day("2026-12-14", [["仕事", 1], ["買い物", 2]]),
    day("2026-12-13", [["家のこと", 1]]),
    day("2026-12-12", [["仕事", 3], ["買い物", 1], ["家のこと", 1], ["読書", 1]]),
    day("2026-12-11", [["仕事", 4], ["家のこと", 1]]),
    day("2026-12-10", [["仕事", 5], ["買い物", 1], ["読書", 1]]),
    day("2026-12-09", [["仕事", 2], ["買い物", 1], ["家のこと", 1]]),
    day("2026-12-08", [["仕事", 3], ["家のこと", 2]]),
  ],
  last4: [
    day("2026-12-14", [["仕事", 12], ["買い物", 4], ["家のこと", 2]]),
    day("2026-12-07", [["仕事", 14], ["買い物", 6], ["家のこと", 5], ["読書", 2]]),
    day("2026-11-30", [["仕事", 9], ["買い物", 3], ["家のこと", 4]]),
    day("2026-11-23", [["仕事", 18], ["買い物", 5], ["家のこと", 3], ["読書", 1]]),
  ],
  karma: {
    points: 812,
    level: 2,
    levelName: "新米",
    nextName: "中級者",
    toNext: 1688,
    trend: [["2026-12-08", 762], ["2026-12-09", 741], ["2026-12-10", 760], ["2026-12-11", 781], ["2026-12-12", 781], ["2026-12-13", 801], ["2026-12-14", 812]],
    updates: [
      { date: "2026-12-14", points: 812, change: 11, items: [
        { kind: "task", points: 6, title: "議事録をまとめる", parts: { base: 1, weight: 2, onTime: 1, estimate: 2 } },
        { kind: "task", points: 3, title: "請求書を送る", parts: { base: 1, weight: 1, onTime: 1, estimate: 0 } },
        { kind: "task", points: 2, title: "牛乳を買う", parts: { base: 1, weight: 1, onTime: 0, estimate: 0 } },
      ] },
      { date: "2026-12-13", points: 801, change: 20, items: [
        { kind: "task", points: 0, title: "ゴミを出す", parts: null },
        { kind: "weekGoal", points: 20, title: null, parts: null },
      ] },
      { date: "2026-12-11", points: 781, change: 21, items: [
        { kind: "task", points: 4, title: "見積書を作る", parts: { base: 1, weight: 1, onTime: 1, estimate: 1 } },
        { kind: "task", points: 3, title: "会議の準備", parts: { base: 1, weight: 1, onTime: 1, estimate: 0 } },
        { kind: "task", points: 3, title: "資料を印刷する", parts: { base: 1, weight: 1, onTime: 1, estimate: 0 } },
        { kind: "task", points: 2, title: "洗濯", parts: { base: 1, weight: 1, onTime: 0, estimate: 0 } },
        { kind: "task", points: 4, title: "本を読む", parts: { base: 1, weight: 1, onTime: 0, estimate: 2 } },
        { kind: "dayGoal", points: 5, title: null, parts: null },
      ] },
      { date: "2026-12-10", points: 760, change: 19, items: [
        { kind: "task", points: 2, title: "メールに返信", parts: { base: 1, weight: 1, onTime: 0, estimate: 0 } },
        { kind: "task", points: 2, title: "日報を書く", parts: { base: 1, weight: 1, onTime: 0, estimate: 0 } },
        { kind: "task", points: 2, title: "経費を入力する", parts: { base: 1, weight: 1, onTime: 0, estimate: 0 } },
        { kind: "task", points: 2, title: "電話をかける", parts: { base: 1, weight: 1, onTime: 0, estimate: 0 } },
        { kind: "task", points: 2, title: "ゴミを出す", parts: { base: 1, weight: 1, onTime: 0, estimate: 0 } },
        { kind: "task", points: 2, title: "パンを買う", parts: { base: 1, weight: 1, onTime: 0, estimate: 0 } },
        { kind: "task", points: 2, title: "本を読む", parts: { base: 1, weight: 1, onTime: 0, estimate: 0 } },
        { kind: "dayGoal", points: 5, title: null, parts: null },
      ] },
      { date: "2026-12-09", points: 741, change: -21, items: [
        { kind: "task", points: 2, title: "日報を書く", parts: { base: 1, weight: 1, onTime: 0, estimate: 0 } },
        { kind: "task", points: 2, title: "洗濯", parts: { base: 1, weight: 1, onTime: 0, estimate: 0 } },
        { kind: "penalty", points: -30, title: null, parts: null },
        { kind: "task", points: 3, title: "請求書を送る", parts: { base: 1, weight: 1, onTime: 1, estimate: 0 } },
        { kind: "task", points: 2, title: "牛乳を買う", parts: { base: 1, weight: 1, onTime: 0, estimate: 0 } },
      ] },
    ],
  },
};
export const PRODUCTIVITY_SETTINGS: ProductivitySettings = { karma: true, dailyGoal: 5, weeklyGoal: 25, celebrate: true, daysOff: [6, 7], vacation: false };

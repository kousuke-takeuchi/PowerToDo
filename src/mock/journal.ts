import type { ShownEvent } from "../app/calendarEvents";
import { emptyDay } from "../app/journal";
import type { HealthDay, JournalAuto, JournalDay, Task } from "../types/model";

// invented data only (the task names, notes and numbers are made up)
export const JOURNAL_TODAY = "2026-12-21";

const day = (date: string, over: Partial<JournalDay>): JournalDay => ({ ...emptyDay(date), ...over });

/** The six written days of the list (D-21b), newest first. */
export const JOURNAL_DAYS: JournalDay[] = [
  day("2026-12-21", {
    rating: 4,
    tags: ["集中できた", "会議が多い"],
    notes: ["電話で見積もりの相談 (30 分)", "新しい検査の手順を調べた"],
    consult: ["見積もりの値引きをどこまで認めるか"],
    concerns: ["納品の日が近く、検査が間に合わないかもしれない"],
    learned: "打ち合わせの前に資料を 1 枚にまとめると、話が早く終わる。",
    tomorrowNote: "見積もりの値引きの幅を、明日の朝に部長と決める。",
  }),
  day("2026-12-18", { rating: 5, tags: ["集中できた"], notes: ["検査の段取りを書き出した", "部品の在庫を数えた", "手順書の下書きを作った"], learned: "検査の段取りは前の日に決めておくと、朝から迷わない。" }),
  day("2026-12-17", { rating: 4, tags: ["外出・移動"], notes: ["取引先へ移動 (往復 2 時間)"], consult: ["新しい検査の機械を買うか"], learned: "移動中に返信を片付けると、夕方が空く。" }),
  day("2026-12-16", { rating: 3, tags: ["割り込みが多い", "疲れた"], concerns: ["部品の値上がりが続いている", "担当が 1 人で、休むと止まる"], learned: "割り込みの多い日は、午前に 1 つだけ大きな作業を置く。" }),
  day("2026-12-15", { rating: 4, notes: ["見積書の数字を見直した", "週報の下書き"] }),
  day("2026-12-14", { rating: 2, tags: ["体調が悪い"], learned: "無理に詰めず、翌日に回した方が早かった。" }),
];

/** Days of December that only have a rating: they give the calendar its dots (D-21). */
export const JOURNAL_RATING_DAYS: JournalDay[] = (
  [
    ["2026-12-01", 4],
    ["2026-12-02", 3],
    ["2026-12-03", 5],
    ["2026-12-04", 2],
    ["2026-12-07", 4],
    ["2026-12-08", 3],
    ["2026-12-09", 4],
    ["2026-12-10", 5],
    ["2026-12-11", 3],
  ] as const
).map(([d, rating]) => day(d, { rating }));

const task = (no: number, title: string, project: string): Task => ({ no, project, category: null, title, assignee: "たろう", priority: 4, progress: 0, due: "2026-12-22", labels: [], reminders: [], order: no, createdAt: "2026-12-01T09:00" });

export const JOURNAL_AUTO: JournalAuto = {
  done: [
    { title: "見積書を送る", project: "仕事", at: "2026-12-21T10:20:00" },
    { title: "週報を書く", project: "仕事", at: "2026-12-21T16:40:00" },
    { title: "洗剤の詰め替えを買う", project: "買い物", at: "2026-12-21T18:05:00" },
  ],
  points: 18,
  tomorrow: [task(31, "検査の手順書を直す", "仕事")],
};

const ev = (id: string, title: string, date: string, startTime: string, endTime: string): ShownEvent => ({ id, project: "仕事", color: "var(--color-priority-3)", title, date, allDay: false, startTime, endTime });
export const JOURNAL_EVENTS: ShownEvent[] = [ev("e1", "定例ミーティング", "2026-12-21", "10:00", "11:00"), ev("e2", "取引先と打ち合わせ", "2026-12-21", "15:00", "16:00")];
export const JOURNAL_TOMORROW_EVENTS: ShownEvent[] = [ev("e3", "設計レビュー", "2026-12-22", "13:00", "14:00")];

export const JOURNAL_HEALTH: HealthDay = {
  date: "2026-12-21",
  readAt: "2026-12-21T08:00:00",
  device: "story-device",
  q: {
    HKQuantityTypeIdentifierStepCount: { unit: "count", sum: 6200 },
    HKQuantityTypeIdentifierActiveEnergyBurned: { unit: "kcal", sum: 310 },
  },
  sleep: { inBed: 420, asleep: 400, core: 220, deep: 60, rem: 120, awake: 8, start: "2026-12-21T00:35:00", end: "2026-12-21T07:15:00" },
};

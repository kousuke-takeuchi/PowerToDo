import type { HealthDay } from "../types/model";

/** Invented health days for stories (2026-12-01 .. 2026-12-16). No real person's values. */
export const HEALTH_TODAY = "2026-12-16";

const STEPS = [6200, 8400, 5100, 9800, 7300, 4200, 11200, 6900, 7700, 8100, 3900, 6600, 9400, 7000, 8800, 5300];
const SLEEP = [6.5, 7.2, 5.8, 7.6, 6.9, 8.1, 7.4, 6.2, 5.5, 7.0, 8.3, 6.8, 7.1, 6.4, 7.5, 6.6];
const BED = [0.4, 23.8, 1.2, 23.5, 0.6, 0.1, 23.9, 1.0, 1.5, 0.3, 23.6, 0.8, 0.2, 1.1, 23.7, 0.5];
const ENERGY = [320, 410, 260, 480, 350, 210, 560, 330, 370, 400, 190, 300, 450, 340, 420, 280];
/** Heart rate only on 10 days (the watch was not worn on the others). */
const HEART: (number | null)[] = [62, 64, null, 61, 66, null, 60, 63, null, 65, 59, null, 62, null, 61, null];

const pad = (n: number) => String(n).padStart(2, "0");
const clock = (date: string, hours: number) => {
  const h = Math.floor(hours);
  const m = Math.round((hours - h) * 60);
  return `${date}T${pad(h)}:${pad(m)}:00`;
};

export const HEALTH_DAYS: HealthDay[] = STEPS.map((steps, i) => {
  const date = `2026-12-${pad(i + 1)}`;
  const prev = `2026-${i === 0 ? "11-30" : `12-${pad(i)}`}`;
  const bed = BED[i];
  const start = bed >= 12 ? clock(prev, bed) : clock(date, bed);
  const wakeHours = (bed >= 12 ? bed - 24 : bed) + SLEEP[i] + 0.3;
  const asleep = Math.round(SLEEP[i] * 60);
  const heart = HEART[i];
  return {
    date,
    readAt: `${HEALTH_TODAY}T08:00:00`,
    device: "story-device",
    q: {
      HKQuantityTypeIdentifierStepCount: { unit: "count", sum: steps },
      HKQuantityTypeIdentifierActiveEnergyBurned: { unit: "kcal", sum: ENERGY[i] },
      ...(heart === null ? {} : { HKQuantityTypeIdentifierHeartRate: { unit: "count/min", avg: heart, min: heart - 12, max: heart + 50 } }),
    },
    sleep: { inBed: asleep + 20, asleep, core: Math.round(asleep * 0.55), deep: Math.round(asleep * 0.15), rem: Math.round(asleep * 0.3), awake: 8, start, end: clock(date, wakeHours) },
  };
});

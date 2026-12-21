import { minutesFrom } from "./analysis.ts";
import type { HealthDay, JournalDay, JournalPatch } from "../types/model";

/** The fixed tag choices (spec 日報 §1.1). */
export const JOURNAL_TAGS = ["集中できた", "割り込みが多い", "疲れた", "体調が悪い", "外出・移動", "会議が多い"] as const;

export function emptyDay(date: string): JournalDay {
  return { date, rating: null, tags: [], notes: [], consult: [], concerns: [], learned: "", tomorrowNote: "" };
}

export function isWritten(d: JournalDay): boolean {
  return d.rating !== null || d.tags.length > 0 || d.notes.length > 0 || d.consult.length > 0 || d.concerns.length > 0 || d.learned !== "" || d.tomorrowNote !== "";
}

function addDays(ymd: string, n: number): string {
  const [y, m, d] = ymd.split("-").map(Number);
  const t = new Date(Date.UTC(y, m - 1, d + n));
  return t.toISOString().slice(0, 10);
}

/** The date `delta` days away, or null when it would be after `today`. */
export function stepDate(date: string, delta: number, today: string): string | null {
  const next = addDays(date, delta);
  return next > today ? null : next;
}

export function applyPatch(d: JournalDay, p: JournalPatch): JournalDay {
  return { ...d, ...p };
}

export function tidyList(items: string[]): string[] {
  return items.map((s) => s.trim()).filter((s) => s !== "");
}

/**
 * The rows a list field shows after its items were reloaded: its own rows while they tidy to the
 * same items (typed text and a new empty row survive), the items when they really changed.
 */
export function rowsAfterReload(rows: string[], items: string[]): string[] {
  return sameItems(tidyList(rows), items) ? rows : items;
}

/** Whether two lists hold the same items in the same order. */
export function sameItems(a: string[], b: string[]): boolean {
  return a.length === b.length && a.every((t, i) => t === b[i]);
}

/**
 * The text a note field shows after its value was reloaded: its own text while it trims to the
 * reloaded value (the server trims, so a typed trailing line break or space survives), the
 * reloaded value when it really changed.
 */
export function textAfterReload(local: string, server: string): string {
  return local.trim() === server ? local : server;
}

export function moveItem(items: string[], index: number, delta: -1 | 1): string[] {
  const to = index + delta;
  if (to < 0 || to >= items.length) return items;
  const out = [...items];
  [out[index], out[to]] = [out[to], out[index]];
  return out;
}

export function firstLine(text: string): string {
  return text.split("\n").map((s) => s.trim()).find((s) => s !== "") ?? "";
}

const hasTag = (tag: string | null) => (d: JournalDay) => tag === null || d.tags.includes(tag);

export function writtenDays(days: JournalDay[], tag: string | null): JournalDay[] {
  return days.filter(isWritten).filter(hasTag(tag)).sort((a, b) => (a.date < b.date ? 1 : -1));
}

export function itemsAcross(days: JournalDay[], tag: string | null) {
  const ds = writtenDays(days, tag);
  return {
    consult: ds.flatMap((d) => d.consult.map((text) => ({ text, date: d.date }))),
    concerns: ds.flatMap((d) => d.concerns.map((text) => ({ text, date: d.date }))),
  };
}

export function ratings(days: JournalDay[]): Record<string, number> {
  const out: Record<string, number> = {};
  for (const d of days) if (d.rating !== null) out[d.date] = d.rating;
  return out;
}

const WEEKDAYS = ["日", "月", "火", "水", "木", "金", "土"] as const;
export { WEEKDAYS };

function weekdayIndex(ymd: string): number {
  const [y, m, d] = ymd.split("-").map(Number);
  return new Date(Date.UTC(y, m - 1, d)).getUTCDay();
}

/** "12月21日 (月)" */
export function dateLabel(ymd: string): string {
  const [, m, d] = ymd.split("-").map(Number);
  return `${m}月${d}日 (${WEEKDAYS[weekdayIndex(ymd)]})`;
}

/** "12月21日" */
export function monthDayLabel(ymd: string): string {
  const [, m, d] = ymd.split("-").map(Number);
  return `${m}月${d}日`;
}

/** "月曜日" */
export function weekdayName(ymd: string): string {
  return `${WEEKDAYS[weekdayIndex(ymd)]}曜日`;
}

/** The tags in the order of the fixed list, then any other tag in the order given. */
export function orderTags(tags: string[]): string[] {
  const known = (JOURNAL_TAGS as readonly string[]).filter((t) => tags.includes(t));
  return [...known, ...tags.filter((t) => !(JOURNAL_TAGS as readonly string[]).includes(t))];
}

/** Adds or removes `tag`, keeping the fixed list's order (other tags last). */
export function toggleTag(tags: string[], tag: string): string[] {
  return orderTags(tags.includes(tag) ? tags.filter((t) => t !== tag) : [...tags, tag]);
}

/** The tags used in `days`, in list order then others (for the filter menu). */
export function tagsPresent(days: JournalDay[]): string[] {
  return orderTags([...new Set(days.flatMap((d) => d.tags))]);
}

export function monthOf(ymd: string): string {
  return ymd.slice(0, 7);
}

export function shiftMonth(month: string, delta: number): string {
  const [y, m] = month.split("-").map(Number);
  const t = new Date(Date.UTC(y, m - 1 + delta, 1));
  return t.toISOString().slice(0, 7);
}

/** The cells of a month grid, week starting on Sunday: leading nulls, then every date of the month. */
export function monthGrid(month: string): (string | null)[] {
  const [y, m] = month.split("-").map(Number);
  const lead = new Date(Date.UTC(y, m - 1, 1)).getUTCDay();
  const count = new Date(Date.UTC(y, m, 0)).getUTCDate();
  const out: (string | null)[] = Array.from({ length: lead }, () => null);
  for (let d = 1; d <= count; d++) out.push(`${month}-${String(d).padStart(2, "0")}`);
  return out;
}

/** "作業メモ 2・相談 1・懸念 1": only the non-zero parts. */
export function countsText(d: JournalDay): string {
  const parts: string[] = [];
  if (d.notes.length) parts.push(`作業メモ ${d.notes.length}`);
  if (d.consult.length) parts.push(`相談 ${d.consult.length}`);
  if (d.concerns.length) parts.push(`懸念 ${d.concerns.length}`);
  return parts.join("・");
}

/** The sleep window in minutes from midnight of `day.date` (bed can be negative), or null without both ends. */
export function sleepWindowOf(day: HealthDay): { bed: number; wake: number } | null {
  const s = day.sleep;
  if (!s?.start || !s.end) return null;
  return { bed: minutesFrom(day.date, s.start), wake: minutesFrom(day.date, s.end) };
}

/**
 * Edits waiting for the autosave, kept per date so an edit is only ever saved to the day it was
 * typed on. A taken patch stays "in flight" until `done` (saved) or `fail` (put back), so a
 * reload during a save can still show the newest text.
 */
export class PatchQueue {
  private pending = new Map<string, JournalPatch>();
  private inFlight = new Map<string, JournalPatch>();

  add(date: string, p: JournalPatch): void {
    this.pending.set(date, { ...this.pending.get(date), ...p });
  }

  /** The oldest waiting date's patch; call `done` or `fail` for that date afterwards. */
  take(): { date: string; patch: JournalPatch } | null {
    for (const [date, patch] of this.pending) {
      this.pending.delete(date);
      this.inFlight.set(date, patch);
      return { date, patch };
    }
    return null;
  }

  done(date: string): void {
    this.inFlight.delete(date);
  }

  /** The save failed: queue the patch again under its date, under any newer edits. */
  fail(date: string): void {
    const sent = this.inFlight.get(date);
    this.inFlight.delete(date);
    if (sent) this.pending.set(date, { ...sent, ...this.pending.get(date) });
  }

  /** What is not yet saved for `date` (in flight, then waiting on top). */
  peek(date: string): JournalPatch {
    return { ...this.inFlight.get(date), ...this.pending.get(date) };
  }
}

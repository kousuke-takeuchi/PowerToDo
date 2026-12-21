import type { JournalDay, JournalPatch } from "../types/model";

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

// Task estimate (minutes): parsing of typed text and display.

export const ESTIMATE_CHOICES: number[] = [15, 30, 60, 120, 240];

const MAX_MINUTES = 1440;

const clamp = (n: number): number | null => {
  const m = Math.round(n);
  return Number.isFinite(m) && m >= 1 && m <= MAX_MINUTES ? m : null;
};

/** "90", "1h30m", "1.5h", "２時間", "45分", "1時間15分" -> minutes, or null when unreadable. */
export function parseEstimate(text: string): number | null {
  const s = text.normalize("NFKC").trim().toLowerCase().replace(/\s+/g, "");
  if (!s) return null;
  if (/^\d+(\.\d+)?$/.test(s)) return clamp(Number(s));
  const m = /^(?:(\d+(?:\.\d+)?)(?:h|時間))?(?:(\d+(?:\.\d+)?)(?:m|分))?$/.exec(s);
  if (!m || (m[1] === undefined && m[2] === undefined)) return null;
  return clamp(Number(m[1] ?? 0) * 60 + Number(m[2] ?? 0));
}

export function formatEstimate(min: number): string {
  const h = Math.floor(min / 60);
  const m = min % 60;
  if (h === 0) return `${m}分`;
  return m === 0 ? `${h}時間` : `${h}時間${m}分`;
}

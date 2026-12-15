import { useCallback, useEffect, useRef, useState } from "react";
import { api } from "../api/client";
import type { ProductivitySettings, ProductivitySummary } from "../types/model";
import { celebrationOnRead } from "./productivity";

const DEFAULT_SETTINGS: ProductivitySettings = { karma: true, dailyGoal: 5, weeklyGoal: 25, celebrate: true, daysOff: [6, 7], vacation: false };

/**
 * The productivity summary and settings (D-19). `refresh` reads both again; call it after a change that may have
 * recorded a completion. When the new summary reaches the day or week goal that the last one had not, and the
 * celebration is on, `onCelebrate` is told which. The first read only sets the baseline.
 */
export function useProductivity(onCelebrate: (kind: "day" | "week") => void, onError: (e: unknown) => void) {
  const [summary, setSummary] = useState<ProductivitySummary | null>(null);
  const [settings, setSettings] = useState<ProductivitySettings>(DEFAULT_SETTINGS);
  const last = useRef<ProductivitySummary | null>(null);
  const seq = useRef(0);
  const saving = useRef(0);
  const celebrate = useRef(onCelebrate);
  celebrate.current = onCelebrate;
  const fail = useRef(onError);
  fail.current = onError;

  const refresh = useCallback(async () => {
    const mine = ++seq.current;
    try {
      const [s, cfg] = await Promise.all([api.productivitySummary(), api.productivitySettings()]);
      if (mine !== seq.current) return; // a newer read is on its way
      const kind = celebrationOnRead(last.current, s, cfg);
      last.current = s;
      setSummary(s);
      if (saving.current === 0) setSettings(cfg); // a save in flight owns the settings until it ends
      if (kind) celebrate.current(kind);
    } catch {
      // Nothing is celebrated and the dialog keeps its last numbers; the next change reads again.
    }
  }, []);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  /** Saves at once; the summary is read again because the rules (days off, karma) change the numbers. A failure is reported and the saved values come back. */
  const save = useCallback(
    async (next: ProductivitySettings) => {
      saving.current++;
      setSettings(next);
      try {
        await api.setProductivitySettings(next);
      } catch (e) {
        fail.current(e);
      } finally {
        saving.current--;
        await refresh();
      }
    },
    [refresh],
  );

  return { summary, settings, refresh, save };
}

import { useCallback, useEffect, useRef, useState } from "react";
import { api } from "../api/client";
import type { CalendarLink, ProjectEvents } from "../types/model";
import { plusDays } from "./calendarTab";

const POLL_MS = 5 * 60_000;

/**
 * The events of every project that has a Google calendar, for `from` to `to`.
 * The backend fetches a calendar at most every 5 minutes (unless forced); this re-asks on start, every 5 minutes, and when the app
 * comes back to the front. A failure shows what was fetched before (the backend keeps it) and the reason per project.
 */
export function useCalendarEventsBetween(from: string, to: string, enabled = true) {
  const [events, setEvents] = useState<Record<string, ProjectEvents>>({});
  const [links, setLinks] = useState<Record<string, CalendarLink[]>>({});
  const seq = useRef(0);
  const refresh = useCallback(
    async (force = false) => {
      const mine = ++seq.current;
      try {
        const [l, e] = await Promise.all([api.calendarLinks(), api.calendarEvents(from, to, force)]);
        if (mine !== seq.current) return;
        setLinks(l);
        setEvents(e);
      } catch {
        // Not shown as an error banner: the next pull / focus tries again (the rows keep the earlier events).
      }
    },
    [from, to],
  );
  useEffect(() => setEvents({}), [from, to]);
  useEffect(() => {
    if (!enabled) return;
    void refresh(false);
    const id = window.setInterval(() => void refresh(false), POLL_MS);
    const onFocus = () => void refresh(false);
    window.addEventListener("focus", onFocus);
    document.addEventListener("visibilitychange", onFocus);
    return () => {
      window.clearInterval(id);
      window.removeEventListener("focus", onFocus);
      document.removeEventListener("visibilitychange", onFocus);
    };
  }, [refresh, enabled]);
  return { events, links, refresh };
}

/** Spec 2026-11-27: `today` to `today + days` (the lists). */
export function useCalendarEvents(today: string, days = 91, enabled = true) {
  return useCalendarEventsBetween(today, plusDays(today, days), enabled);
}

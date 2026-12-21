import { useCallback, useEffect, useRef, useState } from "react";
import { api } from "../api/client";
import { onActivityChanged, onJournalChanged, onMetricsChanged } from "../api/events";
import type { HealthDay, JournalAuto, JournalDay, JournalPatch } from "../types/model";
import { eventsOn } from "./calendarEvents";
import { applyPatch, emptyDay, PatchQueue, textAfterReload } from "./journal";
import { useCalendarEventsBetween } from "./useCalendarEvents";

const SAVE_MS = 1000;

function nextDay(ymd: string): string {
  const [y, m, d] = ymd.split("-").map(Number);
  return new Date(Date.UTC(y, m - 1, d + 1)).toISOString().slice(0, 10);
}

/** The daily report's state: the open date, every written day, the automatic parts and the autosave. */
export function useJournal(today: string, onError: (e: unknown) => void) {
  const [date, setDateRaw] = useState(today);
  const [days, setDays] = useState<JournalDay[]>([]);
  const [day, setDay] = useState<JournalDay>(() => emptyDay(today));
  const [auto, setAuto] = useState<JournalAuto | null>(null);
  const [autoFailed, setAutoFailed] = useState(false);
  const [health, setHealth] = useState<HealthDay | null>(null);
  const queue = useRef(new PatchQueue());
  const chain = useRef<Promise<void>>(Promise.resolve());
  const onErrorRef = useRef(onError);
  useEffect(() => {
    onErrorRef.current = onError;
  });
  const timer = useRef<number | undefined>(undefined);
  const dateRef = useRef(date);
  dateRef.current = date;
  const cal = useCalendarEventsBetween(date, nextDay(date));

  const loadDays = useCallback(async () => {
    try {
      const all = await api.journalDays();
      setDays(all);
      // keep text typed since the last autosave on top of the server copy
      const d = dateRef.current;
      const next = applyPatch(all.find((x) => x.date === d) ?? emptyDay(d), queue.current.peek(d));
      // the server trims the notes: text that trims to the reloaded value keeps its spaces and line breaks
      setDay((prev) =>
        prev.date === d
          ? { ...next, learned: textAfterReload(prev.learned, next.learned), tomorrowNote: textAfterReload(prev.tomorrowNote, next.tomorrowNote) }
          : next,
      );
    } catch (e) {
      onErrorRef.current(e);
    }
  }, []);

  const loadAuto = useCallback(async (d: string) => {
    try {
      setAuto(await api.journalAuto(d));
      setAutoFailed(false);
    } catch {
      setAutoFailed(true);
    }
    try {
      setHealth((await api.healthDays()).find((h) => h.date === d) ?? null);
    } catch {
      setHealth(null);
    }
  }, []);

  /** Saves the queued edits now (date change, leaving a field, closing). Saves never overlap. */
  const flush = useCallback((): Promise<void> => {
    window.clearTimeout(timer.current);
    const run = chain.current.then(async () => {
      for (;;) {
        const job = queue.current.take();
        if (!job) return;
        try {
          const saved = await api.journalSave(job.date, job.patch);
          queue.current.done(job.date);
          setDays((all) => [...all.filter((x) => x.date !== job.date), saved]);
        } catch (e) {
          queue.current.fail(job.date); // keep the edit under its own date; the next save tries again
          onErrorRef.current(e);
          return;
        }
      }
    });
    chain.current = run;
    return run;
  }, []);

  const save = useCallback(
    (p: JournalPatch) => {
      setDay((d) => applyPatch(d, p));
      queue.current.add(dateRef.current, p);
      window.clearTimeout(timer.current);
      timer.current = window.setTimeout(() => void flush(), SAVE_MS);
    },
    [flush],
  );

  const setDate = useCallback(
    (d: string) => {
      if (d > today) return; // future dates cannot be opened
      void flush().then(() => {
        setDateRaw(d);
      });
    },
    [flush, today],
  );

  useEffect(() => {
    setDay(applyPatch(days.find((d) => d.date === date) ?? emptyDay(date), queue.current.peek(date)));
    void loadAuto(date);
    // days is read only to seed the page when the date changes
  }, [date, loadAuto]);
  useEffect(() => void loadDays(), [loadDays]);
  useEffect(() => onJournalChanged(() => void loadDays()), [loadDays]);
  useEffect(() => onActivityChanged(() => void loadAuto(dateRef.current)), [loadAuto]);
  useEffect(() => onMetricsChanged(() => void loadAuto(dateRef.current)), [loadAuto]);
  useEffect(() => () => void flush(), [flush]); // closing the page saves what is waiting
  useEffect(() => {
    const onHide = () => void flush();
    // iPhone (WKWebView) sends visibilitychange, not pagehide, when the app goes to the background
    const onVisibility = () => {
      if (document.visibilityState === "hidden") void flush();
    };
    window.addEventListener("pagehide", onHide);
    document.addEventListener("visibilitychange", onVisibility);
    return () => {
      window.removeEventListener("pagehide", onHide);
      document.removeEventListener("visibilitychange", onVisibility);
    };
  }, [flush]);

  return {
    date,
    setDate,
    day,
    days,
    auto,
    autoFailed,
    health,
    events: eventsOn(cal.events, date),
    tomorrowEvents: eventsOn(cal.events, nextDay(date)),
    save,
    flush,
  };
}

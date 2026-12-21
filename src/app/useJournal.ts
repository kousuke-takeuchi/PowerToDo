import { useCallback, useEffect, useRef, useState } from "react";
import { api } from "../api/client";
import { onActivityChanged, onJournalChanged, onMetricsChanged } from "../api/events";
import type { HealthDay, JournalAuto, JournalDay, JournalPatch } from "../types/model";
import { eventsOn } from "./calendarEvents";
import { applyPatch, emptyDay, PatchQueue } from "./journal";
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
  const timer = useRef<number | undefined>(undefined);
  const dateRef = useRef(date);
  dateRef.current = date;
  const cal = useCalendarEventsBetween(date, nextDay(date));

  const loadDays = useCallback(async () => {
    try {
      const all = await api.journalDays();
      setDays(all);
      // keep text typed since the last autosave on top of the server copy
      setDay(applyPatch(all.find((d) => d.date === dateRef.current) ?? emptyDay(dateRef.current), queue.current.peek()));
    } catch (e) {
      onError(e);
    }
  }, [onError]);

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

  /** Saves the queued edits now (date change, leaving a field, closing). */
  const flush = useCallback(async () => {
    window.clearTimeout(timer.current);
    const p = queue.current.takePending();
    if (!p) return;
    const d = dateRef.current;
    try {
      const saved = await api.journalSave(d, p);
      setDays((all) => [...all.filter((x) => x.date !== d), saved]);
    } catch (e) {
      queue.current.add(p); // keep the edit; the next save tries again
      onError(e);
    }
  }, [onError]);

  const save = useCallback(
    (p: JournalPatch) => {
      setDay((d) => applyPatch(d, p));
      queue.current.add(p);
      window.clearTimeout(timer.current);
      timer.current = window.setTimeout(() => void flush(), SAVE_MS);
    },
    [flush],
  );

  const setDate = useCallback(
    (d: string) => {
      void flush().then(() => {
        setDateRaw(d);
      });
    },
    [flush],
  );

  useEffect(() => {
    setDay(days.find((d) => d.date === date) ?? emptyDay(date));
    void loadAuto(date);
    // days is read only to seed the page when the date changes
  }, [date, loadAuto]);
  useEffect(() => void loadDays(), [loadDays]);
  useEffect(() => onJournalChanged(() => void loadDays()), [loadDays]);
  useEffect(() => onActivityChanged(() => void loadAuto(dateRef.current)), [loadAuto]);
  useEffect(() => onMetricsChanged(() => void loadAuto(dateRef.current)), [loadAuto]);
  useEffect(() => () => void flush(), [flush]); // closing the page saves what is waiting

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

import { DailyReport } from "../views/DailyReport";
import { useJournal } from "./useJournal";

/** The 日報 screen of the desktop app: the page (D-21) on top of `useJournal`'s state and autosave. */
export function JournalScreen({ today, onError }: { today: string; onError: (e: unknown) => void }) {
  const j = useJournal(today, onError);
  return (
    <DailyReport
      today={today}
      date={j.date}
      day={j.day}
      days={j.days}
      auto={j.auto}
      autoFailed={j.autoFailed}
      health={j.health}
      events={j.events}
      tomorrowEvents={j.tomorrowEvents}
      onDate={j.setDate}
      onSave={j.save}
      onBlur={() => void j.flush()}
    />
  );
}

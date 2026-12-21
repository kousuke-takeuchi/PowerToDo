import { useEffect, useRef, useState } from "react";
import type React from "react";
import { CalendarDays, ChevronLeft, ChevronRight, List } from "lucide-react";
import type { ShownEvent } from "../app/calendarEvents";
import { countsText, dateLabel, firstLine, itemsAcross, monthDayLabel, monthOf, ratings, stepDate, tagsPresent, weekdayName, writtenDays } from "../app/journal";
import type { HealthDay, JournalAuto, JournalDay, JournalPatch } from "../types/model";
import {
  AutoLabel,
  Block,
  DoneList,
  EventList,
  FieldLabel,
  HealthBlock,
  ListField,
  NoteField,
  OpenTaskRow,
  RatingCalendar,
  RatingPicker,
  TagChip,
  TagPicker,
} from "./journal/JournalFields";

export type DailyReportMode = "day" | "byDate" | "byItem";

export type DailyReportProps = {
  today: string;
  date: string;
  day: JournalDay;
  days: JournalDay[];
  /** null while it is being read. */
  auto: JournalAuto | null;
  /** The automatic parts could not be read. */
  autoFailed: boolean;
  health: HealthDay | null;
  events: ShownEvent[];
  tomorrowEvents: ShownEvent[];
  onDate: (d: string) => void;
  onSave: (p: JournalPatch) => void;
  /** A text field was left: save now. */
  onBlur: () => void;
  /** Stories: where the page starts. */
  initialMode?: DailyReportMode;
};

const iconBtn: React.CSSProperties = { width: 32, height: 32, borderRadius: 6, border: 0, background: "transparent", color: "var(--color-text-secondary)", display: "grid", placeItems: "center", cursor: "pointer", padding: 0, fontFamily: "var(--font-body)" };
const h1: React.CSSProperties = { margin: 0, fontSize: 22, fontWeight: 700 };

/**
 * 日報 (D-21 / D-21b / D-21c)。1 日のページ (左に手で書く欄と自動の欄、右にカレンダーとヘルスケア) と、その一覧 (日付ごと / 項目ごと)。
 * 保存のボタンは無い: 入力のたびに onSave を呼ぶ (保存の間引きは親のフック)。
 */
export function DailyReport(p: DailyReportProps) {
  const [mode, setMode] = useState<DailyReportMode>(p.initialMode ?? "day");
  const [tag, setTag] = useState<string | null>(null);
  const [side, setSide] = useState(true);

  if (mode === "day") {
    const next = stepDate(p.date, 1, p.today);
    const prev = stepDate(p.date, -1, p.today) as string;
    const shownRatings = { ...ratings(p.days) };
    if (p.day.rating !== null) shownRatings[p.date] = p.day.rating;
    else delete shownRatings[p.date];
    const events = p.events;
    return (
      <div style={{ fontFamily: "var(--font-body)" }}>
        <div style={{ display: "flex", alignItems: "center", gap: 16 }}>
          <div style={{ display: "flex", alignItems: "center", gap: 10, fontSize: 15, fontWeight: 600 }}>
            <button type="button" aria-label="前の日" onClick={() => p.onDate(prev)} style={{ ...iconBtn, width: 18, height: 18 }}>
              <ChevronLeft size={18} />
            </button>
            <h1 style={h1}>{dateLabel(p.date)}</h1>
            <button
              type="button"
              aria-label="次の日"
              disabled={next === null}
              onClick={() => next && p.onDate(next)}
              style={{ ...iconBtn, width: 18, height: 18, color: next === null ? "var(--color-border)" : "var(--color-text-secondary)", cursor: next === null ? "default" : "pointer" }}
            >
              <ChevronRight size={18} />
            </button>
          </div>
          <div style={{ marginLeft: "auto", display: "flex", gap: 4 }}>
            <button
              type="button"
              aria-label="カレンダー"
              aria-pressed={side}
              onClick={() => setSide((s) => !s)}
              style={{ ...iconBtn, background: side ? "var(--color-bg-hover)" : "transparent", color: side ? "var(--color-text-primary)" : "var(--color-text-secondary)" }}
            >
              <CalendarDays size={18} />
            </button>
            <button type="button" aria-label="一覧" onClick={() => setMode("byDate")} style={iconBtn}>
              <List size={18} />
            </button>
          </div>
        </div>
        <div key={p.date} style={{ display: "flex", gap: 40, marginTop: 8 }}>
          <div style={{ width: 680, maxWidth: "100%", flexShrink: 1 }}>
            <div style={{ display: "flex", gap: 32 }}>
              <div style={{ flex: 1, minWidth: 0 }}>
                <Block>
                  <FieldLabel>今日の評価</FieldLabel>
                  <RatingPicker value={p.day.rating} onChange={(rating) => p.onSave({ rating })} />
                </Block>
                <Block>
                  <AutoLabel>やったこと</AutoLabel>
                  {p.autoFailed ? <div style={{ fontSize: 13, color: "var(--color-text-secondary)", padding: "5px 0" }}>読めませんでした</div> : <DoneList items={p.auto?.done ?? []} />}
                </Block>
                {events.length > 0 && (
                  <Block>
                    <AutoLabel>今日の予定</AutoLabel>
                    <EventList events={events} />
                  </Block>
                )}
                <Block>
                  <FieldLabel>わかったこと</FieldLabel>
                  <NoteField label="わかったこと" value={p.day.learned} onChange={(learned) => p.onSave({ learned })} onBlur={p.onBlur} />
                </Block>
              </div>
              <div style={{ flex: 1, minWidth: 0 }}>
                <Block>
                  <FieldLabel>タグ</FieldLabel>
                  <TagPicker value={p.day.tags} onChange={(tags) => p.onSave({ tags })} />
                </Block>
                <Block>
                  <FieldLabel>作業メモ</FieldLabel>
                  <ListField label="作業メモ" items={p.day.notes} addLabel="作業メモを追加" onChange={(notes) => p.onSave({ notes })} onBlur={p.onBlur} />
                </Block>
                <Block>
                  <FieldLabel>相談したいこと</FieldLabel>
                  <ListField label="相談したいこと" items={p.day.consult} addLabel="相談したいことを追加" onChange={(consult) => p.onSave({ consult })} onBlur={p.onBlur} />
                </Block>
                <Block>
                  <FieldLabel>懸念点</FieldLabel>
                  <ListField label="懸念点" items={p.day.concerns} addLabel="懸念点を追加" onChange={(concerns) => p.onSave({ concerns })} onBlur={p.onBlur} />
                </Block>
                <Block>
                  <AutoLabel>明日</AutoLabel>
                  {(p.auto?.tomorrow ?? []).map((t) => (
                    <OpenTaskRow key={`${t.project}-${t.no}`} title={t.title} project={t.project} />
                  ))}
                  <EventList events={p.tomorrowEvents} />
                  <FieldLabel style={{ marginTop: 10 }}>明日へのメモ</FieldLabel>
                  <NoteField label="明日へのメモ" value={p.day.tomorrowNote} onChange={(tomorrowNote) => p.onSave({ tomorrowNote })} onBlur={p.onBlur} />
                </Block>
              </div>
            </div>
          </div>
          {side && (
            <div style={{ width: 324, flexShrink: 0, paddingTop: 12 }}>
              <RatingCalendar month={monthOf(p.date)} date={p.date} today={p.today} ratings={shownRatings} onPick={p.onDate} />
              <HealthBlock health={p.health} points={p.auto?.points ?? null} />
            </div>
          )}
        </div>
      </div>
    );
  }

  const back = (
    <button type="button" aria-label="戻る" onClick={() => setMode("day")} style={iconBtn}>
      <ChevronLeft size={18} />
    </button>
  );
  const open = (date: string) => {
    p.onDate(date);
    setMode("day");
  };
  const rowReset: React.CSSProperties = { border: 0, borderBottom: "1px solid var(--color-border)", background: "transparent", width: "100%", textAlign: "left", color: "inherit", fontFamily: "var(--font-body)", cursor: "pointer" };

  return (
    <div style={{ fontFamily: "var(--font-body)" }}>
      <div style={{ display: "flex", alignItems: "center", gap: 16 }}>
        {back}
        <h1 style={h1}>日報の一覧</h1>
      </div>
      <div style={{ display: "flex", alignItems: "center", gap: 24, marginTop: 18 }}>
        <div role="tablist" aria-label="表示" style={{ width: 240, height: 36, borderRadius: 18, background: "var(--color-bg-hover)", display: "flex", padding: 3, boxSizing: "border-box" }}>
          {(
            [
              ["byDate", "日付ごと"],
              ["byItem", "項目ごと"],
            ] as const
          ).map(([m, label]) => (
            <button
              key={m}
              type="button"
              role="tab"
              aria-selected={mode === m}
              onClick={() => setMode(m)}
              style={{
                flex: 1,
                border: 0,
                display: "grid",
                placeItems: "center",
                fontSize: 14,
                borderRadius: 15,
                fontFamily: "var(--font-body)",
                cursor: "pointer",
                background: mode === m ? "var(--color-bg)" : "transparent",
                color: "var(--color-text-primary)",
                boxShadow: mode === m ? "0 1px 3px rgba(0,0,0,.12)" : undefined,
                fontWeight: mode === m ? 600 : 400,
              }}
            >
              {label}
            </button>
          ))}
        </div>
        <TagFilter value={tag} tags={tagsPresent(p.days)} onChange={setTag} />
      </div>
      <div style={{ width: 760, maxWidth: "100%", marginTop: 10 }}>
        {mode === "byDate" ? (
          writtenDays(p.days, tag).map((d) => (
            <button key={d.date} type="button" onClick={() => open(d.date)} style={{ ...rowReset, display: "flex", alignItems: "center", gap: 14, padding: "12px 0" }}>
              <div style={{ width: 104, fontSize: 14, fontWeight: 600 }}>
                {monthDayLabel(d.date)}
                <small style={{ display: "block", fontSize: 11, color: "var(--color-text-secondary)", fontWeight: 400 }}>{weekdayName(d.date)}</small>
              </div>
              <span
                style={{
                  width: 26,
                  height: 26,
                  borderRadius: 13,
                  display: "grid",
                  placeItems: "center",
                  fontSize: 12,
                  fontWeight: 700,
                  flexShrink: 0,
                  background: d.rating === null ? "var(--color-bg-hover)" : d.rating <= 3 ? "#EFA59C" : "var(--color-accent)",
                  color: d.rating === null ? "var(--color-text-muted)" : "#FFFFFF" /* white on accent */,
                }}
              >
                {d.rating}
              </span>
              <div style={{ flex: 1, minWidth: 0 }}>
                {d.tags.length > 0 && (
                  <div style={{ display: "flex", flexWrap: "wrap", gap: 4 }}>
                    {d.tags.map((t) => (
                      <TagChip key={t} label={t} small />
                    ))}
                  </div>
                )}
                <div style={{ fontSize: 13, color: firstLine(d.learned) ? "var(--color-text-primary)" : "var(--color-text-muted)", whiteSpace: "nowrap", overflow: "hidden", textOverflow: "ellipsis", marginTop: 4 }}>
                  {firstLine(d.learned) || "わかったことは無し"}
                </div>
              </div>
              <span style={{ fontSize: 12, color: "var(--color-text-secondary)", whiteSpace: "nowrap" }}>{countsText(d)}</span>
            </button>
          ))
        ) : (
          <ItemSections rows={itemsAcross(p.days, tag)} onOpen={open} rowStyle={rowReset} />
        )}
      </div>
    </div>
  );
}

function ItemSections({ rows, onOpen, rowStyle }: { rows: ReturnType<typeof itemsAcross>; onOpen: (d: string) => void; rowStyle: React.CSSProperties }) {
  return (
    <>
      {(
        [
          ["相談したいこと", rows.consult],
          ["懸念点", rows.concerns],
        ] as const
      ).map(([title, list]) =>
        list.length === 0 ? null : (
          <section key={title}>
            <div style={{ fontSize: 13, color: "var(--color-text-secondary)", fontWeight: 600, margin: "18px 0 2px" }}>{title}</div>
            {list.map((r, i) => (
              <button key={`${r.date}-${i}`} type="button" onClick={() => onOpen(r.date)} style={{ ...rowStyle, display: "flex", alignItems: "center", gap: 12, padding: "10px 0", fontSize: 14 }}>
                {r.text}
                <span style={{ marginLeft: "auto", fontSize: 12, color: "var(--color-text-secondary)", whiteSpace: "nowrap" }}>{monthDayLabel(r.date)}</span>
              </button>
            ))}
          </section>
        ),
      )}
    </>
  );
}

/** 「タグ: [すべてのタグ ▾]」: a menu of すべてのタグ and the tags used in the written days. */
function TagFilter({ value, tags, onChange }: { value: string | null; tags: string[]; onChange: (t: string | null) => void }) {
  const [open, setOpen] = useState(false);
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open) return;
    const down = (e: MouseEvent) => {
      if (!ref.current?.contains(e.target as Node)) setOpen(false);
    };
    const key = (e: KeyboardEvent) => e.key === "Escape" && setOpen(false);
    document.addEventListener("mousedown", down);
    document.addEventListener("keydown", key);
    return () => {
      document.removeEventListener("mousedown", down);
      document.removeEventListener("keydown", key);
    };
  }, [open]);
  const item: React.CSSProperties = { display: "block", width: "100%", textAlign: "left", border: 0, background: "transparent", color: "var(--color-text-primary)", fontFamily: "var(--font-body)", fontSize: 13, padding: "6px 12px", cursor: "pointer" };
  return (
    <div ref={ref} style={{ position: "relative", display: "flex", alignItems: "center", gap: 8, fontSize: 13, color: "var(--color-text-secondary)" }}>
      タグ:
      <button
        type="button"
        aria-haspopup="menu"
        aria-expanded={open}
        onClick={() => setOpen((o) => !o)}
        style={{ border: 0, height: 22, padding: "0 8px", borderRadius: 11, background: "var(--color-bg-hover)", color: "var(--color-text-primary)", fontFamily: "var(--font-body)", fontSize: 11, cursor: "pointer" }}
      >
        {value ?? "すべてのタグ"} ▾
      </button>
      {open && (
        <div role="menu" style={{ position: "absolute", left: 36, top: 28, zIndex: 5, minWidth: 140, padding: "4px 0", background: "var(--color-bg)", border: "1px solid var(--color-border)", borderRadius: 8, boxShadow: "0 4px 14px rgba(0,0,0,.12)" }}>
          {[null, ...tags].map((t) => (
            <button
              key={t ?? "all"}
              type="button"
              role="menuitemradio"
              aria-checked={value === t}
              style={{ ...item, fontWeight: value === t ? 600 : 400 }}
              onClick={() => {
                onChange(t);
                setOpen(false);
              }}
            >
              {t ?? "すべてのタグ"}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}

import { useState } from "react";
import type React from "react";
import { CalendarDays, ChevronLeft, ChevronRight, List } from "lucide-react";
import { dateLabel, firstLine, itemsAcross, monthDayLabel, monthOf, ratings, stepDate, tagsPresent, weekdayName, writtenDays } from "../../app/journal";
import type { MobileTab } from "../../app/mobileNav";
import type { DailyReportProps } from "../DailyReport";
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
} from "../journal/JournalFields";
import { BottomSheet, SheetCard, SheetRow } from "./BottomSheet";
import { MobileShell } from "./MobileShell";

export type MobileDailyReportProps = DailyReportProps & {
  onBack: () => void;
  banner?: React.ReactNode;
  onTabChange?: (t: MobileTab) => void;
  /** Stories: a shell as tall and wide as its container (M-25 is a long page), without the tab bar the design frames leave out. */
  contained?: boolean;
};

const dateBtn: React.CSSProperties = { width: 28, height: 28, border: 0, background: "transparent", padding: 0, display: "grid", placeItems: "center", cursor: "pointer", fontFamily: "var(--font-body)" };
const rowReset: React.CSSProperties = { border: 0, borderBottom: "1px solid var(--color-border)", background: "transparent", width: "100%", textAlign: "left", color: "inherit", fontFamily: "var(--font-body)", cursor: "pointer", padding: 0 };

/**
 * 日報 on iPhone (M-25 / M-25b / M-25c): the day as one column, and the list (日付ごと / 項目ごと).
 * No save button: every edit goes to `onSave` (the hook throttles); leaving a text field calls `onBlur`.
 */
export function MobileDailyReport(p: MobileDailyReportProps) {
  const [mode, setMode] = useState<NonNullable<DailyReportProps["initialMode"]>>(p.initialMode ?? "day");
  const [tag, setTag] = useState<string | null>(null);
  const [sheet, setSheet] = useState<"calendar" | "tag" | null>(null);
  const shell = { fill: !p.contained, contained: p.contained, banner: p.banner, today: p.today, tab: p.contained ? undefined : ("browse" as const), onTabChange: p.onTabChange };

  if (mode === "day") {
    const next = stepDate(p.date, 1, p.today);
    const prev = stepDate(p.date, -1, p.today) as string;
    const shownRatings = { ...ratings(p.days) };
    if (p.day.rating !== null) shownRatings[p.date] = p.day.rating;
    else delete shownRatings[p.date];
    return (
      <MobileShell
        {...shell}
        title="日報"
        onBack={p.onBack}
        actions={[
          { icon: CalendarDays, label: "カレンダー", onClick: () => setSheet("calendar") },
          { icon: List, label: "一覧", onClick: () => setMode("byDate") },
        ]}
        overlay={
          <BottomSheet fill={!p.contained} open={sheet === "calendar"} title="カレンダー" onClose={() => setSheet(null)}>
            <RatingCalendar
              month={monthOf(p.date)}
              date={p.date}
              today={p.today}
              ratings={shownRatings}
              onPick={(d) => {
                p.onDate(d);
                setSheet(null);
              }}
            />
          </BottomSheet>
        }
      >
        <div style={{ display: "flex", justifyContent: "center", margin: "2px 0 4px" }}>
          <div style={{ display: "flex", alignItems: "center", gap: 10, fontSize: 15, fontWeight: 600 }}>
            <button type="button" aria-label="前の日" onClick={() => p.onDate(prev)} style={{ ...dateBtn, color: "var(--color-text-secondary)" }}>
              <ChevronLeft size={18} />
            </button>
            <span>{dateLabel(p.date)}</span>
            <button
              type="button"
              aria-label="次の日"
              disabled={next === null}
              onClick={() => next && p.onDate(next)}
              style={{ ...dateBtn, color: next === null ? "var(--color-border)" : "var(--color-text-secondary)", cursor: next === null ? "default" : "pointer" }}
            >
              <ChevronRight size={18} />
            </button>
          </div>
        </div>
        <div key={p.date} style={{ padding: "0 16px" }}>
          <Block>
            <FieldLabel>今日の評価</FieldLabel>
            <RatingPicker value={p.day.rating} onChange={(rating) => p.onSave({ rating })} size={40} />
          </Block>
          <Block>
            <FieldLabel>タグ</FieldLabel>
            <TagPicker value={p.day.tags} onChange={(tags) => p.onSave({ tags })} />
          </Block>
          <Block>
            <AutoLabel>やったこと</AutoLabel>
            {p.autoFailed ? <div style={{ fontSize: 13, color: "var(--color-text-secondary)", padding: "5px 0" }}>読めませんでした</div> : <DoneList items={p.auto?.done ?? []} />}
          </Block>
          <Block>
            <FieldLabel>作業メモ</FieldLabel>
            <ListField mobile label="作業メモ" items={p.day.notes} addLabel="作業メモを追加" onChange={(notes) => p.onSave({ notes })} onBlur={p.onBlur} />
          </Block>
          {p.events.length > 0 && (
            <Block>
              <AutoLabel>今日の予定</AutoLabel>
              <EventList events={p.events} />
            </Block>
          )}
          <Block>
            <FieldLabel>相談したいこと</FieldLabel>
            <ListField mobile label="相談したいこと" items={p.day.consult} addLabel="相談したいことを追加" onChange={(consult) => p.onSave({ consult })} onBlur={p.onBlur} />
          </Block>
          <Block>
            <FieldLabel>懸念点</FieldLabel>
            <ListField mobile label="懸念点" items={p.day.concerns} addLabel="懸念点を追加" onChange={(concerns) => p.onSave({ concerns })} onBlur={p.onBlur} />
          </Block>
          <Block>
            <FieldLabel>わかったこと</FieldLabel>
            <NoteField mobile label="わかったこと" value={p.day.learned} onChange={(learned) => p.onSave({ learned })} onBlur={p.onBlur} />
          </Block>
          <Block>
            <AutoLabel>明日</AutoLabel>
            {(p.auto?.tomorrow ?? []).map((t) => (
              <OpenTaskRow key={`${t.project}-${t.no}`} title={t.title} project={t.project} />
            ))}
            <EventList events={p.tomorrowEvents} />
            <FieldLabel style={{ marginTop: 10 }}>明日へのメモ</FieldLabel>
            <NoteField mobile label="明日へのメモ" value={p.day.tomorrowNote} onChange={(tomorrowNote) => p.onSave({ tomorrowNote })} onBlur={p.onBlur} />
          </Block>
          <HealthBlock plain health={p.health} points={p.auto?.points ?? null} />
        </div>
      </MobileShell>
    );
  }

  const open = (date: string) => {
    p.onDate(date);
    setMode("day");
  };
  const tags = tagsPresent(p.days);
  return (
    <MobileShell
      {...shell}
      title="日報の一覧"
      onBack={() => setMode("day")}
      overlay={
        <BottomSheet fill={!p.contained} open={sheet === "tag"} title="タグ" onClose={() => setSheet(null)}>
          <SheetCard>
            {[null, ...tags].map((t) => (
              <SheetRow
                key={t ?? "all"}
                label={t ?? "すべてのタグ"}
                selected={tag === t}
                onClick={() => {
                  setTag(t);
                  setSheet(null);
                }}
              />
            ))}
          </SheetCard>
        </BottomSheet>
      }
    >
      <div style={{ padding: "0 16px" }}>
        <div role="tablist" aria-label="表示" style={{ height: 36, borderRadius: 18, background: "var(--color-bg-hover)", display: "flex", padding: 3, boxSizing: "border-box" }}>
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
        <div style={{ margin: "12px 0 4px", display: "flex", alignItems: "center", gap: 8, fontSize: 13, color: "var(--color-text-secondary)" }}>
          タグ:
          <button
            type="button"
            aria-haspopup="dialog"
            onClick={() => setSheet("tag")}
            style={{ border: 0, height: 22, padding: "0 8px", borderRadius: 11, background: "var(--color-bg-hover)", color: "var(--color-text-primary)", fontFamily: "var(--font-body)", fontSize: 11, cursor: "pointer" }}
          >
            {tag ?? "すべてのタグ"} ▾
          </button>
        </div>
        {mode === "byDate" ? (
          writtenDays(p.days, tag).map((d) => (
            <button key={d.date} type="button" onClick={() => open(d.date)} style={{ ...rowReset, display: "flex", alignItems: "center", gap: 14, padding: "12px 0" }}>
              <div style={{ width: 64, fontSize: 13, fontWeight: 600 }}>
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
            </button>
          ))
        ) : (
          (
            [
              ["相談したいこと", itemsAcross(p.days, tag).consult],
              ["懸念点", itemsAcross(p.days, tag).concerns],
            ] as const
          ).map(([title, list]) =>
            list.length === 0 ? null : (
              <section key={title}>
                <div style={{ fontSize: 13, color: "var(--color-text-secondary)", fontWeight: 600, margin: "18px 0 2px" }}>{title}</div>
                {list.map((r, i) => (
                  <button key={`${r.date}-${i}`} type="button" onClick={() => open(r.date)} style={{ ...rowReset, display: "flex", alignItems: "center", gap: 12, padding: "10px 0", fontSize: 14 }}>
                    {r.text}
                    <span style={{ marginLeft: "auto", fontSize: 12, color: "var(--color-text-secondary)", whiteSpace: "nowrap" }}>{monthDayLabel(r.date)}</span>
                  </button>
                ))}
              </section>
            )
          )
        )}
      </div>
    </MobileShell>
  );
}

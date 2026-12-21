import { useEffect, useLayoutEffect, useRef, useState } from "react";
import type React from "react";
import { Check, ChevronLeft, ChevronRight, MoreHorizontal, Plus } from "lucide-react";
import { dayValue, formatItem, formatWindow } from "../../app/analysis";
import { eventTimeLabel, type ShownEvent } from "../../app/calendarEvents";
import { JOURNAL_TAGS, moveItem, monthGrid, monthOf, orderTags, rowsAfterReload, sameItems, shiftMonth, sleepWindowOf, tidyList, toggleTag, WEEKDAYS } from "../../app/journal";
import type { HealthDay, JournalDoneItem } from "../../types/model";

// Shared by the desktop page (D-21) and the iPhone page (M-25): the look follows D-21.html / M-25.html.

const LABEL_GREY = "var(--color-text-secondary)";
/** The calendar dot per rating (1 light .. 5 dark), as in the design. */
const RATING_DOT = ["#F6C9C4", "#EFA59C", "#E8857A", "#E06657", "#DC4C3E"];
const font: React.CSSProperties = { fontFamily: "var(--font-body)" };
const reset: React.CSSProperties = { border: 0, background: "transparent", padding: 0, ...font, color: "inherit", cursor: "pointer" };

/** A section label (`.lbl`). */
export function FieldLabel({ children, style }: { children: React.ReactNode; style?: React.CSSProperties }) {
  return <div style={{ fontSize: 13, color: LABEL_GREY, fontWeight: 600, margin: "0 0 6px", display: "flex", alignItems: "center", gap: 6, ...style }}>{children}</div>;
}

/** A section label with the small 「自動」 mark (`.lbl .auto`). */
export function AutoLabel({ children }: { children: React.ReactNode }) {
  return (
    <FieldLabel>
      {children}
      <span style={{ fontSize: 10, color: LABEL_GREY, border: "1px solid var(--color-border)", borderRadius: 4, padding: "0 4px", fontWeight: 400 }}>自動</span>
    </FieldLabel>
  );
}

/** A block of the page (`.blk`): padding and a line below. */
export function Block({ children }: { children: React.ReactNode }) {
  return <div style={{ padding: "12px 0", borderBottom: "1px solid var(--color-border)" }}>{children}</div>;
}

export function RatingPicker({ value, onChange, size = 36 }: { value: number | null; onChange: (v: number | null) => void; size?: number }) {
  return (
    <div role="group" aria-label="今日の評価" style={{ display: "flex", gap: 10 }}>
      {[1, 2, 3, 4, 5].map((n) => {
        const on = value === n;
        return (
          <button
            key={n}
            type="button"
            aria-label={`評価 ${n}`}
            aria-pressed={on}
            onClick={() => onChange(on ? null : n)}
            style={{
              ...reset,
              width: size,
              height: size,
              borderRadius: size / 2,
              border: `1.5px solid ${on ? "var(--color-accent)" : "var(--color-border)"}`,
              background: on ? "var(--color-accent)" : "transparent",
              color: on ? "#FFFFFF" /* white on accent */ : "var(--color-text-secondary)",
              display: "grid",
              placeItems: "center",
              fontSize: 14,
              fontWeight: on ? 700 : 400,
            }}
          >
            {n}
          </button>
        );
      })}
    </div>
  );
}

/** A tag chip (`.tag`); `small` is the list's `.tag.sm`. */
export function TagChip({ label, on, small, onClick }: { label: string; on?: boolean; small?: boolean; onClick?: () => void }) {
  const style: React.CSSProperties = {
    ...reset,
    height: small ? 22 : 30,
    padding: small ? "0 8px" : "0 12px",
    borderRadius: small ? 11 : 15,
    display: "inline-flex",
    alignItems: "center",
    fontSize: small ? 11 : 13,
    background: on ? "var(--color-accent-soft)" : "var(--color-bg-hover)",
    color: on ? "var(--color-accent)" : "var(--color-text-primary)",
    boxShadow: on ? "inset 0 0 0 1px color-mix(in srgb, var(--color-accent) 40%, transparent)" : undefined,
    fontWeight: on ? 600 : 400,
    cursor: onClick ? "pointer" : "default",
  };
  return onClick ? (
    <button type="button" aria-pressed={!!on} onClick={onClick} style={style}>
      {label}
    </button>
  ) : (
    <span style={style}>{label}</span>
  );
}

export function TagPicker({ value, onChange }: { value: string[]; onChange: (v: string[]) => void }) {
  const known = JOURNAL_TAGS as readonly string[];
  const extra = orderTags(value).filter((t) => !known.includes(t));
  return (
    <div role="group" aria-label="タグ" style={{ display: "flex", flexWrap: "wrap", gap: 8 }}>
      {[...known, ...extra].map((t) => (
        <TagChip key={t} label={t} on={value.includes(t)} onClick={() => onChange(toggleTag(value, t))} />
      ))}
    </div>
  );
}

const bullet: React.CSSProperties = { width: 5, height: 5, borderRadius: 3, background: LABEL_GREY, flexShrink: 0 };

/** `mobile`: 16 px so iPhone does not zoom on focus. */
export function ListField({ label, items, addLabel, onChange, onBlur, mobile }: { label: string; items: string[]; addLabel: string; onChange: (v: string[]) => void; onBlur?: () => void; mobile?: boolean }) {
  const [rows, setRows] = useState<string[]>(items);
  const [menu, setMenu] = useState<number | null>(null);
  const [near, setNear] = useState<number | null>(null);
  const inputs = useRef<(HTMLTextAreaElement | null)[]>([]);
  const focusNext = useRef<number | null>(null);
  const wrap = useRef<HTMLDivElement>(null);

  // Another device or date changed the items: take them (a row typed here that tidies to the same items stays).
  useEffect(() => {
    setRows((r) => rowsAfterReload(r, items));
  }, [items]);
  // Each row grows with its text (like NoteField); a width change (rotation) re-measures.
  useLayoutEffect(() => {
    for (const el of inputs.current) {
      if (!el) continue;
      el.style.height = "auto";
      el.style.height = `${el.scrollHeight}px`;
    }
  });
  useEffect(() => {
    if (focusNext.current !== null) {
      inputs.current[focusNext.current]?.focus();
      focusNext.current = null;
    }
  });
  useEffect(() => {
    if (menu === null) return;
    const down = (e: MouseEvent) => {
      if (!wrap.current?.contains(e.target as Node)) setMenu(null);
    };
    const key = (e: KeyboardEvent) => e.key === "Escape" && setMenu(null);
    document.addEventListener("mousedown", down);
    document.addEventListener("keydown", key);
    return () => {
      document.removeEventListener("mousedown", down);
      document.removeEventListener("keydown", key);
    };
  }, [menu]);

  // An added empty row (or one that tidies to the same items) is not a change: saving it would stamp
  // `[]` on an empty list and beat another device's list that has not synced yet.
  const commit = (next: string[]) => {
    const tidy = tidyList(next);
    if (!sameItems(tidy, items)) onChange(tidy);
  };
  const edit = (i: number, v: string) => {
    const next = rows.map((x, k) => (k === i ? v : x));
    setRows(next);
    commit(next);
  };
  const addAfter = (i: number) => {
    const next = [...rows.slice(0, i + 1), "", ...rows.slice(i + 1)];
    setRows(next);
    commit(next);
    focusNext.current = i + 1;
  };
  const menuItem: React.CSSProperties = { ...reset, display: "block", width: "100%", textAlign: "left", padding: "6px 12px", fontSize: 13 };

  return (
    <div ref={wrap}>
      {rows.map((text, i) => (
        <div
          key={i}
          onMouseEnter={() => setNear(i)}
          onMouseLeave={() => setNear((n) => (n === i ? null : n))}
          style={{ position: "relative", display: "flex", alignItems: "flex-start", gap: 8, padding: "2px 0" }}
        >
          <span style={{ ...bullet, marginTop: mobile ? 12 : 11 }} />
          <textarea
            rows={1}
            ref={(el) => {
              inputs.current[i] = el;
            }}
            aria-label={label}
            value={text}
            onChange={(e) => edit(i, e.target.value.replace(/\n/g, ""))}
            onFocus={() => setNear(i)}
            onBlur={onBlur}
            onKeyDown={(e) => {
              if (e.key === "Enter" && !e.nativeEvent.isComposing) {
                e.preventDefault();
                addAfter(i);
              }
            }}
            style={{ ...font, flex: 1, minWidth: 0, border: 0, outline: "none", background: "transparent", color: "var(--color-text-primary)", fontSize: mobile ? 16 : 14, lineHeight: 1.5, padding: "3px 0", resize: "none", overflow: "hidden", display: "block", boxSizing: "border-box" }}
          />
          <button
            type="button"
            aria-label="メニュー"
            aria-haspopup="menu"
            onClick={() => setMenu(menu === i ? null : i)}
            style={{ ...reset, width: 24, height: 24, display: "grid", placeItems: "center", color: LABEL_GREY, opacity: near === i || menu === i ? 1 : 0 }}
          >
            <MoreHorizontal size={16} />
          </button>
          {menu === i && (
            <div
              role="menu"
              style={{ position: "absolute", right: 0, top: 28, zIndex: 5, minWidth: 96, padding: "4px 0", background: "var(--color-bg)", border: "1px solid var(--color-border)", borderRadius: 8, boxShadow: "0 4px 14px rgba(0,0,0,.12)" }}
            >
              <button
                type="button"
                role="menuitem"
                disabled={i === 0}
                style={{ ...menuItem, opacity: i === 0 ? 0.4 : 1 }}
                onClick={() => {
                  const next = moveItem(rows, i, -1);
                  setRows(next);
                  setMenu(null);
                  commit(next);
                }}
              >
                上へ
              </button>
              <button
                type="button"
                role="menuitem"
                disabled={i === rows.length - 1}
                style={{ ...menuItem, opacity: i === rows.length - 1 ? 0.4 : 1 }}
                onClick={() => {
                  const next = moveItem(rows, i, 1);
                  setRows(next);
                  setMenu(null);
                  commit(next);
                }}
              >
                下へ
              </button>
              <button
                type="button"
                role="menuitem"
                style={{ ...menuItem, color: "var(--color-danger)" }}
                onClick={() => {
                  const next = rows.filter((_, k) => k !== i);
                  setRows(next);
                  setMenu(null);
                  commit(next);
                }}
              >
                削除
              </button>
            </div>
          )}
        </div>
      ))}
      <button
        type="button"
        onClick={() => {
          const next = [...rows, ""];
          setRows(next);
          commit(next);
          focusNext.current = rows.length;
        }}
        style={{ ...reset, display: "flex", alignItems: "center", gap: 6, fontSize: 13, color: LABEL_GREY, padding: "5px 0" }}
      >
        <Plus size={14} style={{ color: "var(--color-accent)" }} />
        {addLabel}
      </button>
    </div>
  );
}

/** A text box that grows with its text. `mobile`: 16 px so iPhone does not zoom on focus. */
export function NoteField({
  label,
  value,
  placeholder,
  onChange,
  onBlur,
  mobile,
}: {
  label: string;
  value: string;
  placeholder?: string;
  onChange: (v: string) => void;
  onBlur?: () => void;
  mobile?: boolean;
}) {
  const ref = useRef<HTMLTextAreaElement>(null);
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${el.scrollHeight}px`;
  }, [value]);
  return (
    <textarea
      ref={ref}
      aria-label={label}
      value={value}
      placeholder={placeholder}
      rows={1}
      onChange={(e) => onChange(e.target.value)}
      onBlur={onBlur}
      style={{
        ...font,
        display: "block",
        width: "100%",
        boxSizing: "border-box",
        minHeight: 44,
        resize: "none",
        overflow: "hidden",
        border: "1px solid var(--color-border)",
        borderRadius: 8,
        padding: "8px 10px",
        background: "transparent",
        color: "var(--color-text-primary)",
        fontSize: mobile ? 16 : 14,
        lineHeight: 1.6,
        outline: "none",
      }}
    />
  );
}

function ProjectNote({ children }: { children: React.ReactNode }) {
  return <span style={{ marginLeft: "auto", fontSize: 12, color: LABEL_GREY }}>{children}</span>;
}

/** The day's finished tasks: a filled check, the title, the project on the right. */
export function DoneList({ items }: { items: JournalDoneItem[] }) {
  return (
    <div>
      {items.map((it, i) => (
        <div key={i} style={{ display: "flex", alignItems: "center", gap: 8, fontSize: 14, padding: "5px 0" }}>
          <span style={{ width: 16, height: 16, borderRadius: 8, background: "var(--color-accent)", color: "#FFFFFF" /* white on accent */, display: "grid", placeItems: "center", flexShrink: 0 }}>
            <Check size={10} strokeWidth={3} />
          </span>
          {it.title ?? "(名前なし)"}
          {it.project && <ProjectNote>{it.project}</ProjectNote>}
        </div>
      ))}
    </div>
  );
}

/** A task due tomorrow: an open circle, the title, the project. */
export function OpenTaskRow({ title, project }: { title: string; project: string }) {
  return (
    <div style={{ display: "flex", alignItems: "center", gap: 8, fontSize: 14, padding: "5px 0" }}>
      <span style={{ width: 16, height: 16, borderRadius: 8, border: "1.5px solid var(--color-text-muted)", boxSizing: "border-box", flexShrink: 0 }} />
      {title}
      <ProjectNote>{project}</ProjectNote>
    </div>
  );
}

export function EventList({ events }: { events: ShownEvent[] }) {
  if (events.length === 0) return null;
  return (
    <div>
      {events.map((e, i) => (
        <div key={`${e.id}-${i}`} style={{ display: "flex", gap: 10, fontSize: 14, padding: "5px 0" }}>
          <span style={{ width: 92, flexShrink: 0, color: "var(--color-text-secondary)", fontSize: 13 }}>{eventTimeLabel(e)}</span>
          <span style={{ width: 3, borderRadius: 2, background: e.color, flexShrink: 0 }} />
          {e.title}
        </div>
      ))}
    </div>
  );
}

const card: React.CSSProperties = { border: "1px solid var(--color-border)", borderRadius: 10, padding: "14px 16px", marginBottom: 16 };

/** The health card: karma points and the day's health values. Nothing when all are missing. */
export function HealthBlock({ health, points, plain }: { health: HealthDay | null; points: number | null; plain?: boolean }) {
  const rows: [string, string][] = [];
  if (points !== null) rows.push(["カルマの点", `${points >= 0 ? "+" : ""}${points}`]);
  let hasHealth = false;
  if (health) {
    const sleep = dayValue("sleep", health);
    if (sleep !== null) {
      const w = sleepWindowOf(health);
      rows.push(["睡眠", `${formatItem("sleep", sleep)}${w ? ` (${formatWindow(w)})` : ""}`]);
      hasHealth = true;
    }
    const steps = dayValue("steps", health);
    if (steps !== null) {
      rows.push(["歩数", formatItem("steps", steps)]);
      hasHealth = true;
    }
    const energy = dayValue("activeEnergy", health);
    if (energy !== null) {
      rows.push(["アクティブエネルギー", formatItem("activeEnergy", energy)]);
      hasHealth = true;
    }
  }
  if (rows.length === 0) return null;
  return (
    <div style={plain ? { padding: "12px 0" } : card}>
      <AutoLabel>ヘルスケアと点数</AutoLabel>
      {rows.map(([k, v]) => (
        <div key={k} style={{ display: "flex", justifyContent: "space-between", gap: 12, fontSize: 13, padding: "6px 0", borderBottom: "1px solid var(--color-border)" }}>
          <span style={{ color: "var(--color-text-secondary)" }}>{k}</span>
          <b style={{ fontWeight: 600, textAlign: "right" }}>{v}</b>
        </div>
      ))}
      {hasHealth && <div style={{ fontSize: 12, color: LABEL_GREY, marginTop: 8 }}>ヘルスケアは iPhone の値</div>}
    </div>
  );
}

/** A month: a dot under each date with a rating (darker for higher), future dates grey and disabled. */
export function RatingCalendar({
  month,
  date,
  today,
  ratings,
  onPick,
}: {
  month: string;
  date: string;
  today: string;
  ratings: Record<string, number>;
  onPick: (d: string) => void;
}) {
  const [shown, setShown] = useState(month);
  useEffect(() => setShown(month), [month]);
  const [y, m] = shown.split("-").map(Number);
  const arrow: React.CSSProperties = { ...reset, width: 18, height: 18, display: "grid", placeItems: "center", color: "var(--color-text-secondary)" };
  const canNext = shown < monthOf(today);
  return (
    <div style={card}>
      <div style={{ display: "flex", alignItems: "center", justifyContent: "center", gap: 10, fontSize: 15, fontWeight: 600, marginBottom: 6 }}>
        <button type="button" aria-label="前の月" onClick={() => setShown(shiftMonth(shown, -1))} style={arrow}>
          <ChevronLeft size={18} />
        </button>
        <span>
          {y}年{m}月
        </span>
        <button
          type="button"
          aria-label="次の月"
          disabled={!canNext}
          onClick={() => setShown(shiftMonth(shown, 1))}
          style={{ ...arrow, color: canNext ? "var(--color-text-secondary)" : "var(--color-border)", cursor: canNext ? "pointer" : "default" }}
        >
          <ChevronRight size={18} />
        </button>
      </div>
      <div style={{ display: "grid", gridTemplateColumns: "repeat(7, 1fr)", gap: 2, textAlign: "center", fontSize: 12 }}>
        {WEEKDAYS.map((w) => (
          <div key={w} style={{ color: LABEL_GREY, fontSize: 11, padding: "4px 0" }}>
            {w}
          </div>
        ))}
        {monthGrid(shown).map((d, i) => {
          if (!d) return <div key={`b${i}`} />;
          const future = d > today;
          const sel = d === date;
          const r = ratings[d];
          return (
            <button
              key={d}
              type="button"
              disabled={future}
              aria-label={`${Number(d.slice(8))}日`}
              aria-current={sel ? "date" : undefined}
              onClick={() => onPick(d)}
              style={{
                ...reset,
                height: 36,
                display: "flex",
                flexDirection: "column",
                alignItems: "center",
                justifyContent: "center",
                borderRadius: 8,
                gap: 3,
                fontSize: 12,
                background: sel ? "var(--color-accent)" : "transparent",
                color: sel ? "#FFFFFF" /* white on accent */ : future ? "var(--color-text-muted)" : "var(--color-text-primary)",
                fontWeight: sel ? 700 : 400,
                opacity: future ? 0.6 : 1,
                cursor: future ? "default" : "pointer",
              }}
            >
              {Number(d.slice(8))}
              <i style={{ width: 6, height: 6, borderRadius: 3, background: r ? (sel ? "#FFFFFF" : RATING_DOT[r - 1]) : "transparent" }} />
            </button>
          );
        })}
      </div>
      <div style={{ fontSize: 12, color: LABEL_GREY, marginTop: 8 }}>点の濃さは評価 (書いた日だけ)</div>
    </div>
  );
}

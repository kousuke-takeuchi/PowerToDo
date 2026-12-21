import { useEffect, useRef, useState } from "react";
import { Check, ChevronLeft, ChevronRight, Heart, X } from "lucide-react";
import { average, formatItem, formatWindow, HEALTH_ITEMS, periodBuckets, series, sleepWindows, type AnalysisPeriod, type HealthItem } from "../../app/analysis";
import { Glass } from "../../components/Glass";
import { Segmented } from "../../components/Segmented";
import type { HealthDay, HealthStatus } from "../../types/model";
import { BottomSheet, sheetRound } from "./BottomSheet";

export type MobileAnalysisProps = {
  open: boolean;
  /** null while it is being read. */
  status: HealthStatus | null;
  days: HealthDay[];
  today: string;
  weekStart: "mon" | "sun";
  /** 「ヘルスケアを許可」: resolves when HealthKit answers (the parent reads status and days again). */
  onAllow(): Promise<void>;
  onClose(): void;
  initialPeriod?: AnalysisPeriod;
  /** Stories: the sheet starts scrolled to 「項目ごと」 (M-22b). */
  initialScroll?: "items";
};

const PERIODS: { value: AnalysisPeriod; label: string }[] = [
  { value: "week", label: "週" },
  { value: "month", label: "月" },
  { value: "year", label: "年" },
  { value: "all", label: "すべて" },
];

const roundButton = (label: string, onClick: () => void, icon: React.ReactNode, accent = false) => {
  const button = (
    <button type="button" aria-label={label} onClick={onClick} style={{ ...sheetRound, background: accent ? "var(--color-accent)" : "none", color: accent ? "#FFFFFF" /* white on accent */ : "var(--color-text-primary)" }}>
      {icon}
    </button>
  );
  return accent ? button : <Glass radius={18} style={{ flex: "0 0 auto" }}>{button}</Glass>;
};

const sectionLabel: React.CSSProperties = { margin: 0, fontSize: 14, fontWeight: 600, color: "var(--color-text-secondary)" };
const help: React.CSSProperties = { fontSize: 13, lineHeight: 1.6, color: "var(--color-text-secondary)" };

const W = 366;

/** One bar per bucket from the baseline; no bar where the value is null (no data is not 0). */
function MiniBars({ values, color }: { values: (number | null)[]; color: string }) {
  const h = 46;
  const base = h - 4;
  const max = Math.max(1, ...values.filter((v): v is number => v !== null));
  const slot = W / Math.max(1, values.length);
  return (
    <svg viewBox={`0 0 ${W} ${h}`} width="100%" style={{ display: "block" }} aria-hidden>
      <line x1={0} y1={base} x2={W} y2={base} stroke="var(--color-border)" strokeWidth={1} />
      {values.map((v, i) => {
        if (v === null || v <= 0) return null;
        const bh = (v / max) * (base - 4);
        return <rect key={i} x={i * slot + slot * 0.2} y={base - bh} width={slot * 0.6} height={bh} rx={1.5} fill={color} />;
      })}
    </svg>
  );
}

/** 規則正しさ: a bar from bedtime to wake time per bucket, 22:00 at the top and 9:00 at the bottom. */
function SleepBars({ windows, color }: { windows: ({ bed: number; wake: number } | null)[]; color: string }) {
  const h = 60;
  const top = 4;
  const bottom = h - 4;
  const y = (minutes: number) => top + ((Math.min(9 * 60, Math.max(-2 * 60, minutes)) + 120) / (11 * 60)) * (bottom - top);
  const slot = W / Math.max(1, windows.length);
  return (
    <svg viewBox={`0 0 ${W} ${h}`} width="100%" style={{ display: "block" }} aria-hidden>
      {[0, 6 * 60].map((m) => (
        <line key={m} x1={0} y1={y(m)} x2={W} y2={y(m)} stroke="var(--color-border)" strokeWidth={1} />
      ))}
      {windows.map((w, i) =>
        w ? <rect key={i} x={i * slot + slot * 0.25} y={y(w.bed)} width={slot * 0.5} height={Math.max(1, y(w.wake) - y(w.bed))} rx={2} fill={color} /> : null,
      )}
    </svg>
  );
}

function Mini({ name, average: avg, children, last }: { name: string; average: string; children: React.ReactNode; last?: boolean }) {
  return (
    <div style={{ padding: "14px 0 12px", borderBottom: last ? "none" : "1px solid var(--color-border)" }}>
      <div style={{ display: "flex", justifyContent: "space-between", fontSize: 13, marginBottom: 4 }}>
        <b style={{ fontWeight: 600 }}>{name}</b>
        <span style={{ color: "var(--color-text-secondary)" }}>{avg}</span>
      </div>
      {children}
    </div>
  );
}

/** M-23: the permission page. The Settings path is always shown (the in-app sheet may not appear). */
function Permission({ onAllow, onLater }: { onAllow(): Promise<void>; onLater(): void }) {
  const [waiting, setWaiting] = useState(false);
  const allow = () => {
    setWaiting(true);
    void onAllow().finally(() => setWaiting(false));
  };
  return (
    <div style={{ padding: "8px 8px 0" }}>
      <div style={{ display: "grid", placeItems: "center", margin: "18px 0 10px" }}>
        <div style={{ width: 64, height: 64, borderRadius: 16, background: "#FDEDEB" /* accent tint */, color: "var(--color-accent)", display: "grid", placeItems: "center" }}>
          <Heart size={34} />
        </div>
      </div>
      <div style={{ textAlign: "center", fontSize: 20, fontWeight: 700, marginBottom: 10 }}>ヘルスケアと比べる</div>
      <div style={{ ...help, textAlign: "center", marginBottom: 22 }}>
        睡眠や歩数を読み、生産性の点と並べて見られるようにします。読むだけで、ヘルスケアに書き込みはしません。読んだ値は 1 日のまとめにしてデータフォルダに置き、Mac でも同じ分析を見られます。
      </div>
      <button
        type="button"
        disabled={waiting}
        onClick={allow}
        style={{ width: "100%", height: 48, borderRadius: 10, border: 0, background: "var(--color-accent)", color: "#FFFFFF" /* white on accent */, fontFamily: "var(--font-body)", fontSize: 16, fontWeight: 600, cursor: waiting ? "default" : "pointer", opacity: waiting ? 0.6 : 1 }}
      >
        {waiting ? "許可を待っています…" : "ヘルスケアを許可"}
      </button>
      <button type="button" onClick={onLater} style={{ display: "block", width: "100%", margin: "16px 0 26px", border: 0, background: "none", fontFamily: "var(--font-body)", fontSize: 15, color: "var(--color-text-primary)", cursor: "pointer" }}>
        あとで
      </button>
      <div style={{ background: "#F7F5F3" /* warm grey box */, borderRadius: 10, padding: "12px 14px", fontSize: 13, lineHeight: 1.7 }}>
        <b style={{ fontWeight: 600 }}>許可の画面が出ないときは</b>
        <br />
        設定 &gt; プライバシーとセキュリティ &gt; ヘルスケア &gt; PowerToDo を開き、読む項目をオンにしてください。そのあとこの画面に戻ると、読み始めます。
      </div>
    </div>
  );
}

/**
 * M-22 / M-22b / M-23 分析 (iPhone). Plan 2a: the period switch and the health charts of 「項目ごと」.
 * 推移, 影響, 1 日の詳細 and the 「項目」 button come in plan 2b. Reading status and days is the parent's job (MobileMain).
 */
export function MobileAnalysis({ open, status, days, today, weekStart, onAllow, onClose, initialPeriod = "month", initialScroll }: MobileAnalysisProps) {
  const [period, setPeriod] = useState<AnalysisPeriod>(initialPeriod);
  const [offset, setOffset] = useState(0);
  const [later, setLater] = useState(false);
  const itemsRef = useRef<HTMLDivElement>(null);
  // Each time it opens: this month, and the permission page again when still not asked.
  useEffect(() => {
    if (open) {
      setPeriod(initialPeriod);
      setOffset(0);
      setLater(false);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open]);
  useEffect(() => {
    if (open && initialScroll === "items") itemsRef.current?.scrollIntoView({ block: "start" });
  }, [open, initialScroll]);

  const asking = status === "shouldRequest" && !later;
  const firstDay = days.length ? days[0].date : null;
  const { title, buckets, canNext } = periodBuckets(period, today, offset, weekStart, firstDay);

  let body: React.ReactNode;
  if (asking) {
    body = <Permission onAllow={onAllow} onLater={() => setLater(true)} />;
  } else {
    const mini = (item: HealthItem, color: string, label: string, last: boolean) => {
      if (item === "regularity") {
        const ws = sleepWindows(days, buckets);
        const shown = ws.filter((w): w is { bed: number; wake: number } => w !== null);
        const avg = shown.length ? formatWindow({ bed: average(shown.map((w) => w.bed))!, wake: average(shown.map((w) => w.wake))! }) : null;
        return (
          <Mini key={item} name={label} average={avg ? `平均 ${avg}` : "記録なし"} last={last}>
            <SleepBars windows={ws} color={color} />
          </Mini>
        );
      }
      const values = series(item, days, buckets);
      const avg = average(values);
      return (
        <Mini key={item} name={label} average={avg === null ? "記録なし" : `平均 ${formatItem(item, avg)}`} last={last}>
          <MiniBars values={values} color={color} />
        </Mini>
      );
    };
    body = (
      <div style={{ display: "flex", flexDirection: "column" }}>
        <Segmented options={PERIODS} value={period} onChange={(p) => { setPeriod(p); setOffset(0); }} ariaLabel="期間" />
        <div style={{ display: "flex", justifyContent: "center", margin: "14px 0 4px" }}>
          <div style={{ display: "flex", alignItems: "center", gap: 10, fontSize: 15, fontWeight: 600 }}>
            <button type="button" aria-label="前の期間" disabled={period === "all"} onClick={() => setOffset((o) => o - 1)} style={{ border: 0, background: "none", padding: 0, display: "grid", placeItems: "center", color: period === "all" ? "#C8C8C8" : "#666666", cursor: "pointer" }}>
              <ChevronLeft size={18} />
            </button>
            <span>{title}</span>
            <button type="button" aria-label="次の期間" disabled={!canNext} onClick={() => setOffset((o) => o + 1)} style={{ border: 0, background: "none", padding: 0, display: "grid", placeItems: "center", color: canNext ? "#666666" : "#C8C8C8", cursor: canNext ? "pointer" : "default" }}>
              <ChevronRight size={18} />
            </button>
          </div>
        </div>
        <div ref={itemsRef} style={{ paddingTop: 12 }}>
          <h3 style={sectionLabel}>項目ごと</h3>
        </div>
        {HEALTH_ITEMS.map((it, i) => mini(it.id, it.color, it.label, i === HEALTH_ITEMS.length - 1))}
      </div>
    );
  }

  return (
    <BottomSheet
      fill
      size="large"
      open={open}
      title="分析"
      ground="card"
      onClose={onClose}
      leading={<span style={{ width: 36 }} />}
      trailing={asking ? roundButton("閉じる", onClose, <X size={18} />) : roundButton("閉じる", onClose, <Check size={18} />, true)}
    >
      {body}
    </BottomSheet>
  );
}

import { useEffect, useRef, useState } from "react";
import { ChevronLeft, X } from "lucide-react";
import { AnimatePresence, motion } from "motion/react";
import { useMotionTiming } from "../motion";
import { useEscLayer } from "../app/layers";
import type { ProductivitySettings, ProductivitySummary } from "../types/model";
import { LevelsPane, SettingsPane, SummaryBody, type ProductivityTab } from "./productivityParts";

export type { ProductivityTab };
export type ProductivityPane = "summary" | "settings" | "levels";

export type ProductivityProps = {
  open: boolean;
  /** null while it is being read. */
  summary: ProductivitySummary | null;
  settings: ProductivitySettings;
  /** Project name to colour (a CSS value); a project that is gone gets grey. */
  projectColors: Record<string, string>;
  today: string;
  /** A settings change is saved at once (no save button). */
  onChangeSettings(s: ProductivitySettings): void;
  onClose(): void;
  /** Stories: where the dialog starts. */
  initialPane?: ProductivityPane;
  initialTab?: ProductivityTab;
  /** Stories: days of 「前回の更新」 whose breakdown starts open. */
  initialOpenDays?: string[];
};

/**
 * 生産性ダイアログ (D-19)。AppShell の overlay スロットに入れる。三つの画面: 集計 (タブ 1日 / 1週間 / カルマ)、設定、カルマ レベル。
 * 設定は変えるたびに onChangeSettings で保存する (保存ボタンなし)。集計の取得は親 (Main) の仕事で、ここは props だけで描画する。
 */
export function Productivity({ open, summary, settings, projectColors, today, onChangeSettings, onClose, initialPane = "summary", initialTab = "day", initialOpenDays }: ProductivityProps) {
  const { reduced, t } = useMotionTiming();
  const [pane, setPane] = useState<ProductivityPane>(initialPane);
  const [tab, setTab] = useState<ProductivityTab>(initialTab);
  const dialogRef = useRef<HTMLDivElement>(null);
  const karma = summary?.karma ?? null;
  const shownPane = pane === "levels" && !karma ? "summary" : pane;
  const shownTab = tab === "karma" && !karma ? "day" : tab;

  // 開くたびに最初の画面から。
  useEffect(() => {
    if (open) {
      setPane(initialPane);
      setTab(initialTab);
      dialogRef.current?.focus();
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open]);

  const back = () => setPane("summary");
  useEscLayer(open, () => (shownPane === "summary" ? onClose() : back()));

  const iconBtn: React.CSSProperties = { width: 32, height: 32, display: "grid", placeItems: "center", border: 0, borderRadius: 6, background: "transparent", color: "var(--color-text-secondary)", cursor: "pointer" };

  const header =
    shownPane === "summary" ? (
      <>
        <button type="button" onClick={() => setPane("settings")} style={{ border: 0, borderRadius: 6, padding: "6px 10px", background: "var(--color-bg-hover)", color: "var(--color-text-primary)", fontFamily: "var(--font-body)", fontSize: 13, cursor: "pointer" }}>
          設定
        </button>
        <span style={{ fontSize: 16, fontWeight: 700 }}>生産性</span>
        <button type="button" aria-label="閉じる" onClick={onClose} style={iconBtn}>
          <X size={18} />
        </button>
      </>
    ) : shownPane === "settings" ? (
      <>
        <button type="button" aria-label="閉じる" onClick={back} style={iconBtn}>
          <X size={18} />
        </button>
        <span style={{ fontSize: 16, fontWeight: 700 }}>生産性</span>
        <span style={{ width: 32 }} />
      </>
    ) : (
      <>
        <button type="button" aria-label="戻る" onClick={back} style={iconBtn}>
          <ChevronLeft size={18} />
        </button>
        <span style={{ fontSize: 16, fontWeight: 700 }}>カルマ レベル</span>
        <span style={{ width: 32 }} />
      </>
    );

  let body: React.ReactNode = null;
  if (shownPane === "settings") body = <SettingsPane settings={settings} onChange={onChangeSettings} />;
  else if (shownPane === "levels" && karma) body = <LevelsPane karma={karma} today={today} initialOpenDays={initialOpenDays} />;
  else if (summary) body = <SummaryBody summary={summary} settings={settings} projectColors={projectColors} tab={shownTab} onTab={setTab} onEditGoals={() => setPane("settings")} onOpenLevels={() => setPane("levels")} gutter={12} />;

  return (
    <AnimatePresence initial={false}>
      {open && (
        <motion.div
          key="productivity"
          role="presentation"
          initial={{ opacity: 0 }}
          animate={{ opacity: 1 }}
          exit={{ opacity: 0 }}
          transition={t(0.15)}
          onClick={(e) => {
            if (e.target === e.currentTarget) onClose();
          }}
          style={{ boxSizing: "border-box", width: "100%", height: "100%", display: "flex", alignItems: "center", justifyContent: "center", background: "var(--color-scrim)", pointerEvents: "auto", fontFamily: "var(--font-body)" }}
        >
          <motion.div
            ref={dialogRef}
            role="dialog"
            aria-modal="true"
            aria-label="生産性"
            tabIndex={-1}
            initial={{ opacity: 0, scale: reduced ? 1 : 0.96, y: reduced ? 0 : -8 }}
            animate={{ opacity: 1, scale: 1, y: 0 }}
            exit={{ opacity: 0, scale: reduced ? 1 : 0.96, y: reduced ? 0 : -8 }}
            transition={t(0.18)}
            style={{ boxSizing: "border-box", width: "min(400px, calc(100vw - 32px))", height: "min(700px, calc(100vh - 32px))", display: "flex", flexDirection: "column", overflow: "hidden", background: "var(--color-bg)", borderRadius: 12, boxShadow: "var(--shadow-dialog)", color: "var(--color-text-primary)", outline: "none" }}
          >
            <div style={{ flex: "0 0 56px", display: "flex", alignItems: "center", justifyContent: "space-between", padding: "0 16px", borderBottom: "1px solid var(--color-border)" }}>{header}</div>
            <div style={{ flex: 1, minHeight: 0, overflowY: "auto" }}>{body}</div>
          </motion.div>
        </motion.div>
      )}
    </AnimatePresence>
  );
}

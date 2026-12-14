import { useState } from "react";
import { Check, Timer } from "lucide-react";
import { ESTIMATE_CHOICES, formatEstimate, parseEstimate } from "../../app/estimate";
import { isImeKey } from "../../app/keys";
import { TextField } from "../../components/TextField";
import { SheetCard, SheetRow } from "./BottomSheet";

export type EstimateSheetProps = {
  value?: number;
  /** null clears the estimate. */
  onChange: (m: number | null) => void;
  onClose: () => void;
};

/** 見積もりのシートの中身 (BottomSheet の children)。選択肢、なし、時間の入力欄 (Enter で読む)。 */
export function EstimateSheet({ value, onChange, onClose }: EstimateSheetProps) {
  const [text, setText] = useState("");
  const [bad, setBad] = useState(false);
  const pick = (m: number | null) => {
    onChange(m);
    onClose();
  };
  return (
    <SheetCard label="見積もり">
      {ESTIMATE_CHOICES.map((m) => (
        <SheetRow key={m} icon={value === m ? <Check size={18} /> : <Timer size={18} />} label={formatEstimate(m)} selected={value === m} onClick={() => pick(value === m ? null : m)} />
      ))}
      <SheetRow label="なし" selected={value === undefined} onClick={() => (value === undefined ? onClose() : pick(null))} />
      <div style={{ padding: "8px 16px" }}>
        <TextField
          value={text}
          placeholder="1h30m、90"
          ariaLabel="見積もりの時間"
          fontSize={16}
          onChange={(v) => {
            setText(v);
            setBad(false);
          }}
          onKeyDown={(e) => {
            if (e.key !== "Enter" || isImeKey(e)) return;
            e.preventDefault();
            const m = parseEstimate(text);
            if (m === null) setBad(true);
            else pick(m);
          }}
        />
        {bad && <div role="alert" style={{ paddingTop: 6, fontSize: 13, color: "var(--color-danger)" }}>時間を読めません</div>}
      </div>
    </SheetCard>
  );
}

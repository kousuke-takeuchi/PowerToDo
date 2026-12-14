import { Check, Weight } from "lucide-react";
import { SheetCard, SheetRow } from "./BottomSheet";

export type WeightSheetProps = {
  value?: number;
  /** null clears the weight. */
  onChange: (w: number | null) => void;
  onClose: () => void;
};

/** 重さ (1-5) のシートの中身 (BottomSheet の children)。選ぶと onChange して onClose。選んでいる値をもう一度選ぶと外す。 */
export function WeightSheet({ value, onChange, onClose }: WeightSheetProps) {
  return (
    <SheetCard label="重さ">
      {[1, 2, 3, 4, 5].map((w) => (
        <SheetRow
          key={w}
          icon={value === w ? <Check size={18} /> : <Weight size={18} />}
          label={`${w}`}
          selected={value === w}
          onClick={() => {
            onChange(value === w ? null : w);
            onClose();
          }}
        />
      ))}
      <SheetRow
        label="なし"
        selected={value === undefined}
        onClick={() => {
          if (value !== undefined) onChange(null);
          onClose();
        }}
      />
    </SheetCard>
  );
}

export type SwitchProps = { checked: boolean; onChange?: (checked: boolean) => void; ariaLabel: string };

/** The on / off switch of the settings rows (the same look as the iPhone 表示 sheet). */
export function Switch({ checked, onChange, ariaLabel }: SwitchProps) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={ariaLabel}
      onClick={() => onChange?.(!checked)}
      style={{ flex: "0 0 auto", position: "relative", width: 44, height: 26, padding: 0, border: 0, borderRadius: 13, background: checked ? "var(--color-accent)" : "var(--color-border)", transition: "background 120ms", cursor: "pointer" }}
    >
      <span aria-hidden style={{ position: "absolute", top: 2, left: checked ? 20 : 2, width: 22, height: 22, borderRadius: 11, background: "#FFFFFF" /* つまみ (他と同じ固定の白) */, transition: "left 120ms" }} />
    </button>
  );
}

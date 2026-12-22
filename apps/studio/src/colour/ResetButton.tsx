/** The small round arrow that puts one control back. */
export function ResetButton({ label, disabled, onClick }: { label: string; disabled: boolean; onClick(): void }) {
  return (
    <button type="button" className="colour-icon" aria-label={label} title={label} disabled={disabled} onClick={onClick}>
      <svg viewBox="0 0 16 16" aria-hidden="true">
        <path d="M3.5 8a4.5 4.5 0 1 0 1.6-3.4M3.3 2.8v2.9h2.9" />
      </svg>
    </button>
  )
}

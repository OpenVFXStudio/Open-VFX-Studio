// The keyboard stays with the open dialog: no command, no Space and no Ctrl+J behind it (dialogOpen). A button that is switched off while it works (Export, Save, Install) drops
// the focus onto the page's body, and from there Escape reaches no dialog and Tab starts at the top of the window.
// With a dialog open and the focus nowhere, the next key puts it back into the dialog, and Escape closes it.

/** The dialog on top, or null. The control editor is not one: it takes its keys from the window itself. */
const onTop = (): HTMLElement | null =>
  [...document.querySelectorAll<HTMLElement>('[aria-modal="true"]:not(.control-editor)')].filter((d) => !d.closest('[data-leaving]')).at(-1) ?? null
/** A dialog has the window: a key does nothing behind it. */
export const dialogOpen = (): boolean => onTop() !== null

const FOCUSABLE = 'button:not(:disabled), input:not(:disabled), textarea:not(:disabled), select:not(:disabled), [tabindex]'

/** Watches from now on; returns what ends it. */
export function keepKeysInDialog(): () => void {
  const onKey = (e: KeyboardEvent) => {
    const at = document.activeElement
    if (at && at !== document.body) return
    const dialog = onTop()
    if (!dialog) return
    dialog.focus()
    if (!dialog.contains(document.activeElement)) dialog.querySelector<HTMLElement>(FOCUSABLE)?.focus()
    // Tab goes on from there by itself; Escape was already on its way to the body.
    if (e.key !== 'Escape') return
    e.preventDefault()
    e.stopImmediatePropagation()
    ;(dialog.contains(document.activeElement) ? document.activeElement! : dialog).dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', code: 'Escape', bubbles: true, cancelable: true }))
  }
  window.addEventListener('keydown', onKey, true)
  return () => window.removeEventListener('keydown', onKey, true)
}

// The keyboard stays with the open dialog: no command, no Space and no Ctrl+J behind it (dialogOpen). A button that is switched off while it works (Export, Save, Install) drops
// the focus onto the page's body, and from there Escape reaches no dialog and Tab starts at the top of the window.
// With a dialog open and the focus nowhere, the next key puts it back into the dialog, and Escape closes it. Tab goes round
// in it: from its last button to its first, never to what lies behind it.
import { inOpenList } from './field'

/** The dialog on top, or null. The control editor is not one: it takes its keys from the window itself. */
const onTop = (): HTMLElement | null =>
  [...document.querySelectorAll<HTMLElement>('[aria-modal="true"]:not(.control-editor)')].filter((d) => !d.closest('[data-leaving]')).at(-1) ?? null
/** A dialog has the window: a key does nothing behind it. */
export const dialogOpen = (): boolean => onTop() !== null

const FOCUSABLE = 'button:not(:disabled), input:not(:disabled), textarea:not(:disabled), select:not(:disabled), [tabindex]'
/** Has keys of its own over a dialog: a menu opened in one, the agent's window. */
const OVER = '[role="menu"], .agent-window'
/** The focus is behind every dialog, or nowhere. */
const behind = (at: Element | null): boolean => !at || (!at.closest('[aria-modal="true"]') && !at.closest(OVER))

/** Watches from now on; returns what ends it. */
export function keepKeysInDialog(): () => void {
  /** Tab was pressed: in which dialog, and which way it goes, until the focus has moved. */
  let tab: { from: HTMLElement; back: boolean } | null = null
  const into = (dialog: HTMLElement) => {
    dialog.focus()
    if (!dialog.contains(document.activeElement)) dialog.querySelector<HTMLElement>(FOCUSABLE)?.focus()
  }
  const onKey = (e: KeyboardEvent) => {
    // The browser closes the list by itself. What the list stands in would take the key as its own, and close too.
    if (e.key === 'Escape' && inOpenList(e.target)) return e.stopImmediatePropagation()
    const at = document.activeElement
    const dialog = onTop()
    const from = dialog && (at?.closest<HTMLElement>('[aria-modal="true"]:not(.control-editor)') ?? dialog)
    tab = from && e.key === 'Tab' && !at?.closest(OVER) ? { from, back: e.shiftKey } : null
    if (!dialog || !behind(at)) return
    into(dialog)
    // Tab goes on from there by itself; Escape was already on its way to what has the focus.
    if (e.key !== 'Escape') {
      // Nothing behind it is pressed either.
      if (at && at !== document.body && e.key !== 'Tab') {
        e.preventDefault()
        e.stopImmediatePropagation()
      }
      return
    }
    e.preventDefault()
    e.stopImmediatePropagation()
    ;(dialog.contains(document.activeElement) ? document.activeElement! : dialog).dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', code: 'Escape', bubbles: true, cancelable: true }))
  }
  const onFocus = (e: FocusEvent) => {
    const was = tab
    tab = null
    if (!was || !was.from.isConnected || was.from.closest('[data-leaving]') || was.from.contains(e.target as Element)) return
    const all = [...was.from.querySelectorAll<HTMLElement>(FOCUSABLE)].filter((el) => el.tabIndex >= 0 && (el.checkVisibility?.({ visibilityProperty: true }) ?? true))
    const to = was.back ? all.at(-1) : all[0]
    if (to) to.focus()
    else into(was.from)
  }
  window.addEventListener('keydown', onKey, true)
  document.addEventListener('focusin', onFocus)
  return () => {
    window.removeEventListener('keydown', onKey, true)
    document.removeEventListener('focusin', onFocus)
  }
}

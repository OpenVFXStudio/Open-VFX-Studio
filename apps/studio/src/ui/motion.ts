// Motion timings shared by the pieces that animate from script (DESIGN.md §9); the CSS twins are --dur-fast and
// --dur-base in styles.css.

/** Hovers, menus, and anything closing. */
export const DUR_FAST = 120
/** Panels, dialogs, notices, and anything opening in place. */
export const DUR_BASE = 180

/** Whether things may move: not with reduced motion, and not where nothing says (tests), so they appear and go at once. */
export function motionOn(): boolean {
  const mm = typeof window === 'undefined' ? undefined : window.matchMedia
  if (typeof mm !== 'function') return false
  return !mm.call(window, '(prefers-reduced-motion: reduce)').matches
}

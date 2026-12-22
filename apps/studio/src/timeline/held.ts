// A key held down.

const MODIFIERS = ['Shift', 'Control', 'Alt', 'Meta']
let waiting: (() => void) | null = null
function over(e: Event): void {
  if (e instanceof KeyboardEvent && MODIFIERS.includes(e.key)) return
  window.removeEventListener('keyup', over, true)
  window.removeEventListener('blur', over)
  const done = waiting
  waiting = null
  done?.()
}
/** Runs `done` once the key held down now is let go, or the window loses it. One at a time: the last asked for. */
export function whenLetGo(done: () => void): void {
  waiting = done
  window.addEventListener('keyup', over, true)
  window.addEventListener('blur', over)
}

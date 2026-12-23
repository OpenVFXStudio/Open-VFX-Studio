// Tells the core that somebody works in the open project, or plays it, and where the playhead is. What the core makes
// for itself when nobody needs the computer (the pictures of the projects on the home screen) waits meanwhile.
import type { StudioState } from './store'
import type { StoreApi } from 'zustand'

/** At most one message in this time. The core rests for longer. */
export const EVERY_MS = 5000

const INPUT = ['pointerdown', 'pointermove', 'wheel', 'keydown'] as const

/** Sends through `send` until the returned function is called. */
export function tellAtWork(store: StoreApi<StudioState>, send: (message: string) => void): () => void {
  let wait: ReturnType<typeof setTimeout> | undefined
  let again = false
  const tell = (): void => {
    if (!store.getState().project) return
    if (wait !== undefined) {
      again = true
      return
    }
    const s = store.getState()
    send(JSON.stringify({ type: 'here', sequence: s.currentSequence, at: Math.round(s.playhead) }))
    wait = setTimeout(() => {
      wait = undefined
      if (again || store.getState().playing) {
        again = false
        tell()
      }
    }, EVERY_MS)
  }
  for (const type of INPUT) window.addEventListener(type, tell, { capture: true, passive: true })
  const off = store.subscribe((s, prev) => {
    if (s.playing !== prev.playing) tell()
  })
  return () => {
    clearTimeout(wait)
    off()
    for (const type of INPUT) window.removeEventListener(type, tell, { capture: true })
  }
}

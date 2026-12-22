// How long a toast stays (DESIGN.md §9). What only tells goes by itself once it could be read. What waits for an answer
// (a button that opens or shows something) or says a result is ready stays until it is put away, or until what it is
// about is over (store.ts, `toastGone`).
import { useEffect, type RefObject } from 'react'
import { technicalOf } from '../errors'
import { useStudio, type ToastAbout } from '../store'

const LEAST_MS = 6000
const PER_LETTER_MS = 70
/** With a button that only helps with what was just done. */
const HELP_MS = 12000

/** Milliseconds, or null: it waits. */
export function toastTime(text: string, about: ToastAbout | null): number | null {
  if (about?.leaveOut) return HELP_MS
  if (about || technicalOf(text) !== null) return null
  return Math.max(LEAST_MS, 2000 + text.length * PER_LETTER_MS)
}

/** Puts the toast in `box` away in time. It does not run out under the pointer, with the focus in it, or while the window is
 *  hidden; then it has its whole time again. A change of language puts any toast away: its words are of the old one. */
export function useToastTime(box: RefObject<HTMLElement | null>): void {
  const toast = useStudio((s) => s.toast)
  const about = useStudio((s) => s.toastAbout)
  useEffect(() => {
    const ms = toast === null ? null : toastTime(toast, about)
    if (ms === null) return
    let timer = 0
    const go = () => {
      const el = box.current
      if (document.hidden || el?.matches(':hover') || el?.contains(document.activeElement)) return start()
      if (useStudio.getState().toast === toast) useStudio.getState().dismissToast()
    }
    const start = () => {
      clearTimeout(timer)
      timer = window.setTimeout(go, ms)
    }
    start()
    return () => clearTimeout(timer)
  }, [toast, about, box])
  useEffect(() => useStudio.subscribe((s, prev) => void (s.lang !== prev.lang && s.toast !== null && s.toast === prev.toast && s.dismissToast())), [])
}

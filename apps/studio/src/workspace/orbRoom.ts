// The agent's orb floats over the editor and stays where the user put it (DESIGN.md §0). What it covers must not be out of
// reach: a panel whose end lies under the orb keeps that much room after its last row, so everything in it can be scrolled
// clear of it (or, for a panel that does not scroll, ends above it).
import { useLayoutEffect, useRef, useState, type RefObject } from 'react'
import { create } from 'zustand'

/** The orb's place in the window, in CSS pixels from its right and bottom edges; null while there is none. */
export const useOrb = create<{ at: { right: number; bottom: number } | null }>(() => ({ at: null }))
export const ORB = 56
const CLEAR = 8

type Box = { left: number; right: number; top: number; bottom: number }
/** The room a box needs at its end so that nothing ends under the orb: none when the orb is beside it, below it, or so
 *  high in it that what it covers can be scrolled past anyway. */
export function orbRoom(box: Box, at: { right: number; bottom: number } | null, view: { w: number; h: number }): number {
  if (!at) return 0
  const orb = { left: view.w - at.right - ORB, right: view.w - at.right, top: view.h - at.bottom - ORB, bottom: view.h - at.bottom }
  if (orb.right <= box.left || orb.left >= box.right || orb.bottom <= box.top || orb.top >= box.bottom) return 0
  const room = box.bottom - orb.top + CLEAR
  return room <= Math.min(200, (box.bottom - box.top) * 0.75) ? Math.round(room) : 0
}

/** A bar whose right end lies under the orb ends to the left of it: how much room that takes (none when the orb is
 *  elsewhere, or so far left that the bar would be cut in half). */
export function orbBeside(box: Box, at: { right: number; bottom: number } | null, view: { w: number; h: number }): number {
  if (!at) return 0
  const orb = { left: view.w - at.right - ORB, right: view.w - at.right, top: view.h - at.bottom - ORB, bottom: view.h - at.bottom }
  if (orb.right <= box.left || orb.left >= box.right || orb.bottom <= box.top || orb.top >= box.bottom) return 0
  const room = box.right - orb.left + CLEAR
  return room <= (box.right - box.left) / 3 ? Math.round(room) : 0
}

/** Sets `--orb-beside` on a bar (orbBeside). `key`: what moved it, when it is neither the window nor its own size. */
export function useOrbBeside<T extends HTMLElement>(key?: unknown): RefObject<T> {
  const ref = useRef<T>(null)
  const at = useOrb((s) => s.at)
  useLayoutEffect(() => {
    const el = ref.current
    if (!el) return
    const look = () => el.style.setProperty('--orb-beside', `${orbBeside(el.getBoundingClientRect(), at, { w: window.innerWidth, h: window.innerHeight })}px`)
    look()
    window.addEventListener('resize', look)
    const ro = typeof ResizeObserver === 'undefined' ? null : new ResizeObserver(look)
    ro?.observe(el)
    return () => {
      window.removeEventListener('resize', look)
      ro?.disconnect()
    }
  }, [at, key])
  return ref
}

/** Sets `--orb-room` on the element (`what`: 'scroll' also makes it a .scroll-area's room at its end) and gives the room.
 *  `key`: what is in it changed, so its box may have. */
export function useOrbRoom<T extends HTMLElement>(what: 'scroll' | 'plain' = 'plain', key?: unknown): RefObject<T> & { room: number } {
  const ref = useRef<T>(null) as RefObject<T> & { room: number }
  const [room, setRoom] = useState(0)
  const at = useOrb((s) => s.at)
  useLayoutEffect(() => {
    const el = ref.current
    if (!el) return
    const look = () => {
      const r = el.getBoundingClientRect()
      const px = r.height ? orbRoom(r, at, { w: window.innerWidth, h: window.innerHeight }) : 0
      el.style.setProperty(what === 'scroll' ? '--scroll-end' : '--orb-room', `${px}px`)
      setRoom(px)
    }
    look()
    window.addEventListener('resize', look)
    const ro = typeof ResizeObserver === 'undefined' ? null : new ResizeObserver(look)
    ro?.observe(el)
    return () => {
      window.removeEventListener('resize', look)
      ro?.disconnect()
    }
  }, [at, what, key])
  ref.room = room
  return ref
}

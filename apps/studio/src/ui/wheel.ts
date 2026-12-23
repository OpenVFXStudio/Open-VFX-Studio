// What a wheel, or two fingers on a touchpad, ask for. Every place that scrolls or zooms by itself reads it here.
import { isMac } from '../system'

type Wheel = Pick<WheelEvent, 'deltaX' | 'deltaY' | 'shiftKey' | 'ctrlKey' | 'metaKey'>

/** How far, along one axis: with Shift sideways, else the way the fingers mostly go. They never go quite straight, so a
 *  little of the other axis must not take the movement over. */
export function wheelMove(e: Wheel): { x: number; y: number } {
  if (e.shiftKey) return { x: e.deltaX || e.deltaY, y: 0 }
  return Math.abs(e.deltaX) > Math.abs(e.deltaY) ? { x: e.deltaX, y: 0 } : { x: 0, y: e.deltaY }
}

/** How far to zoom, in a wheel's steps; null when it is no zoom. Ctrl and the wheel, ⌘ on a Mac. Two fingers that part come as
 *  Ctrl and small steps: on a Mac, where Ctrl is never the key for this, they are made to follow the fingers. */
export function wheelZoom(e: Wheel, mac = isMac): number | null {
  if (!mac) return e.ctrlKey ? e.deltaY : null
  if (e.ctrlKey) return e.deltaY * 5
  return e.metaKey ? e.deltaY : null
}

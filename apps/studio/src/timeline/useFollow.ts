// The timeline follows the playhead: while playing it turns the page when the playhead leaves the view, unless the user
// scrolled away from it by hand; a playhead moved while paused (the next marker, a frame step) is brought into sight.
import { useEffect, useRef } from 'react'
import { useStudio } from '../store'
import { xOf, type View } from './hitTest'
import type { TimelineView } from './useTimelineView'

/** Where the playhead stands in the page turned to, as a share of its width: near the edge it comes from while playing,
 *  in the middle when it jumped there. */
const AHEAD = 0.05
export type Turn = 'forward' | 'back' | 'jump'
const PLACE: Record<Turn, number> = { forward: AHEAD, back: 1 - AHEAD, jump: 0.5 }

export const inSight = (v: View, width: number, frame: number): boolean => {
  const x = xOf(v, frame)
  return x >= 0 && x <= width
}

/** The view that shows `frame`: the same one while it is in sight. */
export function pageTo(v: View, width: number, frame: number, turn: Turn): View {
  if (inSight(v, width, frame)) return v
  return { ...v, startFrame: Math.max(0, frame - width * v.framesPerPx * PLACE[turn]) }
}

export function useFollow({ view, size, setView }: Pick<TimelineView, 'view' | 'size' | 'setView'>): void {
  const latest = useRef({ view, width: size.w })
  latest.current = { view, width: size.w }
  /** The user scrolled the playhead out of sight during this playback. */
  const away = useRef(false)
  // The playhead leaves the view either by moving (the subscription below) or because the view moved: by hand.
  useEffect(() => {
    const { playing, playhead } = useStudio.getState()
    away.current = playing && !inSight(view, latest.current.width, playhead)
  }, [view])
  useEffect(
    () =>
      useStudio.subscribe((s, prev) => {
        const started = s.playing && !prev.playing
        if (started) away.current = false
        if (s.currentSequence !== prev.currentSequence || (s.playhead === prev.playhead && !started)) return
        const { view, width } = latest.current
        if (inSight(view, width, s.playhead)) return void (away.current = false)
        if (s.playing && away.current) return
        const back = s.playhead < prev.playhead && prev.playhead - s.playhead < (width * view.framesPerPx) / 2
        setView((v) => pageTo(v, width, s.playhead, !s.playing ? 'jump' : back ? 'back' : 'forward'))
      }),
    [setView],
  )
}

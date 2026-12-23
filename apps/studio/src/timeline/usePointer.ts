// The pointer on the timeline's canvas: scrubbing on the ruler, selecting (click, Ctrl / Shift click, a box), the four
// tools and their drags. A drag is worked out anew for every picture drawn (dragPlan.ts), so it follows the view when that
// scrolls under it, and is applied only when the pointer lets go. What the drag looks like is read by the painter
// (`shown`); nothing here goes through React while it moves.
import { useCallback, useEffect, useRef } from 'react'
import { itemEnd, snap, snapPoints, type Item, type Sequence, type Track } from '@ovs/project'
import { api } from '../api'
import { t } from '../i18n'
import { dragKeys, keysAt, keyUnder, type KeysInHand } from '../graph/onClip'
import { applyKeys, keyedItem, linesNow, pickKeys } from '../graph/state'
import { agentBusy, HUMAN, useStudio } from '../store'
import { applyPlan, cutAt, heldBy, note } from './act'
import { useBeats, withBeats } from '../sound/beats'
import { commandFor } from './commands'
import { pastEnds, planDragTo, trackUnder, type DragOf, type DragResult } from './dragPlan'
import { cutDrag, cutHit, type CutPress } from './cuts'
import type { DrawOptions } from './draw'
import { editIds, selectIds } from './edits'
import { contentEnd, frameAt, hitTest, RULER_H, rowY, visibleRange, xOf, type Hit } from './hitTest'
import { DragSession } from './interactions'
import { trackCalled, visibleRows, type Row } from './rows'
import { signedTime, shortTime } from './time'
import type { TimelineView } from './useTimelineView'
import { voiceTake } from '../voice/taking'

const DRAG_THRESHOLD_PX = 3
/** How near (pixels) an edge catches a cut, a marker or the playhead. */
export const SNAP_PX = 8
/** Within this of a side a drag scrolls the timeline, faster the farther past it. */
const SCROLL_PX = 24
/** An agent's edits wait while the user drags, and every op says which version it was made for: the locks only keep the
 *  clips in hand from others, so a drag of the whole timeline does not take one for each clip. */
const LOCKS_MOST = 24

/** Whether a trim takes what follows along. */
const ripples = (st: { tool: string; closeGaps: boolean }) => st.tool === 'ripple' || st.closeGaps

interface At {
  x: number
  y: number
}
type Press = At & {
  pointer: number
  x0: number
  y0: number
  /** The pointer went far enough to be a drag. */
  active: boolean
  alt: boolean
  /** The sides that may scroll the view: those the press was not already beside. */
  sides: { left: boolean; right: boolean; top: boolean; bottom: boolean }
} & (
    | { kind: 'scrub' }
    | { kind: 'pan'; startFrame: number; scrollY: number }
    | { kind: 'keys'; hand: KeysInHand }
    /** `frame`, `row`: where it began, in the timeline's own measures. */
    | { kind: 'box'; frame: number; row: number; keep: readonly string[]; before: readonly string[] }
    /** A transition's end or place, or a fade's handle (cuts.ts). */
    | { kind: 'cut'; press: CutPress; frame: number; locks: DragSession[] }
    | { kind: 'edit'; hit: Hit; mode: DragOf['mode']; edge?: 'start' | 'end'; frame: number; reduce: boolean; locked: boolean; locks: DragSession[]; points: { seq: Sequence; at: number[] } | null }
  )
type Edit = Extract<Press, { kind: 'edit' }>

export interface TimelinePointer {
  onPointerDown(e: React.PointerEvent): void
  onPointerMove(e: React.PointerEvent): void
  onPointerUp(e: React.PointerEvent): void
  onPointerCancel(): void
  onPointerLeave(): void
  /** What the drag, the box and the blade look like now. */
  shown(): Pick<DrawOptions, 'drag' | 'box' | 'blade' | 'keys'> & { hover?: string | null }
}

const same = (a: readonly string[], b: readonly string[]): boolean => a.length === b.length && a.every((x, i) => x === b[i])
const sourceFrames = (id: string): number | undefined => {
  const a = useStudio.getState().project?.assets[id]
  return a && a.kind !== 'image' ? a.durationFrames : undefined
}

/** Marks the sides the pointer is not beside: one it goes back to scrolls. */
function awayFrom(p: At & { sides: Press['sides'] }, { w, h }: { w: number; h: number }): void {
  const s = p.sides
  if (p.x >= SCROLL_PX) s.left = true
  if (p.x <= w - SCROLL_PX) s.right = true
  if (p.y >= RULER_H + SCROLL_PX) s.top = true
  if (p.y <= h - SCROLL_PX) s.bottom = true
}

export function useTimelinePointer(o: { tv: TimelineView; sequence: Sequence | undefined; tracks: readonly Track[]; rows: readonly Row[]; fps: number; schedule(): void }): TimelinePointer {
  const latest = useRef(o)
  latest.current = o
  const press = useRef<Press | null>(null)
  const hover = useRef<(At & { shift: boolean; alt: boolean }) | null>(null)
  const points = useRef<{ key: readonly unknown[]; at: number[] } | null>(null)

  const within = (alt: boolean) => (useStudio.getState().snapping && !alt ? SNAP_PX * latest.current.tv.view.framesPerPx : 0)

  /** The held clip as it is now (another edit may have moved it), or null when it went. */
  const held = (d: Edit): { item: Item; track: number } | null => {
    const { tracks } = latest.current
    const id = d.hit.item.id
    if (tracks[d.hit.trackIndex]?.items.includes(d.hit.item)) return { item: d.hit.item, track: d.hit.trackIndex }
    for (const [track, t] of tracks.entries()) for (const item of t.items) if (item.id === id) return { item, track }
    return null
  }

  const plan = (d: Edit): DragResult | null => {
    const { sequence: seq, tv, rows, tracks } = latest.current
    const st = useStudio.getState()
    const me = seq && held(d)
    if (!seq || !me) return null
    const own = selectIds(seq, [me.item.id], st.linking)
    // A drag takes everything chosen along; an edge and what a clip shows are the held clip's (and its partner's) alone.
    const alone = d.mode !== 'move' || st.selection.every((id) => own.includes(id))
    const ids = editIds(seq, alone ? [me.item.id] : st.selection, st.linking)
    if (d.points?.seq !== seq) {
      const exclude = new Set(ids)
      d.points = { seq, at: withBeats(seq, snapPoints(seq, { exclude, playhead: st.playhead, range: st.range }), exclude) }
    }
    const { view } = tv
    const pointer = frameAt(view, d.x)
    const y = d.y - RULER_H + view.scrollY
    return planDragTo(
      seq,
      { mode: d.mode, item: me.item, track: me.track, ...(d.edge ? { edge: d.edge } : {}), ids, alone },
      {
        frames: pointer - d.frame,
        pointer,
        track: trackUnder(rows, tracks, me.item, me.track, y),
        beyond: pastEnds(rows, tracks, me.track, y),
        points: d.points.at,
        within: within(d.alt),
        ripple: ripples(st),
        magnet: st.closeGaps,
        linking: st.linking,
        sourceFrames,
      },
    )
  }

  /** The key diamond of a chosen clip under the pointer (Select tool; nothing on a locked track or a closed group). */
  const diamond = (h: Hit | null, p: At): KeysInHand | null => {
    const { tv, rows } = latest.current
    const st = useStudio.getState()
    if (!h || h.folded || h.track.locked || st.tool !== 'select' || !st.selection.includes(h.item.id)) return null
    const row = rows.find((r) => r.kind === 'track' && r.track === h.trackIndex)
    return row ? keyUnder(tv.view, h.item, rowY(tv.view, row) + row.height - 2 / tv.size.dpr, p.x, p.y) : null
  }
  const keysDragged = (p: Extract<Press, { kind: 'keys' }>) => {
    const st = useStudio.getState()
    const found = keyedItem(st, p.hand.item)
    return found && { found, ...dragKeys(found, p.hand, latest.current.tv.view, p.x0, p.x, st.snapping && !p.alt ? st.playhead : null) }
  }

  /** The frame the blade would cut at (it catches what an edge catches), and the clip under it. */
  const blade = (p: At, alt: boolean): { frame: number; hit: Hit | null } => {
    const { sequence: seq, tv, rows, tracks } = latest.current
    const st = useStudio.getState()
    const hit = hitTest(tv.view, rows, tracks, p.x, p.y)
    const at = Math.max(0, Math.round(frameAt(tv.view, p.x)))
    const near = within(alt)
    if (!seq || !near) return { frame: at, hit }
    const key = [seq, hit?.item.id, st.playhead, st.range, useBeats.getState().found]
    if (!points.current || points.current.key.some((k, i) => k !== key[i])) points.current = { key, at: withBeats(seq, snapPoints(seq, { exclude: new Set(hit ? [hit.item.id] : []), playhead: st.playhead, range: st.range })) }
    return { frame: Math.round(snap(points.current.at, [at], near)?.at ?? at), hit }
  }

  const boxed = (b: Extract<Press, { kind: 'box' }>): string[] => {
    const { sequence: seq, tv, rows, tracks } = latest.current
    if (!seq) return []
    const now = frameAt(tv.view, b.x)
    const row = b.y - RULER_H + tv.view.scrollY
    const [f0, f1] = [Math.min(b.frame, now), Math.max(b.frame, now)]
    const ids = visibleRows(rows, Math.max(0, Math.min(b.row, row)), Math.max(b.row, row)).flatMap((r) => {
      const on = r.kind === 'track' ? [r.track] : r.kind === 'group' && !r.open ? r.tracks : []
      return on.flatMap((i) => {
        if (tracks[i]!.locked) return []
        const [lo, hi] = visibleRange(tracks[i]!.items, f0, f1)
        return tracks[i]!.items.slice(lo, hi).map((x) => x.id)
      })
    })
    const kept = new Set(b.keep)
    return selectIds(seq, [...b.keep, ...ids.filter((id) => !kept.has(id))], useStudio.getState().linking)
  }

  /** The clip is one of several that are chosen: a drag moves them all, by its edges too (they are most of a clip when the
   *  whole timeline is in sight). */
  const several = (id: string): boolean => {
    const { sequence: seq } = latest.current
    const { selection, linking } = useStudio.getState()
    if (!seq || selection.length < 2 || !selection.includes(id)) return false
    const own = selectIds(seq, [id], linking)
    return selection.some((x) => !own.includes(x))
  }

  /** The transition or the fade handle under the pointer; only the Select tool takes them. */
  const cutUnder = (p: At): CutPress | null => {
    const { sequence: seq, tv, rows } = latest.current
    if (!seq || useStudio.getState().tool !== 'select') return null
    return cutHit(tv.view, rows, seq, p.x, p.y)
  }
  const dragged = (p: Extract<Press, { kind: 'cut' }>) => {
    const { sequence: seq, tv, fps } = latest.current
    return seq ? cutDrag(seq, p.press, frameAt(tv.view, p.x) - p.frame, fps, useStudio.getState().linking) : null
  }

  const cursor = () => {
    const el = o.tv.canvas.current
    if (!el) return
    const { tv, rows, tracks } = latest.current
    const p = press.current
    const st = useStudio.getState()
    const at = hover.current
    const set = (c: string) => el.style.cursor !== c && (el.style.cursor = c)
    if (p?.kind === 'pan') return set('grabbing')
    if (p?.kind === 'edit' && p.active) return set(p.mode === 'move' ? 'grabbing' : 'ew-resize')
    if (p?.kind === 'keys') return set('ew-resize')
    if (p?.kind === 'cut') return set(p.press.on === 'cut' && p.press.part === 'body' ? 'grabbing' : 'ew-resize')
    if (p || !at || at.y < RULER_H) return set('default')
    const cut = cutUnder(at)
    if (cut) return set(tracks[cut.track]?.locked ? 'default' : cut.on === 'cut' && cut.part === 'body' ? 'pointer' : 'ew-resize')
    if (st.tool === 'blade') return set('crosshair')
    const h = hitTest(tv.view, rows, tracks, at.x, at.y)
    if (!h || h.folded || h.track.locked) return set('default')
    if (diamond(h, at)) return set('pointer')
    set(st.tool === 'select' && (h.zone === 'body' || several(h.item.id)) ? 'grab' : 'ew-resize')
  }

  /** The clip under the pointer, whose fade handles show. */
  const hoveredClip = (): string | null => {
    const at = hover.current
    const { tv, rows, tracks } = latest.current
    if (!at || at.y < RULER_H || useStudio.getState().tool !== 'select' || agentBusy(useStudio.getState())) return null
    const h = hitTest(tv.view, rows, tracks, at.x, at.y)
    return h && !h.folded && !h.track.locked ? h.item.id : null
  }

  const stop = useCallback((): boolean => {
    const p = press.current
    press.current = null
    if (p?.kind === 'edit' || p?.kind === 'cut') for (const l of p.locks) l.end()
    latest.current.schedule()
    return p !== null
  }, [])

  /** Gives the drag up: everything is as it was before the press. */
  const cancel = useCallback((): boolean => {
    const p = press.current
    if (p?.kind === 'box') useStudio.getState().setSelection([...p.before])
    return stop()
  }, [stop])

  /** Takes the clips in hand, the held one first, one after the other. */
  const hold = (d: Edit) => {
    const { sequence: seq } = latest.current
    const st = useStudio.getState()
    if (!seq) return
    const ids = [...new Set([d.hit.item.id, ...(d.mode === 'move' ? st.selection : selectIds(seq, [d.hit.item.id], st.linking))])].slice(0, LOCKS_MOST)
    for (const id of ids) {
      const lock = new DragSession(api, id, HUMAN, (m) => {
        useStudio.getState().showToast(m)
        if (press.current === d) cancel()
      })
      d.locks.push(lock)
      void lock.start()
    }
  }

  const scrub = (x: number) => {
    const { view, size } = latest.current.tv
    useStudio.getState().setPlayhead(frameAt(view, Math.max(0, Math.min(size.w - 1, x))))
  }

  /** The press went on to where the pointer is now. */
  const follow = (p: Press) => {
    const { tv, schedule } = latest.current
    if (!p.active && Math.abs(p.x - p.x0) + Math.abs(p.y - p.y0) >= DRAG_THRESHOLD_PX) {
      if (p.kind === 'edit' && p.locked) {
        // A drag on a locked track says why nothing moves.
        const { tracks } = latest.current
        note(t().timeline.trackLocked(trackCalled(tracks, p.hit.trackIndex)))
        press.current = null
        return
      }
      p.active = true
      if (p.kind === 'cut') {
        const id = p.press.on === 'cut' ? p.press.cut.from.id : p.press.item.id
        const lock = new DragSession(api, id, HUMAN, (m) => {
          useStudio.getState().showToast(m)
          if (press.current === p) cancel()
        })
        p.locks.push(lock)
        void lock.start()
      }
      if (p.kind === 'edit') hold(p)
      if (p.kind !== 'pan') requestAnimationFrame(scroll)
      cursor()
    }
    if (p.kind === 'scrub') scrub(p.x)
    else if (p.kind === 'pan') tv.setView((v) => ({ ...v, startFrame: p.startFrame - (p.x - p.x0) * v.framesPerPx, scrollY: p.scrollY - (p.y - p.y0) }))
    else if (p.active) {
      if (p.kind === 'box') {
        const ids = boxed(p)
        const st = useStudio.getState()
        if (!same(ids, st.selection)) st.setSelection(ids)
      }
      schedule()
    }
  }

  /** While something is dragged beside a side of the timeline, it scrolls that way. */
  const scroll = () => {
    const p = press.current
    if (!p?.active || p.kind === 'pan' || p.kind === 'keys') return
    const { tv, rows, tracks } = latest.current
    const { w, h } = tv.size
    const s = p.sides
    awayFrom(p, tv.size)
    const down = p.kind === 'box' || (p.kind === 'edit' && p.mode === 'move')
    const past = (by: number) => Math.min(60, Math.max(0, by)) * 0.4
    const dx = (s.right || p.x > w ? past(p.x - w + SCROLL_PX) : 0) - (s.left || p.x < 0 ? past(SCROLL_PX - p.x) : 0)
    const dy = down && rows.length ? (s.bottom || p.y > h ? past(p.y - h + SCROLL_PX) : 0) - (s.top || p.y < RULER_H ? past(RULER_H + SCROLL_PX - p.y) : 0) : 0
    if (dx || dy) {
      // Clips may go on past the end; the playhead and a box find nothing there.
      const last = p.kind === 'edit' || p.kind === 'cut' ? Infinity : contentEnd(tracks) - (w / 2) * tv.view.framesPerPx
      tv.setView((v) => ({ ...v, startFrame: dx > 0 ? Math.max(v.startFrame, Math.min(last, v.startFrame + dx * v.framesPerPx)) : v.startFrame + dx * v.framesPerPx, scrollY: v.scrollY + dy }))
      if (p.kind !== 'edit') follow(p)
    }
    requestAnimationFrame(scroll)
  }

  const local = (e: { clientX: number; clientY: number }): At => {
    const r = o.tv.canvas.current!.getBoundingClientRect()
    return { x: e.clientX - r.left, y: e.clientY - r.top }
  }

  // (The press itself moves the focus to the timeline, the nearest thing around the canvas that takes it.)
  const onPointerDown = (e: React.PointerEvent) => {
    if (press.current && press.current.pointer !== e.pointerId) return
    // The same pointer pressed again: its release never came.
    if (press.current) cancel()
    const { sequence: seq, tv, rows, tracks } = latest.current
    const { view } = tv
    const p = local(e)
    const base = { ...p, x0: p.x, y0: p.y, pointer: e.pointerId, active: false, alt: e.altKey, sides: { left: false, right: false, top: false, bottom: false } }
    awayFrom(base, tv.size)
    const begin = (next: Press) => {
      press.current = next
      try {
        o.tv.canvas.current?.setPointerCapture?.(e.pointerId)
      } catch {
        /* not capturable */
      }
      cursor()
    }
    if (e.button === 1) {
      e.preventDefault()
      return begin({ ...base, kind: 'pan', startFrame: view.startFrame, scrollY: view.scrollY })
    }
    const st = useStudio.getState()
    if (p.y < RULER_H) {
      if (e.button !== 0) return
      scrub(p.x)
      return begin({ ...base, kind: 'scrub' })
    }
    const cut = e.button === 0 ? cutUnder(p) : null
    if (cut && !(cut.on === 'fade' && several(cut.item.id))) {
      if (cut.on === 'cut') {
        const id = cut.cut.from.id
        const was = st.cuts.includes(id)
        if (e.shiftKey || e.ctrlKey || e.metaKey) return st.setCuts(was ? st.cuts.filter((c) => c !== id) : [...st.cuts, id])
        if (!was) st.setCuts([id])
      } else if (!st.selection.includes(cut.item.id)) st.setSelection(seq ? selectIds(seq, [cut.item.id], st.linking) : [cut.item.id])
      if (agentBusy(st) || tracks[cut.track]?.locked) return
      return begin({ ...base, kind: 'cut', press: cut, frame: frameAt(view, p.x), locks: [] })
    }
    const hit = hitTest(view, rows, tracks, p.x, p.y)
    const more = e.shiftKey || e.ctrlKey || e.metaKey
    if (e.button === 0 && st.tool === 'blade') {
      if (agentBusy(st) || (hit?.folded && !e.shiftKey)) return
      const cut = blade(p, e.altKey)
      if (e.shiftKey) cutAt(cut.frame, null)
      else if (cut.hit) cutAt(cut.frame, cut.hit.item.id)
      return
    }
    // A closed group's row shows its tracks together: a click there goes to that time.
    if (e.button === 0 && !more && (hit ? hit.folded : rows.some((r) => r.kind === 'group' && !r.open && p.y >= rowY(view, r) && p.y < rowY(view, r) + r.height))) st.setPlayhead(frameAt(view, p.x))
    if (!hit) {
      const keep = more ? st.selection : []
      if (e.button === 0) begin({ ...base, kind: 'box', frame: frameAt(view, p.x), row: p.y - RULER_H + view.scrollY, keep, before: st.selection })
      if (!more && (st.selection.length || st.cuts.length)) st.setSelection([])
      return
    }
    const id = hit.item.id
    const keys = e.button === 0 && !more && !agentBusy(st) ? diamond(hit, p) : null
    if (keys) return begin({ ...base, kind: 'keys', hand: keys })
    const own = seq ? selectIds(seq, [id], st.linking) : [id]
    const was = st.selection.includes(id)
    if (more && e.button === 0) st.setSelection(was ? st.selection.filter((s) => !own.includes(s)) : [...own, ...st.selection.filter((s) => !own.includes(s))])
    else if (!was) st.setSelection(own)
    // While an agent works, and in a closed group, clips can be selected but not moved; a right-click selects and opens
    // the menu.
    if (agentBusy(st) || e.button !== 0 || hit.folded || (more && was)) return
    const frame = frameAt(view, p.x)
    const edge = several(id) ? undefined : hit.zone === 'startEdge' ? 'start' : hit.zone === 'endEdge' ? 'end' : undefined
    const nearer = frame - hit.item.start < itemEnd(hit.item) - frame ? 'start' : 'end'
    const how: Pick<Edit, 'mode' | 'edge'> = st.tool === 'slip' ? { mode: 'slip' } : st.tool === 'ripple' ? { mode: 'trim', edge: edge ?? nearer } : edge ? { mode: 'trim', edge } : { mode: 'move' }
    begin({ ...base, kind: 'edit', hit, ...how, frame, reduce: was && !more, locked: hit.track.locked === true, locks: [], points: null })
  }

  const onPointerMove = (e: React.PointerEvent) => {
    const at = local(e)
    const over = hoveredClip()
    hover.current = { ...at, shift: e.shiftKey, alt: e.altKey }
    if (hoveredClip() !== over) latest.current.schedule()
    const p = press.current
    if (!p) {
      cursor()
      if (useStudio.getState().tool === 'blade') latest.current.schedule()
      return
    }
    if (p.pointer !== e.pointerId) return
    Object.assign(p, at, { alt: e.altKey })
    follow(p)
  }

  const onPointerUp = (e: React.PointerEvent) => {
    const p = press.current
    if (!p || p.pointer !== e.pointerId) return
    Object.assign(p, local(e), { alt: e.altKey })
    if (p.kind === 'keys') {
      const d = keysDragged(p)
      // A click goes to the keys and picks them in the graph; a drag moves them.
      if (p.active && d) applyKeys(d.found, d.plan)
      else if (d) {
        pickKeys(p.hand.item, keysAt(linesNow(d.found), p.hand.t))
        useStudio.getState().setPlayhead(p.hand.t)
      }
    }
    if (p.kind === 'cut') {
      const { sequence: seq } = latest.current
      const done = p.active ? dragged(p) : null
      if (seq && done) applyPlan(seq, done, 'gap', p.press.on === 'fade' ? 'fade' : 'transition')
      // A click on one of several chosen transitions leaves that one.
      else if (!p.active && p.press.on === 'cut' && useStudio.getState().cuts.length > 1) useStudio.getState().setCuts([p.press.cut.from.id])
    }
    if (p.kind === 'edit') {
      const { sequence: seq } = latest.current
      if (!p.active) {
        const st = useStudio.getState()
        if (p.reduce && seq) st.setSelection(selectIds(seq, [p.hit.item.id], st.linking))
      } else {
        const done = plan(p)
        // The rest that could not go along is said; a drag that simply went as far as it could is not (a trim that
        // the clip beside it stopped).
        const st = useStudio.getState()
        const plain = p.mode === 'trim' && !ripples(st) && done?.stopped?.why === 'collision'
        if (seq && done) applyPlan(seq, plain ? { ...done, stopped: undefined } : done, 'gap', undefined, done.again)
      }
    }
    stop()
    cursor()
  }

  const onPointerLeave = () => {
    hover.current = null
    if (!press.current) latest.current.schedule()
  }

  const shown = (): ReturnType<TimelinePointer['shown']> => {
    const p = press.current
    const st = useStudio.getState()
    const { tv, fps } = latest.current
    if (!p) {
      const at = hover.current
      if (st.tool !== 'blade') return { hover: hoveredClip() }
      if (!at || at.y < RULER_H || agentBusy(st)) return {}
      const { frame, hit } = blade(at, at.alt)
      if (at.shift) return { blade: { frame, track: null } }
      return hit && !hit.folded && !hit.track.locked && frame > hit.item.start && frame < itemEnd(hit.item) ? { blade: { frame, track: hit.trackIndex } } : {}
    }
    if (!p.active) return {}
    if (p.kind === 'cut') {
      const d = dragged(p)
      return d ? { hover: p.press.on === 'fade' ? p.press.item.id : null, drag: { mode: 'slip', ghosts: [], shown: d.shown, caught: null, tag: { text: d.text, x: p.x, y: p.y }, newTrack: '' } } : {}
    }
    if (p.kind === 'box') return { box: { x0: xOf(tv.view, p.frame), y0: p.row - tv.view.scrollY + RULER_H, x1: p.x, y1: p.y } }
    if (p.kind === 'keys') {
      const d = keysDragged(p)
      return d ? { keys: { item: p.hand.item, times: d.times, tag: { text: signedTime(d.by, fps), x: p.x, y: p.y } } } : {}
    }
    if (p.kind !== 'edit') return {}
    const d = plan(p)
    if (!d) return {}
    const mine = d.ghosts.find((g) => g.item.id === p.hit.item.id)
    const words = () => {
      const m = t().timeline
      const by = signedTime(d.by, fps)
      if (d.limit) return m.footageEnds[d.limit.footage]
      if (p.mode !== 'trim') return by
      // What follows a ripple cannot close up: the gap that stays has its reason beside it.
      const held = ripples(st) && d.stopped?.why === 'collision' ? heldBy(latest.current.tracks, d.stopped) : []
      if (held.length) return `${by} · ${m.inTheWay(held)}`
      return `${by} · ${shortTime((mine?.end ?? itemEnd(p.hit.item)) - (mine?.start ?? p.hit.item.start), fps)}`
    }
    return { drag: { mode: p.mode, ghosts: d.ghosts, ...(d.shown ? { shown: d.shown } : {}), caught: d.caught, ...(d.limit ? { limit: d.limit } : {}), tag: { text: words(), x: p.x, y: p.y }, newTrack: t().timeline.newTrack } }
  }

  // While something is dragged the keys are the drag's: Escape gives it up, Alt frees it from what it catches, the
  // snapping key turns that over. No other command of the timeline may change what is in hand.
  const calls = useRef({ cancel, follow, cursor })
  calls.current = { cancel, follow, cursor }
  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      const p = press.current
      const down = e.type === 'keydown'
      if (e.key === 'Alt' || e.key === 'Shift') {
        if (hover.current) hover.current = { ...hover.current, ...(e.key === 'Alt' ? { alt: down } : { shift: down }) }
        if (p && e.key === 'Alt') {
          p.alt = down
          e.preventDefault()
        }
        latest.current.schedule()
        return
      }
      if (!p || !down) return
      const c = commandFor(e)
      if (e.key === 'Escape') calls.current.cancel()
      else if (c?.id === 'snapping') return latest.current.schedule()
      // Space plays nothing under what is in hand; a voice being recorded it ends.
      else if (e.key === ' ' ? voiceTake(useStudio.getState()) !== null : !c || (!c.timeline && c.group !== 'edit')) return
      e.preventDefault()
      e.stopImmediatePropagation()
    }
    window.addEventListener('keydown', key, true)
    window.addEventListener('keyup', key, true)
    const off = useStudio.subscribe((s, prev) => {
      // An agent began to work: what is in hand goes back.
      if (press.current && ['edit', 'keys', 'cut'].includes(press.current.kind) && agentBusy(s) && !agentBusy(prev)) calls.current.cancel()
      if (s.tool !== prev.tool || s.snapping !== prev.snapping) {
        calls.current.cursor()
        latest.current.schedule()
      }
    })
    return () => {
      window.removeEventListener('keydown', key, true)
      window.removeEventListener('keyup', key, true)
      off()
      // Never leave a lock behind.
      stop()
    }
  }, [stop])

  return { onPointerDown, onPointerMove, onPointerUp, onPointerCancel: () => void cancel(), onPointerLeave, shown }
}

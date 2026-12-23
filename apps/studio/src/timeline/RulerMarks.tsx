// The markers and the in / out range on the timeline's ruler: DOM over the canvas, so each is a thing of its own for the
// pointer, the keyboard and a screen reader. What they do is in marks.ts; the playhead is never read here while it moves.
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { snap, snapPoints, type Marker, type Sequence } from '@ovs/project'
import { useT } from '../i18n'
import { agentBusy, useStudio } from '../store'
import { withBeats } from '../sound/beats'
import { isMenuKey, placeMenu, type Rect } from '../ui/ContextMenu'
import { Leave, useLeaving } from '../ui/Leave'
import { CopyChapters } from './CopyChapters'
import { focusTimeline } from './focus'
import { contentEnd, frameAt, xOf } from './hitTest'
import { clearRange, markBeside, marksInSight, nudgeMarker, saveMarker, removeMarker, useMarks, withEdge } from './marks'
import { timeCode } from './time'
import { TRACK_COLORS } from './trackEdits'
import { useFollow } from './useFollow'
import type { TimelineView } from './useTimelineView'
import { voiceTake } from '../voice/taking'

const DRAG_PX = 3
/** How near (pixels) a dragged marker or range end catches a cut, the playhead or another marker. */
const SNAP_PX = 8
/** Within this of a side of the timeline a drag scrolls it, by a share of the way past that line on every frame. */
const SCROLL_PX = 24

/** A drag along the ruler: what it moves (`id`), and the frame it is at now. */
type Dragging = { id: string; at: number }
type Drag = { id: string; pointer: number; x0: number; from: number; x: number; free: boolean; points: number[]; active: boolean; done(at: number): void; click?(): void }

/** Drags along the ruler, one at a time: snapped (not with Alt, nor with Snapping off), scrolling at the sides, given up with Escape. */
function useRulerDrag(tv: TimelineView, box: React.RefObject<HTMLElement>) {
  const [now, setNow] = useState<Dragging | null>(null)
  const drag = useRef<Drag | null>(null)
  const latest = useRef(tv)
  latest.current = tv
  /** The frame the pointer has taken it to. */
  const place = (d: Drag): number => {
    const { view } = latest.current
    const at = Math.max(0, Math.round(frameAt(view, d.x) - d.from))
    const caught = d.free || !useStudio.getState().snapping ? null : snap(d.points, [at], SNAP_PX * view.framesPerPx)
    return caught ? Math.round(caught.at) : at
  }
  const show = useCallback(() => {
    const d = drag.current
    if (d?.active) {
      const at = place(d)
      setNow((n) => (n?.id === d.id && n.at === at ? n : { id: d.id, at }))
    }
  }, [])
  const held = now !== null
  useEffect(() => {
    if (!held) return
    let raf = 0
    const scroll = () => {
      const d = drag.current
      const { size, setView } = latest.current
      const over = d ? (d.x < SCROLL_PX ? d.x - SCROLL_PX : d.x > size.w - SCROLL_PX ? d.x - size.w + SCROLL_PX : 0) : 0
      if (over) setView((v) => ({ ...v, startFrame: v.startFrame + Math.max(-60, Math.min(60, over)) * 0.4 * v.framesPerPx }))
      raf = requestAnimationFrame(scroll)
    }
    raf = requestAnimationFrame(scroll)
    return () => cancelAnimationFrame(raf)
  }, [held])
  // The view scrolled under the pointer: what is dragged goes with it.
  useEffect(show, [tv.view, show])

  useEffect(() => {
    const localX = (e: PointerEvent) => e.clientX - (box.current?.getBoundingClientRect().left ?? 0)
    const move = (e: PointerEvent) => {
      const d = drag.current
      if (!d || e.pointerId !== d.pointer) return
      d.x = localX(e)
      d.free = e.altKey
      if (!d.active && Math.abs(d.x - d.x0) >= DRAG_PX) d.active = true
      show()
    }
    const end = (keep: boolean) => {
      const d = drag.current
      drag.current = null
      setNow(null)
      if (!d || !keep) return
      if (d.active) d.done(place(d))
      else d.click?.()
    }
    const up = (e: PointerEvent) => {
      if (e.pointerId !== drag.current?.pointer) return
      move(e)
      end(true)
    }
    const cancel = (e: PointerEvent) => e.pointerId === drag.current?.pointer && end(false)
    const key = (e: KeyboardEvent) => {
      const gives = e.key === 'Escape'
      if (!drag.current || (!gives && (e.key !== ' ' || voiceTake(useStudio.getState())))) return
      e.preventDefault()
      e.stopPropagation()
      if (gives) end(false)
    }
    window.addEventListener('pointermove', move)
    window.addEventListener('pointerup', up)
    window.addEventListener('pointercancel', cancel)
    window.addEventListener('keydown', key, true)
    return () => {
      window.removeEventListener('pointermove', move)
      window.removeEventListener('pointerup', up)
      window.removeEventListener('pointercancel', cancel)
      window.removeEventListener('keydown', key, true)
    }
  }, [box, show])

  /** `at`: the frame it is at now. `points`: what it catches. `done`: let go somewhere else. */
  const begin = (e: React.PointerEvent, o: { id: string; at: number; points: number[]; done(at: number): void; click?(): void }) => {
    if (e.button !== 0) return
    const x = e.clientX - (box.current?.getBoundingClientRect().left ?? 0)
    const { at, ...rest } = o
    drag.current = { ...rest, pointer: e.pointerId, x0: x, x, from: frameAt(latest.current.view, x) - at, free: e.altKey, active: false }
  }
  return { now, begin }
}

export function RulerMarks({ sequence, fps, tv }: { sequence: Sequence; fps: number; tv: TimelineView }) {
  const { view, size } = tv
  const m = useT()
  const tl = m.timeline
  const range = useStudio((s) => s.range)
  const held = useStudio(agentBusy)
  const open = useMarks((s) => s.open)
  const box = useRef<HTMLDivElement>(null)
  const drag = useRulerDrag(tv, box)
  useFollow(tv)
  /** The marker the arrow keys reached last: the one Tab comes back to, drawn also while out of sight. */
  const [current, setCurrent] = useState<string | null>(null)
  /** The open marker as its popover has it now. */
  const [draft, setDraft] = useState<Draft | null>(null)

  const seek = (at: number) => useStudio.getState().setPlayhead(at)
  const points = (without?: string) => {
    const s = useStudio.getState()
    return withBeats(sequence, snapPoints(without ? { ...sequence, markers: sequence.markers.filter((k) => k.id !== without) } : sequence, { exclude: new Set(), playhead: s.playhead, ...(without ? { range: s.range } : {}) }))
  }

  // The wheel over a marker is the timeline's (its listener is on the canvas under them).
  const canvas = tv.canvas
  useEffect(() => {
    const el = box.current
    if (!el) return
    const wheel = (e: WheelEvent) => {
      e.preventDefault()
      canvas.current?.dispatchEvent(new WheelEvent('wheel', e))
    }
    el.addEventListener('wheel', wheel, { passive: false })
    return () => el.removeEventListener('wheel', wheel)
  }, [canvas])

  const moved = drag.now
  const markers = useMemo(() => (moved ? sequence.markers.map((k) => (k.id === moved.id ? { ...k, at: moved.at } : k)) : sequence.markers), [sequence.markers, moved])
  const r = range && moved && (moved.id === 'in' || moved.id === 'out') ? withEdge(range, moved.id, moved.at) : range
  const x0 = r ? xOf(view, r.in) : 0
  const x1 = r ? xOf(view, r.out) : 0
  const shown = marksInSight(markers, view, size.w, r ? [x0, x1 - END_W] : [])
  const keep = markers.find((k) => k.id === current)
  const drawn = keep && !shown.some((s) => s.marker.id === keep.id) ? [...shown, { marker: keep, x: xOf(view, keep.at), room: 0 }] : shown
  const tabStop = keep?.id ?? shown[0]?.marker.id

  const focusMark = (id: string | null) => requestAnimationFrame(() => (id ? box.current?.querySelector<HTMLElement>(`[data-marker="${id}"]`) : box.current?.closest<HTMLElement>('.timeline-wrap'))?.focus({ preventScroll: true }))
  /** Opened with a key on the marker itself: then the focus goes back there. */
  const byKey = useRef(false)
  const edit = (id: string, key = false) => {
    if (held) return
    byKey.current = key
    useMarks.setState({ open: id })
  }
  const remove = (marker: Marker) => {
    if (held) return
    const next = markBeside(sequence.markers, marker.at, 1) ?? markBeside(sequence.markers, marker.at, -1)
    removeMarker(sequence.id, marker.id)
    setCurrent(next?.id ?? null)
    focusMark(next?.id ?? null)
  }
  const onMarkKey = (e: React.KeyboardEvent, marker: Marker) => {
    const step = e.code === 'Comma' ? -1 : e.code === 'Period' ? 1 : 0
    if (e.key === 'Enter' || isMenuKey(e)) edit(marker.id, true)
    else if (e.key === 'Delete' || e.key === 'Backspace') {
      // Held down it would go on to the next marker, which has the focus then.
      if (!e.repeat) remove(marker)
    } else if (step && !e.ctrlKey && !e.metaKey && !e.altKey) {
      const at = Math.max(0, marker.at + step * (e.shiftKey ? 10 : 1))
      if (!held && at !== marker.at) nudgeMarker(sequence.id, marker.id, at)
      seek(at)
    } else if ((e.key === 'ArrowLeft' || e.key === 'ArrowRight') && !e.ctrlKey && !e.altKey && !e.shiftKey && !e.metaKey) {
      const to = markBeside(sequence.markers, marker.at, e.key === 'ArrowLeft' ? -1 : 1)
      if (to) {
        setCurrent(to.id)
        seek(to.at)
        focusMark(to.id)
      }
    } else return
    e.preventDefault()
    e.stopPropagation()
  }

  // The range's ends stand inside the band, or outside where it is too narrow to hold both.
  const inside = x1 - x0 >= 2 * END_W + 2
  const endX = (edge: 'in' | 'out') => (edge === 'in' ? Math.round(inside ? x0 : x0 - END_W) : Math.round(inside ? x1 - END_W : x1))
  const tc = (at: number) => timeCode(at, fps)
  const openMark = open === null ? undefined : sequence.markers.find((k) => k.id === open)
  // An open marker that went (undone, another sequence) closes its popover.
  useEffect(() => {
    if (open !== null && !openMark) useMarks.setState({ open: null })
  }, [open, openMark])

  // What they cover of the ruler, a name as wide as its words are: no time is drawn there.
  useLayoutEffect(() => {
    const marks = drawn.map(({ marker, x }) => {
      const wide = box.current?.querySelector<HTMLElement>(`[data-marker="${marker.id}"]`)?.offsetWidth ?? 0
      return [Math.round(x) - MARK_HALF, Math.round(x) + wide - 11] as const
    })
    const covered = [...(r ? (['in', 'out'] as const).map((e) => [endX(e), endX(e) + END_W] as const) : []), ...marks]
    if (String(covered) !== String(useMarks.getState().covered)) useMarks.setState({ covered })
  })
  useEffect(() => () => useMarks.setState({ covered: [] }), [])

  return (
    <>
      {r && (
        <div className="tl-range" aria-hidden="true">
          <div className="tl-range-off" style={{ left: 0, width: clamp(x0, size.w) }} />
          <div className="tl-range-band" data-testid="timeline-range" style={{ left: clamp(x0, size.w), width: clamp(x1, size.w) - clamp(x0, size.w) }} />
          <div className="tl-range-off" style={{ left: clamp(x1, size.w), right: 0 }} />
        </div>
      )}
      <div ref={box} className="tl-marks" role="group" aria-label={tl.marks}>
        {r &&
          (['in', 'out'] as const).map((edge) => {
            const x = edge === 'in' ? x0 : x1
            if (x < -END_W || x > size.w + END_W) return null
            const at = edge === 'in' ? r.in : r.out
            const set = (to: number) => range && useStudio.setState({ range: withEdge(range, edge, to) })
            return (
              <div
                key={edge}
                className={`tl-range-end ${edge}${moved?.id === edge ? ' dragging' : ''}`}
                role="slider"
                tabIndex={0}
                aria-label={edge === 'in' ? tl.rangeIn : tl.rangeOut}
                title={`${edge === 'in' ? tl.rangeIn : tl.rangeOut} · ${tc(at)}`}
                aria-valuemin={edge === 'in' ? 0 : r.in + 1}
                aria-valuemax={edge === 'in' ? r.out - 1 : Math.max(r.out, contentEnd(sequence.tracks))}
                aria-valuenow={at}
                aria-valuetext={tc(at)}
                style={{ transform: `translateX(${endX(edge)}px)` }}
                onPointerDown={(e) => drag.begin(e, { id: edge, at, points: points(), done: set })}
                onKeyDown={(e) => {
                  const step = e.key === 'ArrowLeft' || e.key === 'ArrowDown' ? -1 : e.key === 'ArrowRight' || e.key === 'ArrowUp' ? 1 : 0
                  if (step && !e.ctrlKey && !e.altKey && !e.metaKey) set(at + step * (e.shiftKey ? 10 : 1))
                  else if (e.key === 'Delete' || e.key === 'Backspace') {
                    clearRange()
                    focusMark(null)
                  } else return
                  e.preventDefault()
                  e.stopPropagation()
                }}
              />
            )
          })}
        {drawn.map(({ marker, x, room }) => {
          const isOpen = marker.id === open
          const { color, label, kind } = { ...looks(marker), ...(isOpen ? draft : null) }
          const name = tl.markLabel(kind, label, tc(marker.at))
          return (
            <button
              key={marker.id}
              type="button"
              data-marker={marker.id}
              className={`tl-mark ${kind}${isOpen ? ' open' : ''}${moved?.id === marker.id ? ' dragging' : ''}`}
              tabIndex={marker.id === tabStop ? 0 : -1}
              aria-label={name}
              aria-haspopup="dialog"
              aria-expanded={isOpen}
              title={name}
              style={{ transform: `translateX(${Math.round(x)}px)`, ...(color ? { '--mark-color': color } : {}) } as React.CSSProperties}
              onFocus={() => setCurrent(marker.id)}
              onPointerDown={(e) => {
                const at = marker.at
                if (held) return e.button === 0 ? seek(at) : undefined
                drag.begin(e, { id: marker.id, at, points: points(marker.id), done: (to) => to !== at && saveMarker(sequence.id, marker, { at: to }), click: () => seek(at) })
              }}
              // A screen reader's click has no pointer.
              onClick={(e) => e.detail === 0 && seek(marker.at)}
              onDoubleClick={() => edit(marker.id)}
              onContextMenu={(e) => {
                e.preventDefault()
                e.stopPropagation()
                edit(marker.id)
              }}
              onKeyDown={(e) => onMarkKey(e, marker)}
            >
              <svg viewBox="0 0 10 13" width="10" height="13" aria-hidden="true">
                <path d={kind === 'chapter' ? 'M0 0h10v13L5 9 0 13z' : 'M1.5 0h7A1.5 1.5 0 0 1 10 1.5V8l-5 5-5-5V1.5A1.5 1.5 0 0 1 1.5 0z'} />
              </svg>
              {room > 0 && label && (
                <span className="tl-mark-name" style={{ maxWidth: Math.min(room, NAME_MAX) }}>
                  {label}
                </span>
              )}
              {moved?.id === marker.id && <span className="tl-mark-time">{tc(marker.at)}</span>}
            </button>
          )
        })}
      </div>
      <span role="status" className="sr-only">
        {range ? tl.rangeSaid(tc(range.in), tc(range.out)) : ''}
      </span>
      <Leave>
        {openMark && (
          <MarkPopover
            key={openMark.id}
            marker={openMark}
            markers={sequence.markers}
            fps={fps}
            end={contentEnd(sequence.tracks.filter((t) => !t.muted))}
            time={tc(openMark.at)}
            place={() => box.current?.querySelector(`[data-marker="${openMark.id}"]`)?.getBoundingClientRect()}
            onDraft={setDraft}
            onDone={(d) => {
              if (d) saveMarker(sequence.id, openMark, d)
              useMarks.setState({ open: null })
              setDraft(null)
            }}
            onRemove={() => {
              useMarks.setState({ open: null })
              setDraft(null)
              remove(openMark)
            }}
            onBack={() => {
              if (byKey.current) focusMark(openMark.id)
              else focusTimeline()
              byKey.current = false
            }}
          />
        )}
      </Leave>
    </>
  )
}

const END_W = 8
/** Half a flag's width; its button starts 3 px before it, and ends 3 px after the name. */
const MARK_HALF = 5
const NAME_MAX = 160
const clamp = (x: number, w: number): number => Math.min(w, Math.max(0, x))

type Look = { label: string; color: string | null; kind: Marker['kind'] }
const looks = (k: Marker): Look => ({ label: k.label, color: k.color ?? null, kind: k.kind })
const KINDS: readonly Marker['kind'][] = ['marker', 'chapter']
/** What of a marker the user has changed; the rest stays as it is, also where an agent changes it meanwhile. */
type Draft = Partial<Look>

/** A marker's kind, name and colour. Enter or leaving it keeps what was changed (one edit), Escape gives it up. */
function MarkPopover({ marker, markers, fps, end, time, place, onDraft, onDone, onRemove, onBack }: { marker: Marker; markers: readonly Marker[]; fps: number; end: number; time: string; place(): DOMRect | undefined; onDraft(d: Draft): void; onDone(d: Draft | null): void; onRemove(): void; onBack(): void }) {
  const m = useT()
  const tl = m.timeline
  const ref = useRef<HTMLDivElement>(null)
  const leaving = useLeaving()
  const [draft, setDraft] = useState<Draft>({})
  const look = { ...looks(marker), ...draft }
  const [pos, setPos] = useState<{ left: number; top: number }>({ left: 0, top: 0 })
  const change = (d: Partial<Draft>) => {
    const next = { ...draft, ...d }
    setDraft(next)
    onDraft(next)
  }
  useLayoutEffect(() => {
    const el = ref.current
    const r = place()
    if (!el || !r) return
    const anchor: Rect = { left: r.left, top: r.top, right: r.right, bottom: r.bottom }
    setPos(placeMenu({ x: r.left, y: r.bottom, back: null, anchor }, el.offsetWidth, el.scrollHeight, window.innerWidth || 0, window.innerHeight || 0))
    // Where it opened is where it stays; a chapter's is taller.
  }, [look.kind])
  useLayoutEffect(() => {
    const field = ref.current?.querySelector<HTMLInputElement>('input:not([type=radio])')
    field?.focus({ preventScroll: true })
    field?.select()
  }, [])
  useLayoutEffect(() => {
    if (ref.current) ref.current.inert = leaving
  }, [leaving])
  const done = useRef({ draft, onDone, over: false })
  Object.assign(done.current, { draft, onDone })
  const finish = (keep: boolean, back = true) => {
    if (done.current.over) return
    done.current.over = true
    done.current.onDone(keep ? done.current.draft : null)
    if (back) onBack()
  }
  const finishRef = useRef(finish)
  finishRef.current = finish
  useEffect(() => {
    const down = (e: MouseEvent) => !ref.current?.contains(e.target as Node) && finishRef.current(true, false)
    window.addEventListener('mousedown', down, true)
    return () => window.removeEventListener('mousedown', down, true)
  }, [])

  return createPortal(
    <div
      ref={ref}
      role="dialog"
      aria-label={tl.markEdit(look.kind)}
      aria-hidden={leaving || undefined}
      className={leaving ? 'menu context-menu mark-popover is-leaving' : 'menu context-menu mark-popover'}
      style={pos}
      // React carries the keys from a portal up to the timeline: they stay here.
      onKeyDown={(e) => {
        e.stopPropagation()
        if (e.key === 'Escape') finish(false)
        else if (e.key === 'Enter' && !e.nativeEvent.isComposing && (e.target as HTMLElement).tagName !== 'BUTTON') finish(true)
        else if (e.key === 'Tab') {
          const all = [...e.currentTarget.querySelectorAll<HTMLElement>('input:not([type=radio]), input[type=radio]:checked, button')]
          const last = all.indexOf(document.activeElement as HTMLElement) === (e.shiftKey ? 0 : all.length - 1)
          if (!last) return
          all.at(e.shiftKey ? -1 : 0)?.focus()
        } else return
        e.preventDefault()
      }}
    >
      <div className="mark-popover-head">
        <div role="radiogroup" aria-label={m.media.sorts.kind} className="settings-choices segments">
          {KINDS.map((k) => (
            <label key={k} className={look.kind === k ? 'settings-choice checked' : 'settings-choice'}>
              <input type="radio" name="mark-kind" checked={look.kind === k} onChange={() => change({ kind: k })} />
              <span>{tl.markKind[k]}</span>
            </label>
          ))}
        </div>
        <span className="mark-popover-time">{time}</span>
      </div>
      <input aria-label={tl.markName} placeholder={tl.markName} value={look.label} maxLength={120} onChange={(e) => change({ label: e.target.value })} />
      <div role="radiogroup" aria-label={tl.markColor} className="mark-colors">
        {[{ id: null, hex: null }, ...TRACK_COLORS].map((c) => {
          const name = c.id ? tl.colors[c.id] : tl.markColorNone
          return (
            <label key={c.id ?? 'none'} title={name} className={look.color === c.hex ? 'mark-color on' : 'mark-color'} style={c.hex ? ({ '--mark-color': c.hex } as React.CSSProperties) : undefined}>
              <input type="radio" name="mark-color" aria-label={name} checked={look.color === c.hex} onChange={() => change({ color: c.hex })} />
            </label>
          )
        })}
      </div>
      {/* With the name as it is being written. */}
      {look.kind === 'chapter' && <CopyChapters markers={markers.map((x) => (x.id === marker.id ? { ...x, label: look.label, kind: look.kind } : x))} fps={fps} from={0} to={end} />}
      <div className="mark-popover-actions">
        <button type="button" className="danger" onClick={onRemove}>
          {tl.markRemove}
        </button>
        <button type="button" onClick={() => finish(true)}>
          {tl.markDone}
        </button>
      </div>
    </div>,
    document.body,
  )
}

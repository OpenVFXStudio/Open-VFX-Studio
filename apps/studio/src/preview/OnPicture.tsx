// Select on the preview's picture: a press chooses what is under it, and the chosen clip, picture, title or scene has a box
// with handles to move, scale and turn it. A drag changes the item's transform as the inspector's fields do, as one edit
// when it ends; what it does until then is in inHand.ts, its maths in hands.ts. Drawn like the handles of the masks
// (cut/CutTools.tsx): light over dark. None of it is in a render or a still: those are made by the core.
import { useEffect, useLayoutEffect, useRef, useState, type PointerEvent as ReactPointerEvent } from 'react'
import type { Op } from '@ovs/project'
import { KNOB_PX, MOVED_PX, Outline, keyElsewhere, useFrame } from '../cut/CutTools'
import { useCut } from '../cut/state'
import { keyedItem } from '../graph/state'
import { t, useT } from '../i18n'
import { agentBusy, useStudio } from '../store'
import { selectIds } from '../timeline/edits'
import { holdStep } from '../timeline/held'
import { SNAP_PX } from '../timeline/usePointer'
import { useFollow } from '../track/follow'
import { useDraft } from '../words/draft'
import { captionRect } from '../words/TextOnPicture'
import { onPicture, type Pt } from '../cut/shapes'
import { aboutOf, cornersOf, extentOf, guidesOf, isIn, moveTo, nudged, placePatch, scaleTo, turnTo, type Box, type Grab, type Lie } from './hands'
import { grabOf, isPictured, lieOf, placeable, thingOf, useHand, useParts, useSizes, type Thing } from './inHand'
import type { PlayerLayer } from './player'
import { usePreviewPrefs } from './prefs'
import '../styles/onPicture.css'

type Grip = 'move' | 'scale' | 'turn'
interface Press {
  grip: Grip
  item: string
  version: number
  frame: number
  from: Pt
  grab: Grab
  /** Chosen by a press that turns out to be a click. */
  click: string | null
  to: Lie | null
}
/** How near the visible edge a handle is held, in pixels of the screen. */
const INSET_PX = 7
const CORNERS = ['nw', 'ne', 'se', 'sw'] as const
const CURSORS = ['ew-resize', 'nwse-resize', 'ns-resize', 'nesw-resize'] as const
const clamp = (n: number, lo: number, hi: number): number => (lo > hi ? (lo + hi) / 2 : Math.min(hi, Math.max(lo, n)))
const d = (p: readonly Pt[]): string => `M${p.map((q) => `${q.x} ${q.y}`).join('L')}Z`

export function OnPicture({ layers }: { layers: PlayerLayer[] }) {
  const tool = usePreviewPrefs((s) => s.tool)
  const away = useStudio((s) => s.controlEdit !== null || s.vfxPick !== null)
  const cutting = useCut((s) => s.tool !== null)
  const pointing = useFollow((s) => s.pointing !== null)
  const project = useStudio((s) => s.project !== null)
  return project && tool === 'select' && !away && !cutting && !pointing ? <Hands layers={layers} /> : null
}

function Hands({ layers }: { layers: PlayerLayer[] }) {
  const m = useT()
  const { ref, W, H, at, px, css, hold } = useFrame()
  const playhead = useStudio((s) => s.playhead)
  const playing = useStudio((s) => s.playing)
  const busy = useStudio(agentBusy)
  const chosenId = useStudio((s) => s.selection[0])
  useStudio((s) => s.sequences)
  useSizes()
  useParts()
  const drag = useHand((s) => s.drag)
  const shaping = useCut((s) => s.chosen !== null)
  const typing = useDraft((s) => s.on !== null)
  const press = useRef<Press | null>(null)

  /** What is seen of the thing with this id now. */
  const seen = (id: string): Thing | null => {
    const l = layers.find((x) => x.itemId === id && isPictured(x))
    return l && isPictured(l) ? thingOf(l, layers, playhead, W, H) : null
  }
  const found = placeable(keyedItem(useStudio.getState(), chosenId))
  const thing = found && seen(found.item.id)
  const shaped = shaping && useCut.getState().chosen?.item === found?.item.id
  // How much of the frame is in sight (zoomed in, the viewer shows a part of it), and how large a pixel of the screen is.
  const [view, setView] = useState<Box & { px: number }>({ l: -W / 2, t: -H / 2, r: W / 2, b: H / 2, px: 1 })
  useLayoutEffect(() => {
    const own = ref.current!.getBoundingClientRect()
    const area = ref.current!.closest('.preview-area')?.getBoundingClientRect() ?? own
    const k = W / (own.width || W)
    const next = {
      l: (Math.max(area.left, own.left) - own.left) * k - W / 2,
      t: (Math.max(area.top, own.top) - own.top) * k - H / 2,
      r: (Math.min(area.right, own.right) - own.left) * k - W / 2,
      b: (Math.min(area.bottom, own.bottom) - own.top) * k - H / 2,
      px: k,
    }
    if ((Object.keys(next) as (keyof typeof next)[]).some((n) => Math.abs(next[n] - view[n]) > 1e-3)) setView(next)
  })
  // Handles held at the edge of the view would stand for nothing when all of it is past that edge.
  const reach = thing && extentOf(cornersOf(thing.place, thing.box))
  const shows = thing && reach && !playing && !shaped && !typing && reach.l < view.r && reach.r > view.l && reach.t < view.b && reach.b > view.t
  const open = shows && !found.locked && !busy

  /** The front thing at a place of the frame. A scene is where its page has something. */
  const topAt = (p: Pt, e: { clientX: number; clientY: number }): string | null => {
    const stage = ref.current?.parentElement
    for (const l of [...layers].sort((a, b) => b.z - a.z)) {
      if (l.type === 'audio' || l.type === 'adjustment' || l.values.opacity <= 0) continue
      if (l.type === 'caption') {
        const r = stage && captionRect(stage, l.itemId)
        if (r && e.clientX >= r.left && e.clientX <= r.right && e.clientY >= r.top && e.clientY <= r.bottom) return l.itemId
        continue
      }
      if (l.type === 'blur') {
        const [x, y] = [p.x / W + 0.5, p.y / H + 0.5]
        if (x >= l.bounds.x && x <= l.bounds.x + l.bounds.w && y >= l.bounds.y && y <= l.bounds.y + l.bounds.h) return l.itemId
        continue
      }
      const its = thingOf(l, layers, playhead, W, H)
      if (!isIn(its.place, its.box, p)) continue
      const q = onPicture(its.place, p)!
      if (its.parts?.length && !its.parts.some((b) => q.x >= b.l && q.x <= b.r && q.y >= b.t && q.y <= b.b)) continue
      return ('linkedTo' in l && l.linkedTo) || l.itemId
    }
    return null
  }
  const choose = (id: string) => {
    const s = useStudio.getState()
    const seq = s.currentSequence ? s.sequences.get(s.currentSequence) : undefined
    if (seq && s.selection[0] !== id) s.setSelection(selectIds(seq, [id], s.linking))
  }

  const letGo = () => {
    press.current = null
    if (useHand.getState().drag) useHand.setState({ drag: null })
  }
  const now = useRef({ letGo, open, playhead })
  now.current = { letGo, open: !!open, playhead }
  // Another frame, an agent at work, or the preview going away ends a drag as Escape does.
  useEffect(() => now.current.letGo, [playhead, busy, playing])

  const down = (e: ReactPointerEvent, grip: Grip = 'move') => {
    if (e.button !== 0) return
    const p = at(e)
    if (grip !== 'move') e.stopPropagation()
    const top = grip === 'move' ? topAt(p, e) : null
    const onIt = grip !== 'move' || (shows && isIn(thing.place, thing.box, p))
    const id = onIt ? found!.item.id : top
    useHand.setState({ inHand: id !== null })
    if (id === null) return useStudio.getState().setSelection([])
    if (!onIt) choose(id)
    // While it plays, or over a mask that is being changed, a press only chooses.
    const f = onIt ? found! : placeable(keyedItem(useStudio.getState(), id))
    const its = f && seen(f.item.id)
    if (!f || !its || playing || shaped) return onIt && top ? choose(top) : undefined
    const base = lieOf(f.item, playhead).lie
    press.current = { grip, item: f.item.id, version: f.item.version, frame: playhead, from: p, grab: grabOf(its, base, grip === 'move' ? 'middle' : aboutOf(f.item.transform, grip === 'turn' ? 'rotation' : 'scale'), W, H), click: onIt && grip === 'move' ? top : null, to: null }
    hold(e)
  }
  const move = (e: ReactPointerEvent) => {
    const h = press.current
    if (!h) return
    const p = at(e)
    if (!h.to) {
      if (Math.hypot(p.x - h.from.x, p.y - h.from.y) < MOVED_PX * px()) return
      const s = useStudio.getState()
      const f = placeable(keyedItem(s, h.item))
      if (!f || f.locked || s.refusedNow()) {
        press.current = null
        if (f?.locked) s.showToast(t().cut.locked)
        return
      }
    }
    // Alt holds snapping off, as in the timeline.
    const within = e.altKey || !useStudio.getState().snapping ? 0 : SNAP_PX * px()
    const to = h.grip === 'move' ? moveTo(h.grab, h.from, p, { within, axis: e.shiftKey }) : h.grip === 'scale' ? scaleTo(h.grab, h.from, p, { within }) : turnTo(h.grab, h.from, p, h.to?.rotation ?? h.grab.base.rotation, { within, steps: e.shiftKey })
    h.to = to
    const guides = within === 0 || h.grip === 'turn' ? { x: [], y: [] } : guidesOf(h.grab, to, h.grip === 'move')
    useHand.setState({ drag: { item: h.item, base: h.grab.base, to, guides } })
  }
  const up = () => {
    const h = press.current
    if (h && !h.to && h.click) choose(h.click)
    if (h?.to) {
      const op = placeOp(h.item, h.frame, h.grab.base, h.to, h.version)
      if (op) void useStudio.getState().applyLocal([op])
    }
    letGo()
  }

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const stop = () => (e.preventDefault(), e.stopPropagation())
      if (press.current && e.key === 'Escape') {
        now.current.letGo()
        return stop()
      }
      if (!useHand.getState().inHand || !e.key.startsWith('Arrow') || e.ctrlKey || e.metaKey || e.altKey || keyElsewhere(e)) return
      if (!now.current.open) return
      stop()
      if (press.current) return
      const s = useStudio.getState()
      const f = placeable(keyedItem(s))
      if (!f) return
      const base = lieOf(f.item, now.current.playhead).lie
      const op = placeOp(f.item.id, now.current.playhead, base, nudged(base, e.key, e.shiftKey)!, f.item.version)
      if (op) holdStep('place', [op])
    }
    // A press anywhere else gives the arrow keys back to the playhead.
    const onDown = (e: PointerEvent) => {
      if (!(e.target instanceof Node && ref.current?.contains(e.target))) useHand.setState({ inHand: false })
    }
    window.addEventListener('keydown', onKey, true)
    window.addEventListener('pointerdown', onDown, true)
    return () => {
      window.removeEventListener('keydown', onKey, true)
      window.removeEventListener('pointerdown', onDown, true)
      useHand.setState({ drag: null, inHand: false })
    }
  }, [])

  const pad = INSET_PX * view.px
  const inSight = (p: Pt): Pt => ({ x: clamp(p.x, view.l + pad, view.r - pad), y: clamp(p.y, view.t + pad, view.b - pad) })
  const corners = shows ? cornersOf(thing.place, thing.box) : []
  // An upright box that goes past what is in sight is drawn along its edge, so its line is seen.
  const upright = shows && Math.abs(((thing.place.rotation % 90) + 90) % 90) < 1e-6
  const line = upright ? corners.map((p) => ({ x: clamp(p.x, view.l + view.px, view.r - view.px), y: clamp(p.y, view.t + view.px, view.b - view.px) })) : corners
  return (
    <div ref={ref} data-testid="on-picture" className="on-picture" onPointerDown={down} onPointerMove={move} onPointerUp={up} onPointerCancel={letGo}>
      {drag && (drag.guides.x.length > 0 || drag.guides.y.length > 0) && (
        <div data-testid="place-guides" className="place-guides">
          <Outline W={W} H={H} d={[...drag.guides.x.map((x) => `M${clamp(x, view.l + view.px, view.r - view.px)} ${-H / 2}V${H / 2}`), ...drag.guides.y.map((y) => `M${-W / 2} ${clamp(y, view.t + view.px, view.b - view.px)}H${W / 2}`)].join('')} />
        </div>
      )}
      {shows && <Outline W={W} H={H} d={d(line)} />}
      {open && (
        <svg className="cut-line cut-grab" viewBox={`${-W / 2} ${-H / 2} ${W} ${H}`} preserveAspectRatio="none" aria-hidden="true">
          <path data-testid="place-body" d={d(corners)} />
        </svg>
      )}
      {open && corners.map((p, i) => <span key={CORNERS[i]} data-testid={`place-${CORNERS[i]}`} className="cut-corner" style={{ ...css(inSight(p)), cursor: cursorOf(corners, i) }} onPointerDown={(e) => down(e, 'scale')} />)}
      {open && <span data-testid="place-turn" className="cut-turn" title={m.properties.rotation} style={css(knobOf(corners, { l: view.l + pad, t: view.t + pad, r: view.r - pad, b: view.b - pad }, KNOB_PX * view.px))} onPointerDown={(e) => down(e, 'turn')} />}
    </div>
  )
}

/** The edit that puts an item at `to`; null when it is there, or was changed or taken away meanwhile. */
function placeOp(id: string, frame: number, base: Lie, to: Lie, version: number): Op | null {
  const f = placeable(keyedItem(useStudio.getState(), id))
  if (!f || f.item.version !== version) return null
  const patch = placePatch(f.item.transform, lieOf(f.item, frame).f, base, to)
  return patch && { op: 'setItem', sequence: f.seq.id, item: id, patch: { transform: patch }, expect: version }
}

const between = (a: Pt, b: Pt): Pt => ({ x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 })
/** The arrow over a corner points the way it goes, turned or not. */
function cursorOf(corners: readonly Pt[], i: number): string {
  const mid = between(corners[0]!, corners[2]!)
  const deg = (Math.atan2(corners[i]!.y - mid.y, corners[i]!.x - mid.x) * 180) / Math.PI
  return CURSORS[((Math.round(deg / 45) % 4) + 4) % 4]!
}
/** Where the turning handle is: above the box; below it when that is out of sight; else inside it, under its top. */
export function knobOf(corners: readonly Pt[], view: Box, off: number): Pt {
  const top = between(corners[0]!, corners[1]!)
  const bottom = between(corners[3]!, corners[2]!)
  const [x, y] = [top.x - bottom.x, top.y - bottom.y]
  const n = Math.hypot(x, y) || 1
  const from = (p: Pt, by: number): Pt => ({ x: p.x + (x / n) * by, y: p.y + (y / n) * by })
  const sees = (p: Pt) => p.x >= view.l && p.x <= view.r && p.y >= view.t && p.y <= view.b
  const spots = [from(top, off), from(bottom, -off), from(top, -off)]
  const at = spots.find(sees) ?? spots[2]!
  return { x: clamp(at.x, view.l, view.r), y: clamp(at.y, view.t + off, view.b) }
}

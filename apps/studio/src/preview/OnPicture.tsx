// Select on the preview's picture: a press chooses what is under it, and the chosen clip, picture, title or scene has a box
// with handles to move, scale and turn it; several chosen have one box round them all and go as one. A drag changes the item's transform as the inspector's fields do, as one edit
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
import { trackCalled } from '../timeline/rows'
import { SNAP_PX } from '../timeline/usePointer'
import { useFollow } from '../track/follow'
import { useDraft } from '../words/draft'
import { captionRect } from '../words/TextOnPicture'
import { onPicture, type Pt } from '../cut/shapes'
import { aboutOf, cornersOf, cornersOfAll, extentOf, goneWith, guidesOf, guidesOfAll, isIn, moveAll, moveTo, nudged, placePatch, roundAll, scaleAll, scaleTo, turnAll, turnTo, type Box, type Grab, type Lie } from './hands'
import { grabOf, isPictured, lieOf, placeable, placeables, thingOf, useHand, useParts, useSizes, type HandDrag, type Thing } from './inHand'
import type { PlayerLayer } from './player'
import { usePreviewPrefs } from './prefs'
import '../styles/onPicture.css'

type Grip = 'move' | 'scale' | 'turn'
interface Press {
  grip: Grip
  /** What goes with the pointer, and the locked ones chosen with them, which stay. */
  held: { item: string; version: number; grab: Grab }[]
  stay: string[]
  frame: number
  from: Pt
  /** What a press that turns out to be a click does. */
  click: (() => void) | null
  /** How far it was turned by now. */
  turned: number
  to: HandDrag['items'] | null
}
type Chosen = NonNullable<ReturnType<typeof placeable>> & { thing: Thing }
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
  useStudio((s) => s.selection)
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
  /** The chosen things that are seen now. The box is round those that can be changed. */
  const chosenNow = (): Chosen[] =>
    placeables(useStudio.getState(), layers).flatMap((f) => {
      const thing = seen(f.item.id)
      return thing ? [{ ...f, thing }] : []
    })
  const all = chosenNow()
  const free = all.filter((f) => !f.locked)
  const stay = all.filter((f) => f.locked)
  const shapedItem = shaping ? useCut.getState().chosen?.item : undefined
  const shaped = all.some((f) => f.item.id === shapedItem)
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
  const sees = (p: readonly Pt[]): boolean => {
    const e = extentOf(p)
    return e.l < view.r && e.r > view.l && e.t < view.b && e.b > view.t
  }
  const quiet = !playing && !shaped && !typing
  const [first] = free
  const round = !first ? null : free.length === 1 ? cornersOf(first.thing.place, first.thing.box) : (drag?.box ?? cornersOfAll(free.map((f) => grabOf(f.thing, lieOf(f.item, playhead).lie, 'middle', W, H))))
  const corners = quiet && round && sees(round) ? round : null
  const open = corners !== null && !busy
  // Those the box is not round: the locked ones, and each one in a box of several.
  const apart = quiet ? [...stay, ...(free.length > 1 ? free : [])].map((f) => ({ id: f.item.id, at: cornersOf(f.thing.place, f.thing.box) })).filter((o) => sees(o.at)) : []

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
  /** `more`: with those chosen before, as in the timeline; one of them is taken out. */
  const choose = (id: string, more = false) => {
    const s = useStudio.getState()
    const seq = s.currentSequence ? s.sequences.get(s.currentSequence) : undefined
    if (!seq) return
    const own = selectIds(seq, [id], s.linking)
    const rest = s.selection.filter((x) => !own.includes(x) && placeable(keyedItem(s, x))?.item.id !== id)
    if (more) s.setSelection(isChosen(id) ? rest : [...own, ...rest])
    else if (rest.length || own.some((x) => !s.selection.includes(x))) s.setSelection(own)
  }
  const isChosen = (id: string): boolean => {
    const s = useStudio.getState()
    return s.selection.some((x) => x === id || placeable(keyedItem(s, x))?.item.id === id)
  }
  /** Within the box, or on a locked one beside it. */
  const inBox = (p: Pt): boolean => {
    if (stay.some((f) => isIn(f.thing.place, f.thing.box, p))) return true
    if (free.length === 1) return isIn(first!.thing.place, first!.thing.box, p)
    const e = free.length ? roundAll(free.map((f) => f.thing)) : null
    return e !== null && p.x >= e.l && p.x <= e.r && p.y >= e.t && p.y <= e.b
  }

  const letGo = () => {
    press.current = null
    if (useHand.getState().drag) useHand.setState({ drag: null })
  }
  const now = useRef({ letGo, open, playhead, free, stay })
  now.current = { letGo, open, playhead, free, stay }
  // Another frame, an agent at work, or the preview going away ends a drag as Escape does.
  useEffect(() => now.current.letGo, [playhead, busy, playing])

  const down = (e: ReactPointerEvent, grip: Grip = 'move') => {
    if (e.button !== 0) return
    const p = at(e)
    if (grip !== 'move') e.stopPropagation()
    const more = grip === 'move' && (e.shiftKey || e.ctrlKey || e.metaKey)
    const top = grip === 'move' ? topAt(p, e) : null
    const onIt = grip !== 'move' || (quiet && inBox(p))
    if (!onIt && top === null) {
      if (more) return
      useHand.setState({ inHand: false })
      return useStudio.getState().setSelection([])
    }
    useHand.setState({ inHand: true })
    // One that is chosen already is only taken out by a click: a drag moves it with the others.
    const out = more && top !== null && isChosen(top)
    if (!onIt && !out) choose(top!, more)
    const click = (onIt || out) && grip === 'move' && top ? () => choose(top, more) : null
    // While it plays, or over a mask that is being changed, a press only chooses.
    const them = chosenNow()
    if (!them.length || playing || them.some((f) => f.item.id === shapedItem)) return click?.()
    const goes = them.filter((f) => !f.locked)
    const about = (f: Chosen): Grab['about'] => (grip === 'move' || goes.length > 1 ? 'middle' : aboutOf(f.item.transform, grip === 'turn' ? 'rotation' : 'scale'))
    press.current = {
      grip,
      held: goes.map((f) => ({ item: f.item.id, version: f.item.version, grab: grabOf(f.thing, lieOf(f.item, playhead).lie, about(f), W, H) })),
      stay: them.filter((f) => f.locked).map((f) => f.item.id),
      frame: playhead,
      from: p,
      click,
      turned: grip === 'turn' && goes.length === 1 ? lieOf(goes[0]!.item, playhead).lie.rotation : 0,
      to: null,
    }
    hold(e)
  }
  const move = (e: ReactPointerEvent) => {
    const h = press.current
    if (!h) return
    const p = at(e)
    if (!h.to) {
      if (Math.hypot(p.x - h.from.x, p.y - h.from.y) < MOVED_PX * px()) return
      const s = useStudio.getState()
      if (!h.held.length || s.refusedNow()) {
        press.current = null
        if (!h.held.length) s.showToast(t().cut.locked)
        return
      }
    }
    // Alt holds snapping off, as in the timeline.
    const within = e.altKey || !useStudio.getState().snapping ? 0 : SNAP_PX * px()
    const how = { within, axis: e.shiftKey, steps: e.shiftKey }
    const lines = within > 0 && h.grip !== 'turn'
    const none = { x: [], y: [] }
    if (h.held.length === 1) {
      const { item, grab } = h.held[0]!
      const to = h.grip === 'move' ? moveTo(grab, h.from, p, how) : h.grip === 'scale' ? scaleTo(grab, h.from, p, how) : turnTo(grab, h.from, p, h.turned, how)
      h.turned = to.rotation
      h.to = [{ item, base: grab.base, to }]
      return useHand.setState({ drag: { items: h.to, guides: lines ? guidesOf(grab, to, h.grip === 'move') : none } })
    }
    const grabs = h.held.map((x) => x.grab)
    const c = h.grip === 'move' ? moveAll(grabs, h.from, p, how) : h.grip === 'scale' ? scaleAll(grabs, h.from, p, how) : turnAll(grabs, h.from, p, h.turned, how)
    h.turned = c.deg
    h.to = h.held.map(({ item, grab }) => ({ item, base: grab.base, to: goneWith(grab, c) }))
    useHand.setState({ drag: { items: h.to, guides: lines ? guidesOfAll(grabs, c, h.grip === 'move') : none, box: cornersOfAll(grabs, c) } })
  }
  const up = () => {
    const h = press.current
    if (h && !h.to) h.click?.()
    if (h?.to) {
      const ops = h.to.flatMap((x, i) => placeOp(x.item, h.frame, x.base, x.to, h.held[i]!.version) ?? [])
      if (ops.length) void useStudio.getState().applyLocal(ops)
      sayStayed(h.stay)
    }
    letGo()
  }

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const stop = () => (e.preventDefault(), e.stopPropagation())
      if (press.current && e.key === 'Escape' && !e.defaultPrevented) {
        now.current.letGo()
        return stop()
      }
      if (!useHand.getState().inHand || !e.key.startsWith('Arrow') || e.ctrlKey || e.metaKey || e.altKey || keyElsewhere(e)) return
      if (!now.current.open) return
      stop()
      if (press.current) return
      const { free, stay, playhead: at } = now.current
      const s = useStudio.getState()
      const ops = free.flatMap((f) => {
        const item = placeable(keyedItem(s, f.item.id))?.item
        const base = item && lieOf(item, at).lie
        return (base && placeOp(item.id, at, base, nudged(base, e.key, e.shiftKey)!, item.version)) ?? []
      })
      if (ops.length) holdStep('place', ops)
      if (!e.repeat) sayStayed(stay.map((f) => f.item.id))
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
  // An upright box that goes past what is in sight is drawn along its edge, so its line is seen.
  const line = (at: readonly Pt[]): string => d(isUpright(at) ? at.map((p) => ({ x: clamp(p.x, view.l + view.px, view.r - view.px), y: clamp(p.y, view.t + view.px, view.b - view.px) })) : at)
  return (
    <div ref={ref} data-testid="on-picture" className="on-picture" onPointerDown={down} onPointerMove={move} onPointerUp={up} onPointerCancel={letGo}>
      {drag && (drag.guides.x.length > 0 || drag.guides.y.length > 0) && (
        <div data-testid="place-guides" className="place-guides">
          <Outline W={W} H={H} d={[...drag.guides.x.map((x) => `M${clamp(x, view.l + view.px, view.r - view.px)} ${-H / 2}V${H / 2}`), ...drag.guides.y.map((y) => `M${-W / 2} ${clamp(y, view.t + view.px, view.b - view.px)}H${W / 2}`)].join('')} />
        </div>
      )}
      {apart.length > 0 && (
        <div data-testid="place-each" className="place-each">
          {apart.map((o) => (
            <Outline key={o.id} W={W} H={H} d={line(o.at)} />
          ))}
        </div>
      )}
      {corners && <Outline W={W} H={H} d={line(corners)} />}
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

/** What is on a locked track did not go along: said as the timeline says it. */
function sayStayed(ids: readonly string[]): void {
  const s = useStudio.getState()
  const tracks = (s.currentSequence ? s.sequences.get(s.currentSequence) : undefined)?.tracks ?? []
  const i = tracks.findIndex((x) => x.items.some((it) => it.id === ids[0]))
  if (i >= 0) s.showToast(t().timeline.leftLocked(trackCalled(tracks, i)))
}

/** Whether the first side of a box lies along the frame's. */
const isUpright = ([a, b]: readonly Pt[]): boolean => Math.abs(a!.x - b!.x) < 1e-3 || Math.abs(a!.y - b!.y) < 1e-3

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

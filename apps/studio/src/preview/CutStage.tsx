// The preview's transitions: the two sides of each one on screen, put together as `cutLook` says, the way the render
// puts them together (ovs-render compose/transition.rs).
//
// The two sides must be mixed with each other before what lies below shows through, so they need a parent of their own;
// but a scene's page reloads and a video starts over when React moves it to another parent. So every layer is drawn into
// an element of its own (`Placed`) that this file keeps, and moves with `moveBefore`, which keeps pages and playing
// media as they are: into a side of a transition while it plays, back to the stage after it.
import { createContext, useContext, useLayoutEffect, useRef, useState, type CSSProperties, type ReactNode, type RefObject } from 'react'
import { createPortal } from 'react-dom'
import { cutLook, cutProgress, cutStep, type CutLook } from '@ovs/project/cuts'
import type { Blend } from '@ovs/project'
import type { PlayerLayer } from './player'
import { Trail } from './trail'
import '../styles/cuts.css'

/** A transition on screen: its place in the stack, how it is laid over what is below, how its sides are put
 *  together now, and how adjustment clips above move the whole of it. */
export type CutGroup = { key: string; z: number; blend: Blend; look: CutLook; moved?: { x: number; y: number; scale: number } }
export type Side = 'from' | 'to'

/** The transitions among the layers on screen at `frame`, and the side each of their layers is. Two sides that blend
 *  with the picture below in different ways go on one after the other, each with nothing for its other side. */
export function cutGroups(layers: readonly PlayerLayer[], frame: number): { groups: CutGroup[]; sideOf: Map<PlayerLayer, { group: string; side: Side }> } {
  const groups = new Map<string, CutGroup>()
  const sideOf = new Map<PlayerLayer, { group: string; side: Side }>()
  for (const l of layers) {
    if (!l.cut) continue
    const blend = l.cut.blend ?? 'normal'
    const pair = `${l.cut.id}@${l.cut.start}`
    const alone = layers.some((o) => o !== l && o.cut?.id === l.cut!.id && o.cut.start === l.cut!.start && (o.cut.blend ?? 'normal') !== blend)
    const key = alone ? `${pair}:${l.cut.side}` : pair
    const was = groups.get(key)
    if (was) was.z = Math.min(was.z, l.z)
    else groups.set(key, { key, z: l.z, blend, look: cutLook(l.cut.kind, l.cut.settings, cutProgress(l.cut, frame), cutStep(l.cut)), ...(l.cut.moved ? { moved: l.cut.moved } : {}) })
    sideOf.set(l, { group: key, side: l.cut.side })
  }
  return { groups: [...groups.values()], sideOf }
}

const TO: Record<string, string> = { right: 'to right', left: 'to left', up: 'to top', down: 'to bottom', 'up-left': 'to top left', 'up-right': 'to top right', 'down-left': 'to bottom left', 'down-right': 'to bottom right' }
const pct = (n: number): string => `${Math.round(n * 1e6) / 1e4}%`

/** How far a side is pushed, in shares of the frame. */
export function sideShift(look: CutLook, side: Side): { x: number; y: number } {
  if (look.how !== 'strip') return { x: 0, y: 0 }
  const along = (side === 'from' ? look.shift : look.shift - 1) * (look.direction === 'left' || look.direction === 'up' ? -1 : 1)
  return look.direction === 'left' || look.direction === 'right' ? { x: along, y: 0 } : { x: 0, y: along }
}

/** How one side is shown: its share, where it is moved to, what of it is uncovered. */
export function sideStyle(look: CutLook, side: Side): CSSProperties {
  switch (look.how) {
    // A transition page has drawn both: the second lies over the first by its own transparency.
    case 'over':
      return side === 'to' ? { mixBlendMode: 'normal' } : {}
    case 'mix':
      return { opacity: side === 'from' ? 1 - look.mix : look.mix }
    case 'strip': {
      const by = sideShift(look, side)
      return { transform: look.direction === 'left' || look.direction === 'right' ? `translateX(${pct(by.x)})` : `translateY(${pct(by.y)})` }
    }
    case 'wipe': {
      const [whole, none] = side === 'to' ? ['#000', 'transparent'] : ['transparent', '#000']
      return { maskImage: `linear-gradient(${TO[look.direction] ?? 'to right'}, ${whole} ${pct(look.edge - look.soft)}, ${none} ${pct(look.edge)})` }
    }
  }
}

/** The filter over both sides together: a whip's blur along its way, or the colour a dip goes through (over what the
 *  pictures cover, keeping their transparency). */
function Fx({ id, look, stageW, stageH }: { id: string; look: CutLook; stageW: number; stageH: number }) {
  if (look.how === 'strip' && look.blur > 0) {
    const across = look.direction === 'left' || look.direction === 'right'
    return (
      <filter id={id} x="-100%" y="-100%" width="300%" height="300%" colorInterpolationFilters="sRGB">
        <feGaussianBlur stdDeviation={across ? `${look.blur * stageW} 0` : `0 ${look.blur * stageH}`} />
      </filter>
    )
  }
  if (look.how === 'mix' && look.wash) {
    const { color, amount } = look.wash
    const row = (i: number): string => {
      const c = parseInt(color.slice(1 + 2 * i, 3 + 2 * i), 16) / 255
      return [0, 1, 2].map((k) => (k === i ? 1 - amount : 0)).join(' ') + ` 0 ${amount * c}`
    }
    return (
      <filter id={id} x="0" y="0" width="100%" height="100%" colorInterpolationFilters="sRGB">
        <feColorMatrix type="matrix" values={`${row(0)} ${row(1)} ${row(2)} 0 0 0 1 0`} />
      </filter>
    )
  }
  return null
}

const BLEND: Record<Blend, CSSProperties['mixBlendMode']> = { normal: 'normal', add: 'plus-lighter', screen: 'screen', multiply: 'multiply' }

type Stage = { root: RefObject<HTMLDivElement | null>; sides: { current: Map<string, HTMLDivElement> }; slots: Map<string, number> }
const StageContext = createContext<Stage | null>(null)

/**
 * Where the layers are drawn. The transitions' elements are kept once made (as many as were ever on screen at once): one
 * that went while layers were still in it would take them along.
 */
export function CutStage({ groups, stageW, stageH, children }: { groups: CutGroup[]; stageW: number; stageH: number; children: ReactNode }) {
  const root = useRef<HTMLDivElement>(null)
  const sides = useRef(new Map<string, HTMLDivElement>())
  const [slots] = useState(() => new Map<string, number>())
  const made = useRef(0)
  for (const key of [...slots.keys()]) if (!groups.some((g) => g.key === key)) slots.delete(key)
  for (const g of groups) {
    if (slots.has(g.key)) continue
    let n = 0
    while ([...slots.values()].includes(n)) n++
    slots.set(g.key, n)
    made.current = Math.max(made.current, n + 1)
  }
  const trailOf = (look: CutLook | undefined, name: Side): number => (look?.how === 'mix' && look.trail && (name === 'from' ? 1 - look.mix : look.mix) > 0 ? look.trail[name] : 1)
  const side = (slot: number, name: Side, look: CutLook | undefined) => (
    <div
      className="cut-side"
      data-side={name}
      style={look ? { ...sideStyle(look, name), ...(trailOf(look, name) > 1 ? { filter: `url(#ovs-cut-${slot}-${name})` } : {}) } : undefined}
      ref={(el) => {
        if (el) sides.current.set(`${slot}:${name}`, el)
      }}
    />
  )
  return (
    <>
      {Array.from({ length: made.current }, (_, n) => {
        const g = groups.find((x) => slots.get(x.key) === n)
        const id = `ovs-cut-${n}`
        const filtered = g && ((g.look.how === 'strip' && g.look.blur > 0) || (g.look.how === 'mix' && g.look.wash))
        return (
          <div key={n} className="cut-group" data-cut={g?.key} hidden={!g} style={g ? { zIndex: g.z, mixBlendMode: BLEND[g.blend], ...(g.moved ? { transform: `translate(${pct(g.moved.x)}, ${pct(g.moved.y)}) scale(${g.moved.scale})` } : {}) } : undefined}>
            <svg width="0" height="0" aria-hidden="true">
              {g && <Fx id={id} look={g.look} stageW={stageW} stageH={stageH} />}
              {(['from', 'to'] as const).map((name) => trailOf(g?.look, name) > 1 && <Trail key={name} id={`${id}-${name}`} trail={trailOf(g!.look, name)} w={stageW} h={stageH} />)}
            </svg>
            <div className="cut-mix" style={filtered ? { filter: `url(#${id})` } : undefined}>
              {side(n, 'from', g?.look)}
              {side(n, 'to', g?.look)}
            </div>
          </div>
        )
      })}
      <div ref={root} className="cut-root" />
      <StageContext.Provider value={{ root, sides, slots }}>{children}</StageContext.Provider>
    </>
  )
}

/** Moves an element that is on the page without its pages reloading or its media stopping. */
function move(el: HTMLElement, parent: HTMLElement): void {
  const to = parent as HTMLElement & { moveBefore?: (node: Node, before: Node | null) => void }
  if (el.isConnected && parent.isConnected && to.moveBefore) to.moveBefore(el, null)
  else parent.appendChild(el)
}

/** One layer, in an element of its own: on the stage, or in a side of a transition. */
export function Placed({ at, children }: { at?: { group: string; side: Side }; children: ReactNode }) {
  const stage = useContext(StageContext)!
  const [host] = useState(() => {
    const el = document.createElement('div')
    el.className = 'cut-host'
    return el
  })
  useLayoutEffect(() => {
    const slot = at ? stage.slots.get(at.group) : undefined
    const parent = slot !== undefined ? stage.sides.current.get(`${slot}:${at!.side}`) : stage.root.current
    if (parent && host.parentNode !== parent) move(host, parent)
  })
  useLayoutEffect(() => () => host.remove(), [host])
  return createPortal(children, host)
}

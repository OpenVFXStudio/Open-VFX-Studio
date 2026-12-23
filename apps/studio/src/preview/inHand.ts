// What is held on the preview's picture: the drag under way, and what the handles must know of the things on it that only
// the page knows (how large a file's picture is as it loaded, where a scene's page has something). The drag is no edit
// until it ends: the preview and the inspector's numbers show it, the project gets it as one.
import { useEffect, type RefObject } from 'react'
import { create } from 'zustand'
import { cutLook, cutProgress, cutScale, cutStep } from '@ovs/project/cuts'
import { valueAt } from '@ovs/project/keys'
import { itemKeyFrame } from '@ovs/project/resolve'
import type { FrameValues } from '@ovs/project/values'
import { keyedItem, type Found } from '../graph/state'
import type { KeyedItem } from '../graph/values'
import { useStudio } from '../store'
import { moves } from './adjust'
import { sideShift } from './CutStage'
import { carriedTo, seenBox, stagePlace, type Box, type Grab, type Guides, type Lie, type Place, type Pt, type Rect } from './hands'
import { shownPicture, type Picture, type PlayerLayer } from './player'
import { fitted } from './shapes'

export interface HandDrag {
  /** Each thing in hand: where it was and where it is. */
  items: { item: string; base: Lie; to: Lie }[]
  guides: Guides
  /** The corners of the box round several, which turns with them. */
  box?: Pt[]
}
interface Hand {
  drag: HandDrag | null
  /** The last press was on a thing in the picture: the arrow keys move it, not the playhead. */
  inHand: boolean
}
export const useHand = create<Hand>(() => ({ drag: null, inHand: false }))

/** How large each item's file is as it loaded: a phone video is upright here and not in the project. */
export const useSizes = create<Record<string, Picture>>(() => ({}))
export function noteSize(item: string, size: Picture | null): void {
  const was = useSizes.getState()[item]
  if (size && (was?.w !== size.w || was.h !== size.h)) useSizes.setState({ [item]: size })
}

/** Where each scene's page has something, in the page's pixels (project pixels). */
export const useParts = create<Record<string, readonly Rect[]>>(() => ({}))
/** Asks a scene's page for that whenever it stands on a frame while nothing plays (core: routes/scene_page.rs). */
export function usePartsOf(frame: RefObject<HTMLIFrameElement | null>, item: string): void {
  useEffect(() => {
    const ask = () => {
      if (!useStudio.getState().playing) frame.current?.contentWindow?.postMessage({ type: 'ovs:parts', id: item }, '*')
    }
    const hear = (e: MessageEvent) => {
      const d = e.data as { type?: string; parts?: Rect[] } | null
      if (!d || !frame.current || e.source !== frame.current.contentWindow) return
      if (d.type === 'ovs:seeked') ask()
      else if (d.type === 'ovs:parts' && Array.isArray(d.parts)) useParts.setState({ [item]: d.parts })
    }
    const off = useStudio.subscribe((s, was) => {
      if (was.playing && !s.playing) ask()
    })
    window.addEventListener('message', hear)
    return () => {
      off()
      window.removeEventListener('message', hear)
    }
  }, [frame, item])
}

/** How far a layer goes on its frame for one pixel of its item: a zoom transition, the adjustment clips above it. */
function carries(l: PlayerLayer, layers: readonly PlayerLayer[], frame: number): number {
  if (l.cut) return cutScale(l.cut, frame)
  let c = 1
  for (const a of layers.slice(layers.indexOf(l) + 1)) if (a.type === 'adjustment' && moves(a)) c *= a.values.scale
  return c
}

/** The layers with the drag's items (and their Subject-on-top copies) where the hand has them. */
export function withHand(layers: PlayerLayer[], drag: HandDrag | null, frame: number): PlayerLayer[] {
  if (!drag) return layers
  return layers.map((l) => {
    if (l.type === 'audio') return l
    const its = drag.items.find((x) => l.itemId === x.item || ('linkedTo' in l && l.linkedTo === x.item))
    return its ? { ...l, values: carriedTo<FrameValues>(l.values, its.base, its.to, carries(l, layers, frame)) } : l
  })
}

/** Something on the picture: where it lies, and the part of it that is seen. */
export interface Thing {
  place: Place
  box: Box
  c: number
  /** A scene's: where on its picture its page has something (from its middle). */
  parts?: Box[]
}
export type Pictured = Extract<PlayerLayer, { type: 'video' | 'image' | 'scene' }>
export const isPictured = (l: PlayerLayer): l is Pictured => l.type === 'video' || l.type === 'image' || l.type === 'scene'

export function thingOf(l: Pictured, layers: readonly PlayerLayer[], frame: number, W: number, H: number): Thing {
  let place: Place = l.values
  let c = carries(l, layers, frame)
  if (l.cut) {
    // Its side of the transition is pushed, then an adjustment clip above moves both sides as one picture.
    const by = sideShift(cutLook(l.cut.kind, l.cut.settings, cutProgress(l.cut, frame), cutStep(l.cut)), l.cut.side)
    const s = l.cut.moved?.scale ?? 1
    place = stagePlace(place, { x: (by.x * s + (l.cut.moved?.x ?? 0)) * W, y: (by.y * s + (l.cut.moved?.y ?? 0)) * H, s })
    c *= s
  }
  if (l.type !== 'scene') return { place, c, box: seenBox(fitted(shownPicture(l.picture, useSizes.getState()[l.itemId] ?? null), W, H), l.values) }
  const parts = (useParts.getState()[l.itemId] ?? []).map((r): Rect => ({ ...r, x: l.flipX ? W - r.x - r.w : r.x, y: l.flipY ? H - r.y - r.h : r.y }))
  return { place, c, box: seenBox({ w: W, h: H }, l.values, parts), parts: parts.map((r) => ({ l: r.x - W / 2, t: r.y - H / 2, r: r.x + r.w - W / 2, b: r.y + r.h - H / 2 })) }
}

export type Placeable = Exclude<KeyedItem, { type: 'adjustment' }>
/** The item whose transform a drag of `f` changes: a Subject-on-top copy follows its original. Null: it has none. */
export function placeable(f: Found | null): (Found & { item: Placeable }) | null {
  if (!f || f.item.type === 'adjustment' || f.asset?.kind === 'audio') return null
  const of = f.item.type === 'clip' ? f.item.linkedTo : undefined
  if (of === undefined || of === f.item.id) return { ...f, item: f.item }
  for (const track of f.seq.tracks) {
    const item = track.items.find((i) => i.id === of)
    if (item?.type === 'clip') return { ...f, item, locked: f.locked || track.locked === true }
  }
  return { ...f, item: f.item }
}

/** Those of the chosen items that are on screen, each once, in the order they were chosen. */
export function placeables(s: Parameters<typeof keyedItem>[0], layers: readonly PlayerLayer[]): NonNullable<ReturnType<typeof placeable>>[] {
  const on = new Set(layers.map((l) => l.itemId))
  const all = s.selection.flatMap((id) => (on.has(id) ? (placeable(keyedItem(s, id)) ?? []) : []))
  return all.filter((f, i) => all.findIndex((o) => o.item.id === f.item.id) === i)
}

/** What an item's own transform says at a frame, its key time there. */
export function lieOf(item: Placeable, frame: number): { f: number; lie: Lie } {
  const f = itemKeyFrame(item, frame - item.start)
  const t = item.transform
  return { f, lie: { x: valueAt(t.x ?? 0, f), y: valueAt(t.y ?? 0, f), scale: valueAt(t.scale ?? 1, f), rotation: valueAt(t.rotation ?? 0, f) } }
}

export const grabOf = (thing: Thing, base: Lie, about: Grab['about'], W: number, H: number): Grab => ({ place: thing.place, box: thing.box, c: thing.c, base, about, W, H })

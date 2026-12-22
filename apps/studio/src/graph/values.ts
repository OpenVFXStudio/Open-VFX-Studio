// The numbers of a clip or scene that can carry keys, as the keyframe graph, the timeline's diamonds and copy/paste of
// keys all see them: one flat list with a stable id each, what they may be, how they are shown, and how their key times
// lie on the timeline. `changeOps` writes changed ones back as one edit.
import { isKeyed, isPageEffect, isReverse, type AdjustmentItem, type ClipItem, type Item, type Keyed, type Op, type SceneItem, type Sequence } from '@ovs/project'
import { CHANNELS, WHEELS } from '@ovs/project/grade'
import { itemKeyFrame, itemTimelineFrame, speedKeyFrame, speedTimelineFrame } from '@ovs/project/resolve'
import { NEUTRAL } from '@ovs/project/values'
import type { SettingSpec } from '@ovs/scene/effect-protocol'
import { shapeName, type ShapeNumber } from '../cut/shapes'
import type { Messages } from '../i18n'
import { speedOps } from '../panels/SpeedSection'

export type KeyedItem = ClipItem | SceneItem | AdjustmentItem
export type Unit = 'px' | 'percent' | 'degrees' | 'db' | 'none'

/** One value of an item. Numbers are as stored; shown = stored × `factor`. */
export interface Line {
  /** `transform.x`, `color.exposure`, `volumeDb`, `speed`, `fx.<effect id>.<setting>`, `shape.<id>.<number>`. */
  id: string
  label: string
  keyed: Keyed
  unit: Unit
  factor: number
  /** What it may be, as stored. */
  lo: number
  hi: number
  /** One step as shown: what an arrow key adds. */
  step: number
  /** Values with the same one share the graph's scale. */
  scale: string
  /** A page effect's setting: the effect's file, so that its keys find the same effect on another clip. */
  effect?: string
  setting?: string
  /** The timeline frame of key time `f` (null: the item never shows it), and the key time at timeline frame `t`. */
  at(f: number): number | null
  key(t: number): number
}

type How = Pick<Line, 'unit' | 'factor' | 'lo' | 'hi' | 'step'>
const PX: How = { unit: 'px', factor: 1, lo: -Infinity, hi: Infinity, step: 1 }
const SIZE: How = { unit: 'percent', factor: 100, lo: 0, hi: Infinity, step: 1 }
const SHARE: How = { unit: 'percent', factor: 100, lo: 0, hi: 1, step: 1 }
const TURN: How = { unit: 'degrees', factor: 1, lo: -Infinity, hi: Infinity, step: 1 }
const GRADE: How = { unit: 'none', factor: 1, lo: -1, hi: 1, step: 0.01 }
const ANY: How = { unit: 'none', factor: 1, lo: -Infinity, hi: Infinity, step: 0.01 }

const TRANSFORM = { x: PX, y: PX, scale: SIZE, scaleX: SIZE, scaleY: SIZE, rotation: TURN, opacity: SHARE, anchorX: PX, anchorY: PX, cropLeft: SHARE, cropRight: SHARE, cropTop: SHARE, cropBottom: SHARE } as const
const COLOUR = { exposure: { ...GRADE, lo: -3, hi: 3, step: 0.05 }, contrast: GRADE, saturation: GRADE, temperature: GRADE, vibrance: GRADE } as const

/** A drawn mask's numbers: their words and how they are shown. */
const LENGTH: How = { ...PX, lo: 0 }
const SHAPE: Record<ShapeNumber, ['x' | 'y' | 'scaleX' | 'scaleY' | 'rotation' | 'feather', How]> = { x: ['x', PX], y: ['y', PX], w: ['scaleX', LENGTH], h: ['scaleY', LENGTH], rotation: ['rotation', TURN], feather: ['feather', { ...LENGTH, hi: 1000 }] }

/** What an item is made of: which of its values mean anything. */
export interface Parts {
  picture: boolean
  sound: boolean
  speed: boolean
}
/** A page effect's title and number settings, from its header (the effect catalog). */
export type EffectWords = (path: string) => { title: string; label(name: string): string; specs: readonly SettingSpec[] } | null

export function linesOf(item: KeyedItem, parts: Parts, m: Messages, words: EffectWords = () => null): Line[] {
  const at = (f: number) => itemTimelineFrame(item, f)
  const key = (t: number) => itemKeyFrame(item, t - item.start)
  const out: Line[] = []
  const add = (id: string, label: string, keyed: Keyed, how: How, more: Partial<Line> = {}) => out.push({ id, label, keyed, ...how, scale: how.unit, at, key, ...more })
  if (parts.picture && item.type !== 'adjustment') for (const [k, how] of Object.entries(TRANSFORM) as [keyof typeof TRANSFORM, How][]) add(`transform.${k}`, m.properties[k], item.transform[k] ?? NEUTRAL[k], how)
  for (const s of parts.picture ? (item.shapes ?? []) : [])
    for (const [k, [label, how]] of Object.entries(SHAPE) as [ShapeNumber, (typeof SHAPE)[ShapeNumber]][]) add(`shape.${s.id}.${k}`, `${shapeName(item.shapes!, s.id, m)}: ${label === 'feather' ? m.cut.feather : m.properties[label]}`, s[k] ?? 0, how)
  if (item.type === 'scene') return out
  // Every number of the colour block that takes keys: the timeline draws their diamonds (itemKeyTimes).
  if (parts.picture) for (const [k, how] of Object.entries(COLOUR) as [keyof typeof COLOUR, How][]) add(`color.${k}`, m.properties[k], item.color?.[k] ?? NEUTRAL[k], how)
  if (parts.picture) for (const w of WHEELS) for (const ch of CHANNELS) add(`color.${w}${ch}`, `${m.colour[w]} ${m.colour.channel[ch]}`, item.color?.[`${w}${ch}`] ?? 0, GRADE)
  if (parts.picture && item.color?.lut !== undefined) add('color.lutStrength', `${m.colour.lut}: ${m.colour.strength}`, item.color.lutStrength ?? 1, SHARE)
  if (item.type !== 'clip') return out
  if (parts.sound) add('volumeDb', m.properties.volume, item.volumeDb, { unit: 'db', factor: 1, lo: -60, hi: 12, step: 0.5 })
  if (parts.speed) {
    // Shown as a size, as the Speed row does; a reversed clip's stored numbers are below 0.
    const back = isReverse(item.speed ?? 1)
    add('speed', m.properties.speed, item.speed ?? 1, { unit: 'percent', factor: back ? -100 : 100, lo: back ? -16 : 0.1, hi: back ? -0.1 : 16, step: 1 }, { scale: 'speed', at: (f) => speedTimelineFrame(item, f), key: (t) => speedKeyFrame(item, t - item.start) })
  }
  for (const e of item.effects ?? []) {
    if (!isPageEffect(e)) continue
    const w = words(e.effect)
    const names = new Set<string>()
    const setting = (name: string, keyed: Keyed, how: How) => {
      names.add(name)
      add(`fx.${e.id}.${name}`, w ? `${w.title}: ${w.label(name)}` : name, keyed, how, { scale: `fx.${e.id}.${name}`, effect: e.effect, setting: name })
    }
    for (const s of w?.specs ?? []) {
      if (s.kind !== 'number') continue
      const v = Object.prototype.hasOwnProperty.call(e.settings, s.name) ? e.settings[s.name] : undefined
      setting(s.name, numeric(v) ? v : s.default, { ...ANY, lo: s.min, hi: s.max, step: s.step ?? 0.01 })
    }
    // Numbers a header does not name (or whose header is not read yet) are still the clip's.
    for (const [name, v] of Object.entries(e.settings)) if (!names.has(name) && numeric(v)) setting(name, v, ANY)
  }
  return out
}
const numeric = (v: unknown): v is Keyed => typeof v === 'number' || (typeof v === 'object' && v !== null && isKeyed(v as Keyed))

/** Which of an item's values mean anything: a sound has no picture, a still no speed. */
export function partsOf(item: Item, asset: { kind: string; hasAudio?: boolean } | undefined): Parts | null {
  if (item.type === 'scene' || item.type === 'adjustment') return { picture: true, sound: false, speed: false }
  if (item.type !== 'clip') return null
  const picture = asset !== undefined && asset.kind !== 'audio'
  return { picture, sound: asset !== undefined && asset.kind !== 'image' && asset.hasAudio === true, speed: asset?.kind === 'video' || asset?.kind === 'audio' }
}

/** The one edit that gives an item these values (by line id); nothing when nothing changes. Throws for a speed that
 *  cannot be. */
export function changeOps(seq: Sequence, item: KeyedItem, changes: ReadonlyMap<string, Keyed>): Op[] {
  const patch: Record<string, unknown> = {}
  const put = (group: string, name: string, v: Keyed) => (patch[group] = { ...(patch[group] as object | undefined), [name]: v })
  let effects = item.type === 'clip' ? item.effects : undefined
  let shapes = item.shapes
  for (const [id, v] of changes) {
    const [group, a, ...rest] = id.split('.') as [string, string | undefined, ...string[]]
    if (group === 'transform' || group === 'color') put(group, a!, v)
    else if (group === 'volumeDb') patch.volumeDb = v
    else if (group === 'shape') shapes = shapes?.map((s) => (s.id === a ? { ...s, [rest[0]!]: v } : s))
    else if (group === 'fx') effects = effects?.map((e) => (e.id === a && isPageEffect(e) ? { ...e, settings: { ...e.settings, [rest.join('.')]: v } } : e))
    else if (group === 'speed' && item.type === 'clip') Object.assign(patch, (speedOps(seq, item, v)[0] as { patch?: object } | undefined)?.patch)
  }
  if (item.type === 'clip' && effects !== item.effects) patch.effects = effects
  if (shapes !== item.shapes) patch.shapes = shapes
  return Object.keys(patch).length ? [{ op: 'setItem', sequence: seq.id, item: item.id, patch, expect: item.version } as Op] : []
}

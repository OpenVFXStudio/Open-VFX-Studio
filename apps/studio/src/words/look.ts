// How captions look: the styles there are to start from, and the edits that set a look on the lines chosen or on the
// whole track.
import type { CaptionItem, CaptionLook, Op, Plan, Sequence, Track } from '@ovs/project'
import { captionSize } from '@ovs/scene/caption'

type Frame = { width: number; height: number }

/** The fields that say where the words are: a style leaves them as they are. */
const WHERE = ['place', 'dx', 'dy', 'width', 'align'] as const

/** Styles of the words, `k` the size they normally have in the frame. */
export const PRESETS = [
  { id: 'clean', look: () => ({}) },
  { id: 'soft', look: () => ({ weight: 600, outline: 0, shadow: true }) },
  { id: 'box', look: () => ({ weight: 600, outline: 0, background: '#000000', backgroundOpacity: 70 }) },
  { id: 'card', look: () => ({ color: '#141414', outline: 0, background: '#ffffff', backgroundOpacity: 100 }) },
  { id: 'big', look: (k: number) => ({ size: Math.round(k * 1.4), weight: 900, outline: Math.round(k * 0.14) }) },
  { id: 'yellow', look: (k: number) => ({ size: Math.round(k * 1.4), weight: 900, color: '#ffe14a', outline: Math.round(k * 0.14) }) },
  // The word being said stands out.
  { id: 'lit', look: (k: number) => ({ size: Math.round(k * 1.2), weight: 800, outline: Math.round(k * 0.12), spoken: 'color' }) },
  { id: 'wordBox', look: (k: number) => ({ size: Math.round(k * 1.2), weight: 800, outline: 0, shadow: true, spoken: 'box' }) },
  { id: 'pop', look: (k: number) => ({ size: Math.round(k * 1.4), weight: 900, outline: Math.round(k * 0.14), spoken: 'size', spokenColor: '#ffe14a', reveal: true }) },
] as const satisfies readonly { id: string; look: (k: number) => CaptionLook }[]
export type PresetId = (typeof PRESETS)[number]['id']

export function presetLook(id: PresetId, frame: Frame): CaptionLook {
  const look: CaptionLook = PRESETS.find((p) => p.id === id)!.look(captionSize(frame.width, frame.height))
  return { ...look, ...(look.size ? { size: Math.min(400, Math.max(8, look.size)) } : {}), ...(look.outline ? { outline: Math.min(40, look.outline) } : {}) }
}

const pick = (look: CaptionLook): CaptionLook => Object.fromEntries(WHERE.filter((k) => look[k] !== undefined).map((k) => [k, look[k]]))

/** `look` with a style's words, where it is. */
export const withPreset = (look: CaptionLook, id: PresetId, frame: Frame): CaptionLook => ({ ...pick(look), ...presetLook(id, frame) })

export type Chosen = { track: Track; item: CaptionItem }

/** The caption lines among `ids`, with their tracks. */
export const chosenCaptions = (seq: Sequence, ids: readonly string[]): Chosen[] => {
  const want = new Set(ids)
  return seq.tracks.filter((t) => t.kind === 'caption').flatMap((track) => track.items.flatMap((item) => (item.type === 'caption' && want.has(item.id) ? [{ track, item }] : [])))
}

/** Changes the look of the lines, or of their tracks. `next` gets what is set there now; null takes the look off. */
export function lookPlan(seq: Sequence, chosen: readonly Chosen[], scope: 'lines' | 'track', next: (now: CaptionLook, of: Chosen) => CaptionLook | null): Plan {
  const stopped = chosen.find((c) => c.track.locked)
  if (stopped) return { ops: [], stopped: { why: 'locked', track: stopped.track.id } }
  const ops: Op[] =
    scope === 'track'
      ? chosen.filter((c, i) => chosen.findIndex((o) => o.track === c.track) === i).map((c) => ({ op: 'setTrack', sequence: seq.id, track: c.track.id, patch: { look: next(c.track.look ?? {}, c) } }))
      : chosen.map((c) => ({ op: 'setItem', sequence: seq.id, item: c.item.id, patch: { look: next(c.item.look ?? {}, c) }, expect: c.item.version }))
  return { ops }
}

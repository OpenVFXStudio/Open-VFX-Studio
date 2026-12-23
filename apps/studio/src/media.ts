// Imported media → timeline: which track a file goes on, where, and how it is described in the Media tab.
import { t } from './i18n'
import { DEFAULT_TRANSFORM, itemEnd, markedPart, newId, type Asset, type Marks, type NewClip, type Op, type Sequence, type Track } from '@ovs/project'
import { uprightSize } from './shownSize'
import { hasBoth, sidesOf } from './source/shown'
import { newTrackName, newTrackOps } from './timeline/trackEdits'

/** How long a still image lasts when added. */
export const IMAGE_SECONDS = 5

/** The frames of a file that go on the timeline: its marked part, else all of it. */
export const partOf = (a: Asset, fps: number, marks = a.marks): { in: number; out: number } => markedPart(marks, fps, a.durationFrames) ?? { in: 0, out: a.durationFrames }

/** A file as a new clip, and the kind of track that takes it: `part` of it, else its marked part (a still: 5 seconds), and of the file in the
 *  viewer only the picture or only the sound when its switches say so. */
export function newClipOf(a: Asset, fps: number, part?: Marks): { kind: 'video' | 'audio'; clip: Omit<NewClip, 'start'> & { out: number } } {
  const { picture, sound } = sidesOf(a)
  const frames = a.durationFrames > 0 ? partOf(a, fps, part) : { in: 0, out: Math.round(IMAGE_SECONDS * fps) }
  return {
    kind: a.kind === 'audio' || !picture ? 'audio' : 'video',
    clip: { type: 'clip', asset: a.id, ...frames, volumeDb: 0, transform: { ...DEFAULT_TRANSFORM }, ...(hasBoth(a) && !sound ? { audio: false } : {}) },
  }
}

/**
 * The ops that put `asset` on the timeline: on `opts.track` at `opts.at` when given and the kinds fit, else on the
 * first track of the right kind (a new one when there is none), after its last item. `opts.part` of it (seconds of the
 * file) when given, else its marked part, else all of it. Empty for a missing file.
 */
export function addToTimelineOps(seq: Sequence, asset: Asset, fps: number, opts: { at?: number; track?: string; part?: Marks } = {}): Op[] {
  if (asset.missing) return []
  const { kind, clip } = newClipOf(asset, fps, opts.part)
  const ops: Op[] = []
  const length = clip.out - clip.in
  // A locked track takes nothing.
  const fitting = seq.tracks.filter((t) => t.kind === kind && !t.locked)
  let track: Track | undefined
  let start: number
  if (opts.at === undefined) {
    track = fitting[0]
    start = track ? track.items.reduce((m, i) => Math.max(m, itemEnd(i)), 0) : 0
  } else {
    // The asked-for track first, then the others of that kind: the first with room for the whole clip at `at`.
    start = Math.max(0, Math.round(opts.at))
    const free = (t: Track) => t.items.every((i) => itemEnd(i) <= start || i.start >= start + length)
    track = [...fitting.filter((t) => t.id === opts.track), ...fitting.filter((t) => t.id !== opts.track)].find(free)
  }
  if (!track) {
    const id = newId('t')
    ops.push(...newTrackOps(seq.id, seq.tracks, { kind, name: newTrackName(seq.tracks, kind), id }))
    track = { id, kind, name: '', muted: false, items: [] }
  }
  ops.push({ op: 'addItem', sequence: seq.id, track: track.id, item: { ...clip, start } })
  return ops
}

export const assetName = (a: Asset): string => a.path.split(/[\\/]/).filter(Boolean).at(-1) ?? a.path

/** How long a prompt shown as a name may be before it is cut (with "…"). */
export const PROMPT_NAME_MAX = 48

/** The prompt of a generated asset's recipe card (spaces folded), or null. */
export function promptOf(a: Asset): string | null {
  const recipe = (a.meta as { recipe?: { inputs?: { prompt?: unknown } } } | undefined)?.recipe
  const p = recipe?.inputs?.prompt
  const text = typeof p === 'string' ? p.trim().replace(/\s+/g, ' ') : ''
  return text || null
}

/** An asset's name in lists: a generated one by its prompt (cut at a word near PROMPT_NAME_MAX, then "…"), since every
 *  generated file is called image.png; else its file name. */
export function displayName(a: Asset): string {
  const p = promptOf(a)
  if (!p) return assetName(a)
  if (p.length <= PROMPT_NAME_MAX) return p
  const cut = p.slice(0, PROMPT_NAME_MAX)
  const space = cut.lastIndexOf(' ')
  return `${(space > PROMPT_NAME_MAX / 2 ? cut.slice(0, space) : cut).trimEnd()}…`
}

/** A length as M:SS (H:MM:SS from an hour). */
export const clock = (frames: number, fps: number): string => {
  const s = Math.round(frames / fps)
  const h = Math.floor(s / 3600)
  const m = Math.floor((s % 3600) / 60)
  const ss = String(s % 60).padStart(2, '0')
  return h ? `${h}:${String(m).padStart(2, '0')}:${ss}` : `${m}:${ss}`
}

/** "Video · 0:10 · 1920×1080"; with a marked part "Video · 0:04 / 0:10 · 1920×1080". */
export function describeAsset(a: Asset, fps: number): string {
  const control = a.role === 'control' ? (a.meta as { control?: { kind?: unknown } }).control?.kind : undefined
  const parts = [typeof control === 'string' ? t().media.controlMap(control) : t().media.kind[a.kind === 'video' || a.kind === 'audio' ? a.kind : 'image']]
  if (a.kind !== 'image' && a.durationFrames > 0) {
    const part = markedPart(a.marks, fps, a.durationFrames)
    parts.push(`${part ? `${clock(part.out - part.in, fps)} / ` : ''}${clock(a.durationFrames, fps)}`)
  }
  const size = uprightSize(a)
  if (size) parts.push(`${size.w}×${size.h}`)
  return parts.join(' · ')
}

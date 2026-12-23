// Imported media → timeline: which track a file goes on, where, and how it is described in the Media tab.
import { t } from './i18n'
import { DEFAULT_TRANSFORM, itemEnd, newId, type Asset, type Op, type Sequence, type Track } from '@ovs/project'
import { newTrackName, newTrackOps } from './timeline/trackEdits'

/** How long a still image lasts when added. */
export const IMAGE_SECONDS = 5

const trackKindFor = (a: Asset): Track['kind'] => (a.kind === 'audio' ? 'audio' : 'video')

/** A part of a file, in seconds of it. */
export type Part = { in: number; out: number }

/**
 * The ops that put `asset` on the timeline: on `opts.track` at `opts.at` when given and the kinds fit, else on the
 * first track of the right kind (a new one when there is none), after its last item. Only `opts.part` of it (seconds of
 * the file) when given. Empty for a missing file.
 */
export function addToTimelineOps(seq: Sequence, asset: Asset, fps: number, opts: { at?: number; track?: string; part?: Part } = {}): Op[] {
  if (asset.missing) return []
  const kind = trackKindFor(asset)
  const ops: Op[] = []
  const whole = asset.durationFrames > 0 ? asset.durationFrames : Math.round(IMAGE_SECONDS * fps)
  const from = opts.part ? Math.min(whole - 1, Math.max(0, Math.round(opts.part.in * fps))) : 0
  const out = opts.part ? Math.min(whole, Math.max(from + 1, Math.round(opts.part.out * fps))) : whole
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
    const free = (t: Track) => t.items.every((i) => itemEnd(i) <= start || i.start >= start + out - from)
    track = [...fitting.filter((t) => t.id === opts.track), ...fitting.filter((t) => t.id !== opts.track)].find(free)
  }
  if (!track) {
    const id = newId('t')
    ops.push(...newTrackOps(seq.id, seq.tracks, { kind, name: newTrackName(seq.tracks, kind), id }))
    track = { id, kind, name: '', muted: false, items: [] }
  }
  ops.push({
    op: 'addItem',
    sequence: seq.id,
    track: track.id,
    item: { type: 'clip', start, asset: asset.id, in: from, out, volumeDb: 0, transform: { ...DEFAULT_TRANSFORM } },
  })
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

/** "Video · 0:10 · 1920×1080". */
export function describeAsset(a: Asset, fps: number): string {
  const control = a.role === 'control' ? (a.meta as { control?: { kind?: unknown } }).control?.kind : undefined
  const parts = [typeof control === 'string' ? t().media.controlMap(control) : t().media.kind[a.kind === 'video' || a.kind === 'audio' ? a.kind : 'image']]
  if (a.kind !== 'image' && a.durationFrames > 0) parts.push(clock(a.durationFrames, fps))
  if (a.width && a.height) parts.push(`${a.width}×${a.height}`)
  return parts.join(' · ')
}

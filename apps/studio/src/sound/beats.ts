// The beats of a music clip (Clip.beats): found by the core in the clip's file (GET /api/audio/beats), once per file, and
// put on the timeline through the clip's place and speed. They are drawn on the clip, and edges, the blade and the
// playhead catch on them.
import { useEffect } from 'react'
import type { ClipItem, Sequence } from '@ovs/project'
import { itemTimelineFrame } from '@ovs/project/resolve'
import { create } from 'zustand'
import { api } from '../api'
import { useStudio } from '../store'

export type Beats = { bpm: number; /** Seconds into the file. */ beats: readonly number[] }
/** By file; 'finding' until they are known, null when the file could not be read. */
export const useBeats = create<{ found: Readonly<Record<string, Beats | 'finding' | null>> }>(() => ({ found: {} }))

/** A relinked asset is another file. */
const fileOf = (asset: string): string | undefined => {
  const a = useStudio.getState().project?.assets[asset]
  return a && `${a.id}\n${a.path}`
}
const put = (file: string, b: Beats | 'finding' | null) => useBeats.setState((s) => ({ found: { ...s.found, [file]: b } }))

export function findBeats(asset: string): void {
  const file = fileOf(asset)
  if (!file || useBeats.getState().found[file] !== undefined) return
  put(file, 'finding')
  api.get<Beats>(`/api/audio/beats?asset=${encodeURIComponent(asset)}`).then(
    (b) => put(file, b),
    () => put(file, null),
  )
}

/** Finds those of every marked clip of the open sequence. */
export function useMarkedBeats(seq: Sequence | undefined): void {
  useEffect(() => {
    for (const t of seq?.tracks ?? []) for (const i of t.items) if (i.type === 'clip' && i.beats) findBeats(i.asset)
  }, [seq])
}

export const beatsOf = (asset: string): Beats | 'finding' | null | undefined => useBeats.getState().found[fileOf(asset) ?? '']

/** The timeline frames at which `clip` plays its beats, in order (the core's `beat_frames`, ovs-render beats.rs). */
export function beatFrames(clip: ClipItem, beats: readonly number[], fps: number): number[] {
  const at = new Set<number>()
  for (const s of beats) {
    const f = Math.round(s * fps)
    const t = f >= clip.in && f < clip.out ? itemTimelineFrame(clip, f) : null
    if (t !== null) at.add(t)
  }
  return [...at].sort((a, b) => a - b)
}

const cache = new WeakMap<ClipItem, { of: Beats; fps: number; at: readonly number[] }>()
/** Those of a marked clip, while they are known. */
export function markedBeats(clip: ClipItem): readonly number[] {
  const of = clip.beats ? beatsOf(clip.asset) : null
  if (!of || of === 'finding') return []
  const fps = useStudio.getState().project?.fps ?? 30
  const known = cache.get(clip)
  if (known?.of === of && known.fps === fps) return known.at
  const at = beatFrames(clip, of.beats, fps)
  cache.set(clip, { of, fps, at })
  return at
}

/** `points` (plan.ts `snapPoints`) and the marked beats of the clips not in `exclude`. */
export function withBeats(seq: Sequence, points: number[], exclude: ReadonlySet<string> = new Set()): number[] {
  const beats = seq.tracks.flatMap((t) => t.items.flatMap((i) => (i.type === 'clip' && i.beats && !exclude.has(i.id) ? markedBeats(i) : [])))
  return beats.length ? [...new Set([...points, ...beats])].sort((a, b) => a - b) : points
}

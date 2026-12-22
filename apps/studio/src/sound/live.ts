// What a fader is at while it is dragged: heard at once, but in the project (and one step to undo) only when it is let
// go. The preview plays the sequences as `useLiveSound` gives them.
import { useMemo } from 'react'
import type { Sequence, Track } from '@ovs/project'
import { create } from 'zustand'

export type Faders = { volumeDb?: number; pan?: number }
type Live = { sequence: string; master?: number; tracks: Readonly<Record<string, Faders>> }
export const useLive = create<{ live: Live | null }>(() => ({ live: null }))

/** The faders of a track, or of the master (`null`), as they are dragged; undefined: let go. */
export function dragFader(sequence: string, track: string | null, now: Faders | undefined): void {
  const was = useLive.getState().live
  const at: Live = was?.sequence === sequence ? was : { sequence, tracks: {} }
  let next: Live
  if (track === null) {
    const { master: _, ...rest } = at
    next = now?.volumeDb === undefined ? rest : { ...rest, master: now.volumeDb }
  } else {
    const { [track]: _, ...rest } = at.tracks
    next = { ...at, tracks: now ? { ...rest, [track]: { ...at.tracks[track], ...now } } : rest }
  }
  useLive.setState({ live: next.master === undefined && !Object.keys(next.tracks).length ? null : next })
}

const withFaders = (t: Track, f: Faders | undefined): Track => (f ? { ...t, ...f } : t)

export function liveSequences(sequences: Map<string, Sequence>, live: Live | null): Map<string, Sequence> {
  const s = live && sequences.get(live.sequence)
  if (!s) return sequences
  const now: Sequence = { ...s, ...(live.master !== undefined ? { masterDb: live.master } : {}), tracks: s.tracks.map((t) => withFaders(t, live.tracks[t.id])) }
  return new Map(sequences).set(s.id, now)
}

/** The sequences as they sound now. */
export function useLiveSound(sequences: Map<string, Sequence>): Map<string, Sequence> {
  const live = useLive((s) => s.live)
  return useMemo(() => liveSequences(sequences, live), [sequences, live])
}

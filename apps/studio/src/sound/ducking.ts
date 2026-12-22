// Ducking in the studio: where each ducked track steps back, as the core finds it in the speech (GET /api/audio/ducking),
// for the preview's sound and the timeline's drawing; and the edits that turn it on.
import { DUCK_FIRST, type Asset, type Duck, type DuckPoints, type Op, type Sequence, type Track } from '@ovs/project'
import { useEffect } from 'react'
import { create } from 'zustand'
import { api } from '../api'
import { useStudio, type StudioState } from '../store'
import { setTracks } from '../timeline/trackEdits'
import { heardTracks } from './faders'

/** By sequence and track. */
export type Ducking = Readonly<Record<string, Readonly<Record<string, DuckPoints>>>>
const NONE: Ducking = {}
export const useDucking = create<{ ducking: Ducking }>(() => ({ ducking: NONE }))

/** Edits come in bursts, and the core has to have this one first. */
const WAIT_MS = 120
/** Asks the core whenever the project changes, while it has a ducked track; the last answer stands until the next. */
export function useFollowDucking(): Ducking {
  const project = useStudio((s) => s.project)
  const sequences = useStudio((s) => s.sequences)
  const current = useStudio((s) => s.currentSequence)
  const any = [...sequences.values()].some((q) => q.tracks.some((t) => t.duck))
  useEffect(() => {
    if (!project || !current || !any) return void (useDucking.getState().ducking !== NONE && useDucking.setState({ ducking: NONE }))
    let gone = false
    const t = setTimeout(() => {
      api
        .get<Ducking>(`/api/audio/ducking?sequence=${encodeURIComponent(current)}`)
        .then((ducking) => void (gone || useDucking.setState({ ducking })))
        .catch(() => undefined) // the next edit asks again
    }, WAIT_MS)
    return () => {
      gone = true
      clearTimeout(t)
    }
  }, [project, sequences, current, any])
  return useDucking((s) => s.ducking)
}

/** Names people and OVS give to tracks with speech on them. */
const SPEECH = /voice|vocal|speech|dialog|narrat|interview|\bvo\b|\bmic\b|내레이션|나레이션|대사|목소리|음성|말소리|더빙/i

type Tracks = Pick<Sequence, 'id' | 'tracks'>
/** The tracks `track` can step back for. */
export const duckedBy = (seq: Tracks, assets: Readonly<Record<string, Asset>>, track: string): Track[] =>
  heardTracks(seq, assets)
    .map((t) => t.track)
    .filter((t) => t.id !== track)

/** The ducking a track gets when it is turned on: for the tracks named as speech, else for every other one. */
export function firstDuck(seq: Tracks, assets: Readonly<Record<string, Asset>>, track: string): Duck {
  const under = duckedBy(seq, assets, track).filter((t) => !t.duck && SPEECH.test(t.name)).map((t) => t.id)
  return { ...DUCK_FIRST, ...(under.length ? { under } : {}) }
}

export const duckOps = (sequence: string, track: string, duck: Duck | null): Op[] => setTracks(sequence, [track], { duck })
export const switchDuck = (s: Pick<StudioState, 'project'>, seq: Tracks, track: Track): Op[] => duckOps(seq.id, track.id, track.duck ? null : firstDuck(seq, s.project?.assets ?? {}, track.id))

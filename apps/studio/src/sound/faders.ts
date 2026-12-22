// The mixer's numbers (pure): where a level stands on a fader, what a fader and a pan say, and the edits they make.
import { FADER_DB, type Op, type Sequence, type Track } from '@ovs/project'
import type { Asset } from '@ovs/project'
import { setTracks } from '../timeline/trackEdits'
import type { Faders } from './live'

const SPAN = FADER_DB.max - FADER_DB.min
const CURVE = 2.2
/** 0 (the bottom) to 1: the steps around 0 dB are the widest. */
export const faderPart = (db: number): number => ((Math.min(FADER_DB.max, Math.max(FADER_DB.min, db)) - FADER_DB.min) / SPAN) ** CURVE
/** The level at a place on the fader, in tenths of a dB; near 0 it is 0. */
export function faderDb(part: number): number {
  const db = FADER_DB.min + SPAN * Math.min(1, Math.max(0, part)) ** (1 / CURVE)
  return Math.abs(db) < 0.35 ? 0 : tenth(db)
}
export const tenth = (v: number): number => Math.round(v * 10) / 10 + 0
export const clampDb = (db: number): number => Math.min(FADER_DB.max, Math.max(FADER_DB.min, tenth(db)))
/** "+3.0", "-6.5", "0.0". */
export const dbText = (db: number): string => `${db > 0 ? '+' : ''}${db.toFixed(1)}`

/** The tracks that can be heard, as the mixer shows them: sound tracks first, then pictures with sound in them. */
export function heardTracks(seq: Pick<Sequence, 'tracks'>, assets: Readonly<Record<string, Asset>>): { track: Track; index: number }[] {
  const all = seq.tracks.map((track, index) => ({ track, index }))
  const sounds = (t: Track) => t.items.some((i) => i.type === 'sequence' || (i.type === 'clip' && assets[i.asset]?.hasAudio))
  return [...all.filter(({ track }) => track.kind === 'audio'), ...all.filter(({ track }) => track.kind === 'video' && sounds(track))]
}

export const trackFaderOps = (sequence: string, track: string, patch: Faders): Op[] => setTracks(sequence, [track], patch)
export const masterOps = (sequence: string, volumeDb: number): Op[] => [{ op: 'setMaster', sequence, volumeDb }]

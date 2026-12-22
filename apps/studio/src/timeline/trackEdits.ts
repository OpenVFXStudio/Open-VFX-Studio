// What the track headers do, as ops (pure): each function returns the one batch, so the one undo step, of an edit.
import { newId, type Op, type Track } from '@ovs/project'

/** The track colours offered. Data the project keeps, not the app's own colours; light names read on all of them. */
export const TRACK_COLORS = [
  { id: 'blue', hex: '#3b6ea8' },
  { id: 'teal', hex: '#23727a' },
  { id: 'green', hex: '#3c7a43' },
  { id: 'olive', hex: '#6f6a26' },
  { id: 'orange', hex: '#a2541f' },
  { id: 'red', hex: '#a8433f' },
  { id: 'pink', hex: '#a03f72' },
  { id: 'violet', hex: '#7352ad' },
  { id: 'grey', hex: '#5f686f' },
] as const
export type TrackColorId = (typeof TRACK_COLORS)[number]['id']

export type TrackPatch = Extract<Op, { op: 'setTrack' }>['patch']

/** The same change on each of `ids`. */
export const setTracks = (sequence: string, ids: readonly string[], patch: TrackPatch): Op[] => ids.map((track): Op => ({ op: 'setTrack', sequence, track, patch }))

/** What moves as one on the screen, from the top of a section down: a track by itself, or a group (it stands where the
 *  first of its tracks does). `first`: the index of the track that gives it its place. */
type Unit = { first: number; group: string | null }

/** A kind's tracks from the top of its section down (rows.ts): video is stacked, so the file's last is on top. */
function shown(tracks: readonly Track[], kind: Track['kind']): number[] {
  const of = tracks.flatMap((t, i) => (t.kind === kind ? [i] : []))
  return kind === 'video' ? of.reverse() : of
}
/** The group a track is folded in by its user (caption tracks fold together by themselves instead). */
const groupOf = (t: Track): string | null => (t.kind === 'caption' ? null : (t.group ?? null))

function units(tracks: readonly Track[], kind: Track['kind']): Unit[] {
  const out: Unit[] = []
  for (const i of shown(tracks, kind)) {
    const group = groupOf(tracks[i]!)
    if (group === null || !out.some((u) => u.group === group)) out.push({ first: i, group })
  }
  return out
}

/** What stands `dir` (-1 up, 1 down) of track `i`: another track of its group, or outside one the next track or group. */
function neighbour(tracks: readonly Track[], i: number, dir: -1 | 1): Unit | null {
  const t = tracks[i]!
  const group = groupOf(t)
  if (group !== null) {
    const members = shown(tracks, t.kind).filter((k) => groupOf(tracks[k]!) === group)
    const next = members[members.indexOf(i) + dir]
    return next === undefined ? null : { first: next, group }
  }
  const list = units(tracks, t.kind)
  return list[list.findIndex((u) => u.first === i) + dir] ?? null
}

/** Moves a track one place up or down the screen (past a whole group); [] when it is at that end already. */
export function moveTrackOps(sequence: string, tracks: readonly Track[], i: number, dir: -1 | 1): Op[] {
  const to = neighbour(tracks, i, dir)
  return to ? [{ op: 'moveTrack', sequence, track: tracks[i]!.id, index: to.first }] : []
}

/** Folds a track with what stands above or below it: into that group, or the two into a new one called `name`. */
export function groupWithOps(sequence: string, tracks: readonly Track[], i: number, dir: -1 | 1, name: string): Op[] {
  const t = tracks[i]!
  if (t.kind === 'caption' || groupOf(t) !== null) return []
  const with_ = neighbour(tracks, i, dir)
  if (!with_) return []
  return with_.group !== null ? setTracks(sequence, [t.id], { group: with_.group }) : setTracks(sequence, [t.id, tracks[with_.first]!.id], { group: name })
}

/** The first of `make(1)`, `make(2)`… that no track's group is called. */
export function freeGroupName(tracks: readonly Track[], make: (n: number) => string): string {
  const used = new Set(tracks.map((t) => t.group))
  let n = 1
  while (used.has(make(n))) n++
  return make(n)
}

const LETTER = { video: 'V', audio: 'A' } as const

/** A new track's name, as OVS names them everywhere (V2, A3, Captions 2), not one that is taken. */
export function newTrackName(tracks: readonly Track[], kind: Track['kind']): string {
  const used = new Set(tracks.map((t) => t.name))
  let n = tracks.filter((t) => t.kind === kind).length + 1
  const make = () => (kind === 'caption' ? (n === 1 ? 'CC' : `Captions ${n}`) : `${LETTER[kind]}${n}`)
  while (used.has(make())) n++
  return make()
}

/** Where a new track goes when nothing says otherwise: a picture in front of the others and behind the captions, sound and
 *  captions last. */
const newPlace = (tracks: readonly Track[], kind: Track['kind']): number => (kind === 'video' ? tracks.reduce((n, t, i) => (t.kind === 'video' ? i + 1 : n), 0) : tracks.length)

/** The ops that make a track at `index`. The core gives a new track the last place and takes no place with it, so it is
 *  moved from there. */
export function newTrackOps(sequence: string, tracks: readonly Track[], track: { kind: Track['kind']; name: string; id: string; patch?: TrackPatch }, index = newPlace(tracks, track.kind)): Op[] {
  return [{ op: 'addTrack', sequence, ...track }, ...(index < tracks.length ? [{ op: 'moveTrack', sequence, track: track.id, index } as const] : [])]
}

/** A new empty track: next to `near` when it is of that kind (video in front of it, sound and captions after it, in
 *  its group), else at the end of its kind. */
export function addTrackOps(sequence: string, tracks: readonly Track[], kind: Track['kind'], near?: number): Op[] {
  const beside = near !== undefined && tracks[near]?.kind === kind ? near : null
  const group = beside === null ? null : groupOf(tracks[beside]!)
  return newTrackOps(sequence, tracks, { kind, name: newTrackName(tracks, kind), id: newId('t'), ...(group !== null ? { patch: { group } } : {}) }, beside === null ? undefined : beside + 1)
}

// The timeline's rows (spec 2026-12-22, stage 1): which tracks show, in what order, how tall. The canvas, the hit test,
// the scroll bars and the track headers all take their geometry from here. Pure: no DOM, no state (but the language, for a track's name).
//
// From the top: captions, video from front to back (the file keeps its tracks from back to front), a thin divider,
// sound in the file's order. Only the drawing order is ours: the file's order never changes.
import { TRACK_HEIGHT, type Track } from '@ovs/project'
import { t as words, type Messages } from '../i18n'

export type Section = 'caption' | 'video' | 'audio'
export type TrackRow = { kind: 'track'; /** Index in `sequence.tracks`. */ track: number; top: number; height: number; /** The open group it shows under. */ inGroup?: string }
export type GroupRow = { kind: 'group'; id: string; /** null: the caption tracks, folded together by themselves. */ name: string | null; section: Section; /** Indices in `sequence.tracks`, in the order they show. */ tracks: number[]; open: boolean; top: number; height: number }
export type DividerRow = { kind: 'divider'; top: number; height: number }
export type Row = TrackRow | GroupRow | DividerRow

export type RowSize = 's' | 'm' | 'l'
export const ROW_SIZES: readonly RowSize[] = ['s', 'm', 'l']
export interface RowOptions {
  /** The ids of the groups that are open (all are closed at first). */
  open: ReadonlySet<string>
  size: RowSize
  /** The track whose edge is being dragged, at the height under the pointer. */
  drag?: { track: number; height: number }
}

/** The group the caption tracks fold into, two or more of them. */
export const CAPTIONS_GROUP = 'captions'
export const DIVIDER_H = 6
/** Captions, and every group's own row. */
export const FOLDED_H = 28
const HEIGHTS: Record<RowSize, { video: number; audio: number }> = { s: { video: 28, audio: 28 }, m: { video: 60, audio: 44 }, l: { video: 96, audio: 72 } }

/** A dragged height as the file takes it (`track.height`). */
export const clampTrackHeight = (h: number): number => Math.min(TRACK_HEIGHT.max, Math.max(TRACK_HEIGHT.min, Math.round(h)))

/** The height a track has when it sets none of its own. */
export const sizeHeight = (kind: Track['kind'], size: RowSize): number => (kind === 'caption' ? FOLDED_H : HEIGHTS[size][kind])

export const groupId = (section: Section, name: string): string => `${section}:${name}`

/** The sequence's tracks as rows, tops from 0 (without the ruler). */
export function buildRows(tracks: readonly Track[], o: RowOptions): Row[] {
  const rows: Row[] = []
  let top = 0
  const push = (row: Row) => {
    rows.push(row)
    top += row.height
  }
  const heightOf = (i: number): number => {
    if (o.drag?.track === i) return clampTrackHeight(o.drag.height)
    const t = tracks[i]!
    return t.height ?? sizeHeight(t.kind, o.size)
  }
  const pushTrack = (i: number, inGroup?: string) => push({ kind: 'track', track: i, top, height: heightOf(i), ...(inGroup !== undefined ? { inGroup } : {}) })
  const pushGroup = (id: string, name: string | null, section: Section, members: number[]) => {
    const open = o.open.has(id)
    push({ kind: 'group', id, name, section, tracks: members, open, top, height: FOLDED_H })
    if (open) for (const i of members) pushTrack(i, id)
  }
  const pushSection = (section: Section, order: number[]) => {
    const groups = new Map<string, number[]>()
    for (const i of order) {
      const g = tracks[i]!.group
      if (g !== undefined) groups.set(g, [...(groups.get(g) ?? []), i])
    }
    const done = new Set<string>()
    for (const i of order) {
      const g = tracks[i]!.group
      if (g === undefined) pushTrack(i)
      else if (!done.has(g)) {
        done.add(g)
        pushGroup(groupId(section, g), g, section, groups.get(g)!)
      }
    }
  }

  const of = (kind: Track['kind']) => tracks.flatMap((t, i) => (t.kind === kind ? [i] : []))
  const captions = of('caption')
  const video = of('video').reverse()
  const audio = of('audio')
  if (captions.length > 1) pushGroup(CAPTIONS_GROUP, null, 'caption', captions)
  else for (const i of captions) pushTrack(i)
  pushSection('video', video)
  if (audio.length && rows.length) push({ kind: 'divider', top, height: DIVIDER_H })
  pushSection('audio', audio)
  return rows
}

/** All the rows' height together. */
export const rowsHeight = (rows: readonly Row[]): number => {
  const last = rows[rows.length - 1]
  return last ? last.top + last.height : 0
}

/** The first row whose bottom is below `y` (rows.length when none is). */
function firstBelow(rows: readonly Row[], y: number): number {
  let a = 0
  let b = rows.length
  while (a < b) {
    const m = (a + b) >> 1
    if (rows[m]!.top + rows[m]!.height <= y) a = m + 1
    else b = m
  }
  return a
}

/** The row at `y` (from the rows' own top), or null above the first and below the last. */
export function rowAt(rows: readonly Row[], y: number): Row | null {
  if (y < 0) return null
  return rows[firstBelow(rows, y)] ?? null
}

/** The rows any part of which lies in [y0, y1). */
export function visibleRows(rows: readonly Row[], y0: number, y1: number): readonly Row[] {
  const lo = firstBelow(rows, y0)
  let hi = lo
  while (hi < rows.length && rows[hi]!.top < y1) hi++
  return rows.slice(lo, hi)
}

/** The row a track shows on: its own, or its closed group's. */
export const rowOfTrack = (rows: readonly Row[], track: number): TrackRow | GroupRow | null =>
  rows.find((r): r is TrackRow => r.kind === 'track' && r.track === track) ?? rows.find((r): r is GroupRow => r.kind === 'group' && !r.open && r.tracks.includes(track)) ?? null

const TAG: Record<Track['kind'], string> = { video: 'V', audio: 'A', caption: 'C' }

/** A track's short tag: V1 is the backmost video track, A1 the first sound track, C1 the first caption track. */
export function trackTag(tracks: readonly Track[], i: number): string {
  const kind = tracks[i]!.kind
  let n = 0
  for (let k = 0; k <= i; k++) if (tracks[k]!.kind === kind) n++
  return `${TAG[kind]}${n}`
}

/** Whether a track's name only repeats a tag, its own or another's (a track called V1 whose tag is V2): it says nothing
 *  that the tag does not say better. */
export const nameIsTag = (t: Track): boolean => !t.name.trim() || /^[AVC]\d+$/.test(t.name.trim()) || (t.kind === 'caption' && t.name === 'CC')

/** What the core calls the tracks it makes (vfx/effects.rs, recording/place.rs, models/captions.rs): in English, in every
 *  project, so that agents and old projects find them. */
const MADE = { 'Behind subject': 'behindSubject', Subject: 'subject', Background: 'background', 'Background blur': 'backgroundBlur', Screen: 'screen', 'Screen sound': 'screenSound', Webcam: 'webcam', Mic: 'mic' } as const

/** A track's name as people read it: one the core gave in their language, any other as it is. */
export function trackName(track: Pick<Track, 'name' | 'kind'>, m: Messages = words()): string {
  const { name } = track
  if (Object.hasOwn(MADE, name)) return m.timeline.made[MADE[name as keyof typeof MADE]]
  const captions = track.kind === 'caption' && /^Captions( \d+)?$/.exec(name)
  return captions ? m.words.captions + (captions[1] ?? '') : name
}

/** A track as a message names it: its tag, and its name when it has one of its own ("A2 Music", "V1"; a name that
 *  begins with the tag says it already). */
export function trackCalled(tracks: readonly Track[], i: number): string {
  const tag = trackTag(tracks, i)
  const name = trackName(tracks[i]!).trim()
  return nameIsTag(tracks[i]!) ? tag : name.startsWith(`${tag} `) ? name : `${tag} ${name}`
}

/** The row an empty timeline asks for media on: the lowest picture track, or its group while that is closed; with no
 *  picture track, the sound's, then the captions'. The words stand in one row, whole: in the middle of the timeline a line
 *  between two tracks can run through them. */
export function inviteRow(rows: readonly Row[], tracks: readonly Track[]): TrackRow | GroupRow | null {
  const lowest = (section: Section) =>
    rows.reduce<TrackRow | GroupRow | null>((low, r) => (r.kind !== 'divider' && (r.kind === 'group' ? r.section : tracks[r.track]!.kind) === section ? r : low), null)
  return lowest('video') ?? lowest('audio') ?? lowest('caption')
}

/** Sound that is not heard because it is off, or because another track of the sequence is on solo. */
export const soundOff = (tracks: readonly Track[], t: Track): boolean => t.muted || (!t.solo && tracks.some((x) => x.solo))

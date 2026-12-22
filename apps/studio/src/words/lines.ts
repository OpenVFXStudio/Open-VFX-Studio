// The caption lines of a sequence and what the Captions panel does to them: pure plans, each one batch of ops (one undo
// step), beside the package's plans (plan.ts). A line is a caption item; its neighbours on the same track bound its times.
import { itemEnd, newId, type CaptionItem, type Op, type Plan, type Sequence, type Track } from '@ovs/project'

export type Line = {
  id: string
  text: string
  start: number
  end: number
  /** Its track's index in the sequence, and the track. */
  index: number
  track: Track
  item: CaptionItem
}

const isCaption = (i: Track['items'][number]): i is CaptionItem => i.type === 'caption'

/** The caption lines of one track, or of all (`null`), by time (of two at once, the track that is first in the file). */
export function linesOf(tracks: readonly Track[], track: string | null): Line[] {
  const out: Line[] = []
  tracks.forEach((t, index) => {
    if (t.kind !== 'caption' || (track !== null && t.id !== track)) return
    for (const item of t.items) if (isCaption(item)) out.push({ id: item.id, text: item.text, start: item.start, end: itemEnd(item), index, track: t, item })
  })
  return track === null ? out.sort((a, b) => a.start - b.start || a.index - b.index) : out
}

/** The line the playhead is on, or else the last one before it; -1 before the first. */
export function lineAt(lines: readonly Line[], frame: number): number {
  let lo = 0
  let hi = lines.length
  while (lo < hi) {
    const mid = (lo + hi) >>> 1
    if (lines[mid]!.start <= frame) lo = mid + 1
    else hi = mid
  }
  // Several tracks: one that began earlier may be the only one still on.
  for (let i = lo - 1; i >= 0 && i >= lo - 8; i--) if (lines[i]!.end > frame) return i
  return lo - 1
}

const op = (seq: Sequence, item: CaptionItem, first = true) => ({ sequence: seq.id, item: item.id, ...(first ? { expect: item.version } : {}) })
const locked = (track: Track): Plan => ({ ops: [], stopped: { why: 'locked', track: track.id } })

export function setText(seq: Sequence, line: Line, text: string): Plan {
  if (text === line.text) return { ops: [] }
  if (line.track.locked) return locked(line.track)
  return { ops: [{ op: 'setItem', ...op(seq, line.item), patch: { text } }] }
}

/** The frames a line may take: from the end of the one before it on its track to the start of the next. */
export function roomOf(line: Line): { from: number; to: number } {
  const items = line.track.items
  const i = items.findIndex((x) => x.id === line.id)
  const before = items[i - 1]
  const next = items[i + 1]
  return { from: before ? itemEnd(before) : 0, to: next ? next.start : Number.MAX_SAFE_INTEGER }
}

/** New times for a line, held between its neighbours, never shorter than a frame. */
export function retime(seq: Sequence, line: Line, start: number, end: number): Plan {
  if (line.track.locked) return locked(line.track)
  const room = roomOf(line)
  const s = Math.min(Math.max(Math.round(start), room.from), room.to - 1)
  const e = Math.min(Math.max(Math.round(end), s + 1), room.to)
  const ops: Op[] = []
  const trim = (edge: 'start' | 'end', to: number) => ops.push({ op: 'trimItem', ...op(seq, line.item, ops.length === 0), edge, to })
  // Whole on the way too: the edge that would cross the other one goes second.
  if (s < line.end) {
    if (s !== line.start) trim('start', s)
    if (e !== line.end) trim('end', e)
  } else {
    trim('end', e)
    trim('start', s)
  }
  const held = s !== Math.round(start) || e !== Math.round(end)
  return { ops, ...(held && Math.round(end) > Math.round(start) ? { stopped: { why: 'collision' as const, track: line.track.id } } : {}) }
}

/** Letters that take time to say: how a line's time is shared out when it is cut. */
const spoken = (s: string): number => s.replace(/[\s\p{P}]/gu, '').length

/** Cuts a line at a place in its text; the time goes to the two halves by how much is said in each. Null where one of
 *  them would be empty or have no frame. */
export function splitLine(seq: Sequence, line: Line, at: number, rightId: string = newId('i')): Plan | null {
  const left = line.text.slice(0, at).trimEnd()
  const right = line.text.slice(at).trimStart()
  const all = spoken(left) + spoken(right)
  if (!left || !right || line.end - line.start < 2) return null
  if (line.track.locked) return locked(line.track)
  const share = all ? spoken(left) / all : 0.5
  const cut = Math.min(line.end - 1, Math.max(line.start + 1, Math.round(line.start + (line.end - line.start) * share)))
  return {
    ops: [
      { op: 'splitItem', ...op(seq, line.item), at: cut, rightId },
      { op: 'setItem', sequence: seq.id, item: line.id, patch: { text: left } },
      { op: 'setItem', sequence: seq.id, item: rightId, patch: { text: right } },
    ],
  }
}

/** Scripts written without spaces between words. */
const UNSPACED = /[\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}\p{Script=Thai}]/u
export function joined(a: string, b: string): string {
  const [x, y] = [a.trimEnd(), b.trimStart()]
  return x && y ? `${x}${UNSPACED.test(x.at(-1)!) && UNSPACED.test(y[0]!) ? '' : ' '}${y}` : x || y
}

/** The next line on the same track, which Join takes in. */
export function nextLine(line: Line): CaptionItem | null {
  const items = line.track.items
  const next = items[items.findIndex((x) => x.id === line.id) + 1]
  return next && isCaption(next) ? next : null
}

export function joinLine(seq: Sequence, line: Line): Plan {
  const next = nextLine(line)
  if (!next) return { ops: [] }
  if (line.track.locked) return locked(line.track)
  return {
    ops: [
      { op: 'deleteItem', ...op(seq, next) },
      { op: 'trimItem', ...op(seq, line.item), edge: 'end', to: itemEnd(next) },
      { op: 'setItem', sequence: seq.id, item: line.id, patch: { text: joined(line.text, next.text) } },
    ],
  }
}

/** How long a new line is, in seconds, and the least room worth one. */
export const LINE_SECONDS = 2
const LEAST_SECONDS = 0.3

/** Where a new line goes on a track: at the frame, or right after the line that is there; null when there is no room. */
export function placeFor(track: Track, frame: number, fps: number): { start: number; duration: number } | null {
  const least = Math.max(1, Math.round(LEAST_SECONDS * fps))
  let start = Math.max(0, Math.round(frame))
  const there = track.items.find((i) => i.start <= start && itemEnd(i) > start)
  if (there) start = itemEnd(there)
  const next = track.items.find((i) => i.start >= start)
  const duration = Math.min(Math.round(LINE_SECONDS * fps), next ? next.start - start : Number.MAX_SAFE_INTEGER)
  return duration >= least ? { start, duration } : null
}

export type Find = { text: string; exact: boolean }
const escape = (s: string) => s.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
export const finder = (f: Find): RegExp | null => (f.text ? new RegExp(escape(f.text.normalize('NFC')), f.exact ? 'gu' : 'giu') : null)

/** Replaces every place `find` is in these lines; what is on a locked track stays. `lines`: how many changed. */
export function replaceIn(seq: Sequence, lines: readonly Line[], find: Find, to: string): Plan & { lines: number } {
  const re = finder(find)
  const ops: Op[] = []
  let held: Track | undefined
  if (re)
    for (const l of lines) {
      const text = l.text.normalize('NFC').replace(re, () => to)
      if (text === l.text.normalize('NFC')) continue
      if (l.track.locked) held ??= l.track
      else ops.push({ op: 'setItem', ...op(seq, l.item), patch: { text } })
    }
  return { ops, lines: ops.length, ...(held ? { stopped: { why: 'locked' as const, track: held.id } } : {}) }
}

/** The start and end of every match, for lighting them up. */
export function matches(text: string, find: Find): [number, number][] {
  const re = finder(find)
  return re ? [...text.matchAll(re)].map((m) => [m.index, m.index + m[0].length]) : []
}

/** A time as a person types it: seconds ("12.5"), minutes and seconds ("1:02.5"), or a time code ("0:01:02:10", frames
 *  last). Null for anything else. */
export function parseTime(text: string, fps: number): number | null {
  const parts = text.trim().replace(',', '.').split(':')
  if (!parts.length || parts.length > 4 || parts.some((p) => !/^\d+(\.\d+)?$/.test(p))) return null
  const n = parts.map(Number)
  const frames = parts.length === 4 ? n.pop()! : 0
  const s = n.reduce((a, b) => a * 60 + b, 0)
  return Math.round(s * fps + frames)
}

/** A line’s time in the list: "1:02.40", the hour only when there is one. */
export function lineTime(frame: number, fps: number): string {
  const hundredths = Math.round((frame / fps) * 100)
  const s = Math.floor(hundredths / 100)
  const h = Math.floor(s / 3600)
  const m = Math.floor(s / 60) % 60
  const pad = (x: number) => String(x).padStart(2, '0')
  return `${h ? `${h}:${pad(m)}` : m}:${pad(s % 60)}.${pad(hundredths % 100)}`
}

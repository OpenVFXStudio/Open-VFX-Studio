// The timeline's row model (spec 2026-12-22 stage 1): what shows, in what order, how tall.
import { describe, expect, it } from 'vitest'
import type { Track } from '@ovs/project'
import { buildRows, CAPTIONS_GROUP, inviteRow, rowAt, rowOfTrack, rowsHeight, soundOff, trackTag, visibleRows, type Row, type RowOptions } from '../src/timeline/rows'

const track = (id: string, kind: Track['kind'], o: Partial<Track> = {}): Track => ({ id, kind, name: id, muted: false, items: [], ...o })
const opts = (o: Partial<RowOptions> = {}): RowOptions => ({ open: new Set(), size: 'm', ...o })
/** Each row in a word: a track's id, `[group n]` closed, `(group n)` open, `-` the divider. */
const read = (tracks: Track[], rows: readonly Row[]) =>
  rows.map((r) => (r.kind === 'divider' ? '-' : r.kind === 'track' ? `${r.inGroup !== undefined ? '  ' : ''}${tracks[r.track]!.id}` : r.open ? `(${r.name ?? 'cc'} ${r.tracks.length})` : `[${r.name ?? 'cc'} ${r.tracks.length}]`))

describe('buildRows', () => {
  const mixed = [track('back', 'video'), track('a1', 'audio'), track('front', 'video'), track('cc', 'caption'), track('a2', 'audio')]

  it('stacks captions, then video from front to back, a divider, then sound in the file’s order', () => {
    const rows = buildRows(mixed, opts())
    expect(read(mixed, rows)).toEqual(['cc', 'front', 'back', '-', 'a1', 'a2'])
    expect(rows.map((r) => r.top)).toEqual([0, 28, 88, 148, 154, 198])
    expect(rowsHeight(rows)).toBe(242)
  })
  it('has no divider when there is nothing on one side of it', () => {
    expect(read([], buildRows([], opts()))).toEqual([])
    const sound = [track('a1', 'audio')]
    expect(read(sound, buildRows(sound, opts()))).toEqual(['a1'])
    const picture = [track('v1', 'video')]
    expect(read(picture, buildRows(picture, opts()))).toEqual(['v1'])
  })
  it('folds two or more caption tracks into one row, closed at first; one stands by itself', () => {
    const two = [track('c1', 'caption'), track('v', 'video'), track('c2', 'caption')]
    expect(read(two, buildRows(two, opts()))).toEqual(['[cc 2]', 'v'])
    const open = buildRows(two, opts({ open: new Set([CAPTIONS_GROUP]) }))
    expect(read(two, open)).toEqual(['(cc 2)', '  c1', '  c2', 'v'])
    expect(open.map((r) => r.height)).toEqual([28, 28, 28, 60])
  })
  it('puts tracks that share a group where the first of them stands, per section', () => {
    const t = [track('v1', 'video', { group: 'Set' }), track('v2', 'video'), track('v3', 'video', { group: 'Set' }), track('v4', 'video'), track('a1', 'audio', { group: 'Set' })]
    // From the front: v4, then the group (its first member shown is v3), then v2; the sound's own "Set" is another group.
    expect(read(t, buildRows(t, opts()))).toEqual(['v4', '[Set 2]', 'v2', '-', '[Set 1]'])
    expect(read(t, buildRows(t, opts({ open: new Set(['video:Set']) })))).toEqual(['v4', '(Set 2)', '  v3', '  v1', 'v2', '-', '[Set 1]'])
  })
  it('sizes: small, medium, large; a track’s own height wins, and a dragged edge wins over that', () => {
    const t = [track('v', 'video'), track('a', 'audio'), track('c', 'caption'), track('own', 'video', { height: 130 })]
    const heights = (o: Partial<RowOptions>) => Object.fromEntries(buildRows(t, opts(o)).flatMap((r) => (r.kind === 'track' ? [[t[r.track]!.id, r.height]] : [])))
    expect(heights({ size: 's' })).toEqual({ v: 28, a: 28, c: 28, own: 130 })
    expect(heights({ size: 'm' })).toEqual({ v: 60, a: 44, c: 28, own: 130 })
    expect(heights({ size: 'l' })).toEqual({ v: 96, a: 72, c: 28, own: 130 })
    expect(heights({ drag: { track: 3, height: 77.4 } }).own).toBe(77)
    expect(heights({ drag: { track: 0, height: 4 } }).v).toBe(24)
    expect(heights({ drag: { track: 0, height: 900 } }).v).toBe(200)
  })
})

describe('the row an empty timeline says "drop media here" on', () => {
  const on = (t: Track[], o: Partial<RowOptions> = {}) => {
    const row = inviteRow(buildRows(t, opts(o)), t)
    return row && read(t, [row])[0]!.trim()
  }
  it('is the lowest picture track, whole, so no line between tracks runs through the words', () => {
    expect(on([track('v1', 'video'), track('v2', 'video'), track('a1', 'audio'), track('c1', 'caption')])).toBe('v1')
  })
  it('is what shows in its place when that track is folded away or there is none', () => {
    expect(on([track('v1', 'video', { group: 'Set' }), track('a1', 'audio')])).toBe('[Set 1]')
    expect(on([track('c1', 'caption'), track('a1', 'audio')])).toBe('a1')
    expect(on([track('c1', 'caption')])).toBe('c1')
    expect(on([])).toBeNull()
  })
})

describe('finding rows', () => {
  const t = Array.from({ length: 120 }, (_, i) => track(`v${i}`, 'video', i % 3 ? {} : { height: 24 + (i % 50) }))
  const rows = buildRows(t, opts())
  it('rowAt agrees with a walk over every row, and is null outside them', () => {
    for (let y = 0; y < rowsHeight(rows); y += 7) expect(rowAt(rows, y)).toBe(rows.find((r) => y >= r.top && y < r.top + r.height))
    expect(rowAt(rows, -1)).toBeNull()
    expect(rowAt(rows, rowsHeight(rows))).toBeNull()
    expect(rowAt([], 0)).toBeNull()
  })
  it('visibleRows gives the rows any part of which shows', () => {
    for (const [a, b] of [[0, 300], [301, 640], [5000, 5001]] as const) expect(visibleRows(rows, a, b)).toEqual(rows.filter((r) => r.top < b && r.top + r.height > a))
    expect(visibleRows(rows, 1e6, 2e6)).toEqual([])
  })
  it('rowOfTrack: a track’s own row, or the closed group it is folded into', () => {
    const g = [track('c1', 'caption'), track('c2', 'caption'), track('v', 'video')]
    expect(rowOfTrack(buildRows(g, opts()), 1)).toMatchObject({ kind: 'group', id: CAPTIONS_GROUP })
    expect(rowOfTrack(buildRows(g, opts({ open: new Set([CAPTIONS_GROUP]) })), 1)).toMatchObject({ kind: 'track', track: 1 })
  })
})

describe('trackTag and soundOff', () => {
  it('counts each kind from the back of the file', () => {
    const t = [track('a', 'video'), track('b', 'audio'), track('c', 'video'), track('d', 'caption'), track('e', 'audio')]
    expect(t.map((_, i) => trackTag(t, i))).toEqual(['V1', 'A1', 'V2', 'C1', 'A2'])
  })
  it('a sound is off when muted, or when another track is on solo', () => {
    const t = [track('a', 'audio'), track('b', 'audio', { solo: true }), track('c', 'audio', { solo: true, muted: true })]
    expect(t.map((x) => soundOff(t, x))).toEqual([true, false, true])
    expect(soundOff([t[0]!], t[0]!)).toBe(false)
  })
})

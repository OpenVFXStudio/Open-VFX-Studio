// The Captions panel's plans: every one is a batch the core takes, and says what it does to the lines around.
import { describe, expect, it } from 'vitest'
import * as P from '@ovs/project'
import type { CaptionItem, Plan, Sequence, Track } from '@ovs/project'
import { joinLine, joined, lineAt, linesOf, lineTime, matches, parseTime, placeFor, replaceIn, retime, setText, splitLine } from '../src/words/lines'
import { HUMAN } from '../src/store'
import { refused } from './publicOps'

const cap = (id: string, start: number, duration: number, text: string): CaptionItem => ({ id, type: 'caption', start, version: 1, duration, text, style: 'default' })
const track = (id: string, items: Track['items'], o: Partial<Track> = {}): Track => ({ id, kind: 'caption', name: id, muted: false, items, ...o })
const seqOf = (...tracks: Track[]): Sequence => ({ ...P.createProject('T').sequence, id: 's', tracks })
const seq = seqOf(track('K', [cap('a', 0, 60, 'Hello there, world'), cap('b', 60, 30, 'second line'), cap('c', 120, 30, '세 번째 줄')]), track('E', [cap('e', 30, 60, 'Other')]))
const line = (id: string, s = seq) => linesOf(s.tracks, null).find((l) => l.id === id)!
function run(s: Sequence, plan: Plan | null) {
  if (!plan) throw new Error('no plan')
  expect(refused(plan.ops)).toBeNull()
  const { project } = P.createProject('T')
  const done = P.applyOps({ project: { ...project, sequenceIds: ['s'], mainSequence: 's' }, sequences: new Map([['s', s]]) }, plan.ops, HUMAN, new Map())
  if (!done.ok) throw new Error(done.error.message)
  return linesOf(done.state.sequences.get('s')!.tracks, null).map((l) => `${l.start}-${l.end} ${l.text}`)
}

describe('the lines', () => {
  it('of one track, or of all by time', () => {
    expect(linesOf(seq.tracks, 'K').map((l) => l.id)).toEqual(['a', 'b', 'c'])
    expect(linesOf(seq.tracks, null).map((l) => l.id)).toEqual(['a', 'e', 'b', 'c'])
  })
  it('the one at a frame, and between two the one before', () => {
    const lines = linesOf(seq.tracks, 'K')
    expect([0, 59, 60, 100, 120, 500].map((f) => lineAt(lines, f))).toEqual([0, 0, 1, 1, 2, 2])
    expect(lineAt([], 5)).toBe(-1)
    const later = linesOf(seqOf(track('K', [cap('a', 10, 5, 'x')])).tracks, null)
    expect(lineAt(later, 3)).toBe(-1)
  })
})

describe('plans', () => {
  it('text: nothing to do when it is the same; a locked track stops it', () => {
    expect(setText(seq, line('a'), 'Hello there, world').ops).toEqual([])
    expect(run(seq, setText(seq, line('a'), 'New'))[0]).toBe('0-60 New')
    const s = seqOf(track('K', seq.tracks[0]!.items, { locked: true }))
    expect(setText(s, line('a', s), 'New')).toEqual({ ops: [], stopped: { why: 'locked', track: 'K' } })
  })
  it('times: shorter, longer, past the old end, and held by the neighbours', () => {
    expect(run(seq, retime(seq, line('b'), 70, 100))).toContain('70-100 second line')
    expect(run(seq, retime(seq, line('b'), 95, 110))).toContain('95-110 second line')
    const held = retime(seq, line('b'), 50, 130)
    expect(held.stopped).toEqual({ why: 'collision', track: 'K' })
    expect(run(seq, held)).toContain('60-120 second line')
    expect(run(seq, retime(seq, line('c'), 119, 119))).toContain('119-120 세 번째 줄')
  })
  it('split shares the time by what is said on each side', () => {
    const plan = splitLine(seq, line('a'), 12, 'r')
    expect(run(seq, plan)).toEqual(expect.arrayContaining(['0-40 Hello there,', '40-60 world']))
    expect(splitLine(seq, line('a'), 0)).toBeNull()
    expect(splitLine(seq, line('a'), 99)).toBeNull()
  })
  it('words with times: they go along with a move, stay where they are said through the rest, and say where a line is cut', () => {
    const word = (text: string, start: number, end: number) => ({ text, start, end })
    const k = { ...cap('a', 10, 50, 'One two three.'), words: [word('One', 0, 10), word(' two', 12, 20), word(' three.', 30, 45)] }
    const s = seqOf(track('K', [k, cap('b', 70, 20, 'Four five')]))
    /** Each word with the frame of the timeline it is said at. */
    const said = (plan: Plan | null) => {
      const { project } = P.createProject('T')
      const done = P.applyOps({ project: { ...project, sequenceIds: ['s'], mainSequence: 's' }, sequences: new Map([['s', s]]) }, plan!.ops, HUMAN, new Map())
      if (!done.ok) throw new Error(done.error.message)
      return linesOf(done.state.sequences.get('s')!.tracks, null).map((l) => `${l.start}-${l.end} ${(l.item.words ?? []).map((w) => `${w.text}@${l.start + w.start}`).join('')}`)
    }
    expect(said(retime(s, line('a', s), 0, 50))[0]).toBe('0-50 One@0 two@12 three.@30')
    expect(said(retime(s, line('a', s), 5, 60))[0]).toBe('5-60 One@10 two@22 three.@40')
    expect(said(splitLine(s, line('a', s), 8, 'r'))).toEqual(['10-40 One@10 two@22', '40-60 three.@40', '70-90 '])
    expect(said(splitLine(s, line('a', s), 1, 'r')).slice(0, 2)).toEqual(['10-13 O@10', '13-60 ne@10 two@22 three.@40'])
    expect(said(joinLine(s, line('a', s)))).toEqual(['10-90 One@10 two@22 three.@40 Four@70 five@80'])
  })
  it('join takes in the next line and the gap before it', () => {
    expect(run(seq, joinLine(seq, line('b')))).toContain('60-150 second line 세 번째 줄')
    expect(joinLine(seq, line('c')).ops).toEqual([])
    expect(joined('こんにちは', '世界')).toBe('こんにちは世界')
    expect(joined('안녕', '세상')).toBe('안녕 세상')
  })
  it('a new line goes where there is room', () => {
    const t = seq.tracks[0]!
    expect(placeFor(t, 95, 30)).toEqual({ start: 95, duration: 25 })
    expect(placeFor(t, 70, 30)).toEqual({ start: 90, duration: 30 })
    expect(placeFor(t, 10, 30)).toBeNull()
    expect(placeFor(t, 400, 30)).toEqual({ start: 400, duration: 60 })
  })
  it('replace: every place in every line, and signs are plain signs', () => {
    const got = replaceIn(seq, linesOf(seq.tracks, null), { text: 'l', exact: false }, 'L')
    expect(got.lines).toBe(2)
    expect(run(seq, got)).toEqual(expect.arrayContaining(['0-60 HeLLo there, worLd', '60-90 second Line']))
    const s = seqOf(track('K', [cap('a', 0, 9, 'cost: $5 (a.b)')]))
    expect(run(s, replaceIn(s, linesOf(s.tracks, null), { text: '(a.b)', exact: true }, '$&'))).toEqual(['0-9 cost: $5 $&'])
    expect(replaceIn(s, linesOf(s.tracks, null), { text: '', exact: true }, 'x').ops).toEqual([])
    expect(matches('abAB', { text: 'ab', exact: false })).toEqual([[0, 2], [2, 4]])
  })
})

describe('times', () => {
  it('as typed', () => {
    expect(['12.5', '1:02.5', '0:01:02:10', ' 3 ', '1,5'].map((t) => parseTime(t, 30))).toEqual([375, 1875, 1870, 90, 45])
    expect(['', 'x', '1:', '-3', '1:2:3:4:5'].map((t) => parseTime(t, 30))).toEqual([null, null, null, null, null])
  })
  it('as shown, and back to the same frame', () => {
    expect([0, 375, 1875, 30 * 3661].map((f) => lineTime(f, 30))).toEqual(['0:00.00', '0:12.50', '1:02.50', '1:01:01.00'])
    for (const fps of [24, 29.97, 30, 60]) for (let f = 0; f < 4000; f += 37) expect(parseTime(lineTime(f, fps), fps)).toBe(f)
  })
})

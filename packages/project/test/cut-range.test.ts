// Cutting frames out: hand-made cases, the shared ones (conformance/plan/cut-cases.json, which the Rust twin passes too),
// and random ones held to what a cut promises.
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { describe, expect, it } from 'vitest'
import { applyOps, cutParts, cutRanges, itemEnd, mergeRanges, type Item, type Sequence } from '../src/index.js'
import { runCutCase, type CutCase } from './cut-kit.js'
import { applied, cap, clip, commented, human, idMaker, marked, marks, notes, scene, sequence, stateOf, track, view } from './plan-kit.js'

const cut = (seq: Sequence, ranges: [number, number][], tracks?: string[]) => {
  const plan = cutRanges(stateOf(seq), 'q1', ranges.map(([start, end]) => ({ start, end })), { newId: idMaker(), ...(tracks ? { tracks } : {}) })
  return { ...plan, seq: applied(seq, plan) }
}

describe('cutRanges', () => {
  it('trims what reaches over an edge, deletes what is inside, cuts in two what lies across, and closes the gap', () => {
    const seq = sequence(
      track('v1', 'video', [clip('a', 0, 30), clip('b', 30, 60), clip('c', 60, 90)]),
      track('v2', 'video', [scene('s', 40, 50), scene('w', 10, 80)]),
      track('a1', 'audio', [clip('m', 0, 200, { asset: 'song' })]),
      track('k', 'caption', [cap('x', 40, 50), cap('y', 70, 80)]),
    )
    // w overlaps s on v2 above, so they go on tracks of their own.
    seq.tracks[1]!.items = [scene('w', 10, 80)]
    const got = cut(seq, [[40, 50]])
    expect(got.stopped).toBeUndefined()
    expect(view(got.seq)).toEqual({ v1: 'a 0-30, b 30-40, i-1 40-50, c 50-80', v2: 'w 10-40, i-2 40-70', a1: 'm 0-40, i-3 40-190', k: 'y 60-70' })
    // The source goes on after the cut where it would have been.
    expect(got.seq.tracks[2]!.items[1]).toMatchObject({ in: 150 })
  })

  it('a caption across the cut stays one line and gets shorter', () => {
    const seq = sequence(track('v1', 'video', [clip('a', 0, 100)]), track('k', 'caption', [cap('x', 10, 90), cap('y', 90, 95)]))
    expect(view(cut(seq, [[40, 60]]).seq)).toEqual({ v1: 'a 0-40, i-1 40-80', k: 'x 10-70, y 70-75' })
  })

  it('several ranges, in any order, touching ones as one', () => {
    const seq = sequence(track('v1', 'video', [clip('a', 0, 100)]))
    expect(view(cut(seq, [[60, 70], [10, 15], [15, 20]]).seq)).toEqual({ v1: 'a 0-10, i-2 10-50, i-1 50-80' })
    expect(mergeRanges([{ start: 5, end: 5 }, { start: 9, end: 12 }, { start: -4, end: 2 }])).toEqual([{ start: 0, end: 2 }, { start: 9, end: 12 }])
  })

  it('leaves the tracks it does not go through, and does not wait for them', () => {
    const seq = sequence(track('v1', 'video', [clip('a', 0, 30), clip('b', 30, 60)]), track('a1', 'audio', [clip('m', 0, 90, { asset: 'song' })], { ripple: false }), track('a2', 'audio', [clip('n', 20, 50)], { locked: true }))
    const got = cut(seq, [[10, 20]])
    expect(got.stopped).toBeUndefined()
    expect(view(got.seq)).toEqual({ v1: 'a 0-10, i-1 10-20, b 20-50', a1: 'm 0-90', a2: 'n 20-50' })
    // Named, it is cut whatever it follows; one left out stays.
    expect(view(cut(seq, [[10, 20]], ['a1']).seq)).toEqual({ v1: 'a 0-30, b 30-60', a1: 'm 0-10, i-1 10-80', a2: 'n 20-50' })
  })

  it('takes markers and comments along, those inside to the cut', () => {
    const seq = commented(marked(sequence(track('v1', 'video', [clip('a', 0, 100)])), 5, 45, 80), 30, 55, 70)
    const got = cut(seq, [[40, 60]]).seq
    expect([marks(got), notes(got)]).toEqual([[5, 40, 60], [30, 40, 50]])
  })

  it('cuts a clip together with its copy, and not at all when the copy is on a locked track', () => {
    const make = (locked: boolean) => sequence(track('v1', 'video', [clip('a', 0, 100)]), track('v2', 'video', [clip('copy', 0, 100, { linkedTo: 'a' })], locked ? { locked } : {}))
    expect(view(cut(make(false), [[40, 60]]).seq)).toEqual({ v1: 'a 0-40, i-1 40-80', v2: 'copy 0-40, i-1-copy 40-80' })
    expect(cut(make(true), [[40, 60]])).toMatchObject({ ops: [], stopped: { why: 'locked', track: 'v2' } })
  })

  it('says beforehand what goes', () => {
    const seq = sequence(track('v1', 'video', [clip('a', 0, 30), clip('b', 30, 60), clip('c', 60, 90)]), track('v2', 'video', [clip('z', 70, 80)]), track('a1', 'audio', [clip('m', 0, 90)], { ripple: false }), track('k', 'caption', [cap('x', 30, 50)], { locked: true }))
    expect(cutParts(seq, [{ start: 20, end: 60 }])).toEqual([
      { track: 'v1', whole: 1, part: 1, state: 'cut' },
      { track: 'a1', whole: 0, part: 1, state: 'stays' },
      { track: 'k', whole: 1, part: 0, state: 'locked' },
    ])
  })
})

describe('cut cases', () => {
  const cases = JSON.parse(readFileSync(fileURLToPath(new URL('../../../conformance/plan/cut-cases.json', import.meta.url)), 'utf8')) as CutCase[]
  for (const { expect: want, ...input } of cases) it(input.name, () => expect(runCutCase(input)).toStrictEqual(want))
})

describe('random cuts', () => {
  const rand = (seed: number) => () => {
    seed = (seed + 0x6d2b79f5) | 0
    let t = Math.imul(seed ^ (seed >>> 15), 1 | seed)
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296
  }
  it.each(Array.from({ length: Number(process.env.PLAN_RUNS ?? 200) }, (_, i) => i))('seed %i: every frame left shows what it showed', (seed) => {
    const r = rand(seed)
    const int = (lo: number, hi: number) => lo + Math.floor(r() * (hi - lo + 1))
    const fill = (id: string, make: (id: string, start: number, end: number) => Item) => {
      const items: Item[] = []
      for (let at = int(0, 10), n = 0; at < 120; n++) {
        const end = at + int(2, 40)
        items.push(make(`${id}${n}`, at, end))
        at = end + (r() < 0.5 ? 0 : int(1, 20))
      }
      return items
    }
    const seq = sequence(
      track('v1', 'video', fill('p', clip)),
      track('v2', 'video', fill('s', (id, a, b) => scene(id, a, b, int(0, 9)))),
      track('a1', 'audio', fill('q', clip), r() < 0.3 ? { ripple: false } : {}),
      track('k', 'caption', fill('k', cap)),
    )
    const ranges = Array.from({ length: int(1, 3) }, () => { const start = int(0, 130); return { start, end: start + int(1, 30) } })
    const plan = cutRanges(stateOf(seq), 'q1', ranges, { newId: idMaker() })
    const done = applyOps(stateOf(seq), plan.ops, human, new Map())
    if (!done.ok) throw new Error(done.error.message)
    const after = done.state.sequences.get('q1')!
    const gone = mergeRanges(ranges)
    /** What a track shows at a frame: the source, and the frame of it. */
    const shows = (s: Sequence, row: number, f: number) => {
      const i = s.tracks[row]!.items.find((x) => x.start <= f && itemEnd(x) > f)
      return !i ? null : i.type === 'caption' ? i.text : i.type === 'clip' ? `clip ${i.in + f - i.start}` : i.type === 'scene' ? `scene ${(i.in ?? 0) + f - i.start}` : i.type
    }
    seq.tracks.forEach((t, row) => {
      let now = 0
      for (let f = 0; f < 200; f++) {
        if (t.ripple === false) expect(shows(after, row, f)).toBe(shows(seq, row, f))
        else if (!gone.some((g) => f >= g.start && f < g.end)) expect(shows(after, row, now++), `${t.id} at ${f}`).toBe(shows(seq, row, f))
      }
    })
    // One undo step brings everything back.
    const back = applyOps(done.state, done.inverse, human, new Map())
    if (!back.ok) throw new Error(back.error.message)
    expect(view(back.state.sequences.get('q1')!)).toEqual(view(seq))
  })
})

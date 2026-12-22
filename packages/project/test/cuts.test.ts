import { describe, expect, it } from 'vitest'
import { applyOps, createProject, cutLook, cutProgress, heldFrames, rampGain, rampOpacity, schemaVersion, sequenceCuts, sequenceEdges, type ClipItem, type Item, type Op, type OpState, type Sequence, type Transition } from '../src/index.js'
import { resolveTimeline, type Layer } from '../src/resolve.js'
import { layerPagePropsAt, layerValuesAt } from '../src/values.js'

const T = { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 }
const human = { kind: 'human' as const, name: 'josh' }

function clip(id: string, start: number, from: number, to: number, over: Partial<ClipItem> = {}): ClipItem {
  return { id, type: 'clip', asset: 'a1', start, in: from, out: to, volumeDb: 0, transform: { ...T }, version: 1, ...over }
}
const cross = (to: string, over: Partial<Transition> = {}): Transition => ({ to, kind: 'dissolve', length: 20, ...over })

/** Clips on V1 of a project with one 300-frame video with sound. */
function world(items: Item[], more: Partial<Sequence['tracks'][number]>[] = []): OpState {
  const { project, sequence } = createProject('Cuts', { fps: 30 })
  sequence.id = 'q1'
  project.assets.a1 = { id: 'a1', path: 'media/a1.mp4', kind: 'video', durationFrames: 300, srcFps: 30, width: 1920, height: 1080, hasAudio: true, vfr: false, proxy: null, meta: {} }
  sequence.tracks = [
    { id: 'v1', kind: 'video', name: 'V1', muted: false, items },
    ...more.map((t, i) => ({ id: `t${i}`, kind: 'video' as const, name: 'V', muted: false, items: [], ...t })),
  ]
  return { project, sequences: new Map([[sequence.id, sequence]]) }
}
const seqOf = (s: OpState): Sequence => [...s.sequences.values()][0]!
const layers = (s: OpState, range = { start: 0, end: 10000 }): Layer[] => resolveTimeline(s.project, s.sequences, seqOf(s).id, range)
const spans = (ls: Layer[], kind: Layer['kind'] = 'video') => ls.filter((l) => l.kind === kind).map((l) => [l.itemId, l.start, l.end, l.cut?.side ?? null])
function run(s: OpState, ops: Op[]): OpState {
  const r = applyOps(s, ops, human, new Map())
  if (!r.ok) throw new Error(r.error.message)
  return r.state
}
const cuts = (s: OpState) => [...sequenceCuts(seqOf(s)).values()].map((c) => [c.from.id, c.to.id, c.start, c.at, c.end])

/** c1 [0,100) of 50..150, c2 [100,200) of 100..200, a 20 frame dissolve between. */
const pair = (over: Partial<Transition> = {}) => world([clip('c1', 0, 50, 150, { transition: cross('c2', over) }), clip('c2', 100, 100, 200)])

describe('which cuts play', () => {
  it('lies centred on the cut, starts at it or ends at it', () => {
    expect(cuts(pair())).toEqual([['c1', 'c2', 90, 100, 110]])
    expect(cuts(pair({ length: 15 }))).toEqual([['c1', 'c2', 93, 100, 108]])
    expect(cuts(pair({ align: 'start' }))).toEqual([['c1', 'c2', 100, 100, 120]])
    expect(cuts(pair({ align: 'end' }))).toEqual([['c1', 'c2', 80, 100, 100]])
  })

  it('waits while the two do not touch, and plays again when they do', () => {
    const seq = seqOf(pair()).id
    const apart = run(pair(), [{ op: 'moveItem', sequence: seq, item: 'c2', start: 130 }])
    expect(cuts(apart)).toEqual([])
    expect(cuts(run(apart, [{ op: 'moveItem', sequence: seq, item: 'c2', start: 100 }]))).toEqual([['c1', 'c2', 90, 100, 110]])
    expect(cuts(run(pair(), [{ op: 'deleteItem', sequence: seq, item: 'c2' }]))).toEqual([])
  })

  it('is shortened by clips too short for it', () => {
    const s = world([clip('a', 0, 0, 40, { transition: cross('b', { length: 60 }) }), clip('b', 40, 0, 20, { transition: cross('c') }), clip('c', 60, 0, 40)])
    // b is 20 long with one at each end: 10 frames of it each.
    expect(cuts(s)).toEqual([['a', 'b', 10, 40, 50], ['b', 'c', 50, 60, 70]])
  })

  it('goes with the piece whose end it is on when a clip is split', () => {
    const seq = seqOf(pair()).id
    const left = run(pair(), [{ op: 'splitItem', sequence: seq, item: 'c1', at: 50, rightId: 'c1b' }])
    expect(cuts(left)).toEqual([['c1b', 'c2', 90, 100, 110]])
    const right = run(pair(), [{ op: 'splitItem', sequence: seq, item: 'c2', at: 150, rightId: 'c2b' }])
    expect(cuts(right)).toEqual([['c1', 'c2', 90, 100, 110]])
  })
})

describe('fades', () => {
  it('stay with their edge when a clip is split', () => {
    const s = world([clip('c1', 0, 0, 100, { fadeIn: 10, fadeOut: 20 })])
    const items = seqOf(run(s, [{ op: 'splitItem', sequence: seqOf(s).id, item: 'c1', at: 50, rightId: 'r' }])).tracks[0]!.items as ClipItem[]
    expect(items.map((c) => [c.id, c.fadeIn, c.fadeOut])).toEqual([['c1', 10, undefined], ['r', undefined, 20]])
  })

  it('make the picture come in from nothing and go to nothing, and the sound with it', () => {
    const [video, audio] = layers(world([clip('c1', 0, 0, 100, { fadeIn: 10, fadeOut: 20 })]))
    expect([0, 5, 10, 50, 80, 99].map((f) => layerValuesAt(video!, f).opacity)).toEqual([0, 0.5, 1, 1, 0.95, 0])
    expect([0, 5, 10, 80, 90, 100].map((f) => rampGain(audio!.ramps, f))).toEqual([0, 0.5, 1, 1, 0.5, 0])
    expect(layerValuesAt(audio!, 5).volumeDb).toBe(0)
  })

  it('wait while a transition plays at that edge', () => {
    const s = world([clip('c1', 0, 50, 150, { transition: cross('c2'), fadeOut: 10 }), clip('c2', 100, 100, 200, { fadeIn: 10, fadeOut: 10 })])
    const e = sequenceEdges(seqOf(s))
    expect([e.get('c1')!.fadeOut, e.get('c2')!.fadeIn, e.get('c2')!.fadeOut]).toEqual([undefined, undefined, 10])
  })
})

describe('resolving a transition', () => {
  it('draws each clip as it is up to the window and as a side in it', () => {
    const ls = layers(pair())
    expect(spans(ls)).toEqual([['c1', 0, 90, null], ['c1', 90, 110, 'from'], ['c2', 90, 110, 'to'], ['c2', 110, 200, null]])
    expect(ls.map((l) => l.z)).toEqual(ls.map((_, i) => i))
    const to = ls.find((l) => l.cut?.side === 'to')!
    // c2 shows source 100 at 100, so 90 at 90: the footage before its in point.
    expect((to.source as { inSec: number }).inSec).toBe(3)
    expect(to.hold).toBeUndefined()
  })

  it('crosses the sound over the same frames', () => {
    const audio = layers(pair()).filter((l) => l.kind === 'audio')
    expect(audio.map((l) => [l.itemId, l.start, l.end, l.ramps])).toEqual([
      ['c1', 0, 110, [{ start: 90, end: 110, dir: 'out', cross: true }]],
      ['c2', 90, 200, [{ start: 90, end: 110, dir: 'in', cross: true }]],
    ])
    expect(layers(pair({ sound: false })).filter((l) => l.kind === 'audio').map((l) => [l.start, l.end, l.ramps])).toEqual([[0, 100, undefined], [100, 200, undefined]])
  })

  it('holds the edge picture where there is no more footage, and the sound ends with it', () => {
    const s = world([clip('c1', 0, 200, 300, { transition: cross('c2') }), clip('c2', 100, 4, 104)])
    const ls = layers(s)
    expect(ls.filter((l) => l.kind === 'video').map((l) => l.hold)).toEqual([undefined, { from: 0, to: 300 }, { from: 0, to: 300 }, undefined])
    expect(ls.filter((l) => l.kind === 'audio').map((l) => [l.start, l.end])).toEqual([[0, 100], [96, 200]])
    expect(heldFrames(s.project, sequenceCuts(seqOf(s)).get('c1')!)).toEqual({ from: 10, to: 6 })
  })

  it('takes a reversed clip and a slowed one past their edges the way they play', () => {
    const s = world([
      clip('c1', 0, 0, 100, { speed: -1, speedFrom: 100, duration: 100, transition: cross('c2') }),
      clip('c2', 100, 100, 150, { speed: 0.5, speedFrom: 100, duration: 100 }),
    ])
    const [, from, to] = layers(s).filter((l) => l.kind === 'video')
    expect([from!.speed!.cut, to!.speed!.cut]).toEqual([90, -10])
    // The reversed clip ends at source 0: it stands still. The slowed one shows 95 on.
    expect([from!.hold, to!.hold]).toEqual([{ from: 0, to: 300 }, undefined])
    expect((to!.source as { inSec: number }).inSec).toBe(95 / 30)
  })

  it('takes a Subject on top copy along', () => {
    const s = world([clip('c1', 0, 50, 150, { transition: cross('c2') }), clip('c2', 100, 100, 200)], [{ items: [clip('k', 0, 50, 150, { linkedTo: 'c1', audio: false })] }])
    const k = layers(s).filter((l) => l.itemId === 'k')
    expect(k.map((l) => [l.start, l.end, l.cut?.id, l.cut?.side])).toEqual([[0, 90, undefined, undefined], [90, 110, 'k', 'from']])
  })

  it('leaves a project without transitions as it was', () => {
    const plain = layers(world([clip('c1', 0, 50, 150), clip('c2', 100, 100, 200)]))
    expect(plain.some((l) => 'cut' in l || 'hold' in l || 'ramps' in l)).toBe(false)
    expect(schemaVersion([seqOf(world([clip('c1', 0, 0, 10)]))])).toBe(1)
    expect(schemaVersion([seqOf(pair())])).toBe(3)
    expect(schemaVersion([seqOf(world([clip('c1', 0, 0, 10, { fadeIn: 3 })]))])).toBe(3)
    for (const color of [{ liftR: 0 }, { curve: [[0, 0], [1, 1]] as [number, number][] }, { lut: 'luts/a.cube' }]) expect(schemaVersion([seqOf(world([clip('c1', 0, 0, 10, { color })]))])).toBe(3)
  })
})

describe('the looks', () => {
  it('starts near the first picture and ends near the second', () => {
    expect(cutProgress({ start: 90, end: 110 }, 90)).toBe(0.025)
    expect(cutLook('dissolve', undefined, 0.25)).toEqual({ how: 'mix', mix: 0.25, from: 1, to: 1 })
    expect(cutLook('dip', { color: '#ff0000' }, 0.5)).toEqual({ how: 'mix', mix: 1, from: 1, to: 1, wash: { color: '#ff0000', amount: 1 } })
    expect(cutLook('push', undefined, 0.5)).toEqual({ how: 'strip', direction: 'left', shift: 0.5, blur: 0 })
    expect(cutLook('wipe', { direction: 'up', softness: 50 }, 1)).toEqual({ how: 'wipe', direction: 'up', edge: 1.5, soft: 0.5 })
  })

  it('leaves both pictures to a transition page', () => {
    const page = 'effects/ink.html'
    const s = world([clip('c1', 0, 50, 150, { transition: cross('c2', { kind: page, settings: { tint: '#ff0000', progress: 5 } }) }), clip('c2', 100, 100, 200, { effects: [{ id: 'e1', effect: 'effects/glow.html', on: true, settings: { amount: 2 } }] })])
    const [from, to] = ['from', 'to'].map((side) => layers(s).find((l) => l.cut?.side === side)!)
    const own = { id: 'transition', effect: page, on: true, settings: { tint: '#ff0000', progress: 5 } }
    expect(from!.pages).toEqual([own])
    expect(to!.pages!.map((p) => p.effect)).toEqual(['effects/glow.html', page])
    // Its clip's frame 0 is found from the key time, so the part of the clip inside the window carries it.
    expect(from!.keyFrom).toBe(140)
    expect(layerPagePropsAt(from!, 90)).toEqual([{ tint: '#ff0000', progress: 0.025, side: 'from' }])
    expect(layerPagePropsAt(to!, 109)).toEqual([{ amount: 2 }, { tint: '#ff0000', progress: 0.975, side: 'to' }])
    expect(cutLook(page, undefined, 0.5)).toEqual({ how: 'over' })
    // Outside the window the clips run their own pages only.
    expect(layers(s).filter((l) => !l.cut && l.kind === 'video').map((l) => l.pages?.length)).toEqual([undefined, 1])
  })

  it('never blurs a whip past its two pictures', () => {
    for (let p = 0; p <= 1; p += 0.01) {
      const l = cutLook('whip', { blur: 100 }, p)
      if (l.how === 'strip') expect(3 * l.blur).toBeLessThanOrEqual(Math.min(l.shift, 1 - l.shift) + 1e-9)
    }
  })

  it('scales a zoom about the middle of the frame', () => {
    const s = world([clip('c1', 0, 50, 150, { transform: { ...T, x: 100, anchorX: 40 }, transition: cross('c2', { kind: 'zoom', settings: { amount: 100 } }) }), clip('c2', 100, 100, 200)])
    const from = layers(s).find((l) => l.cut?.side === 'from')!
    const v = layerValuesAt(from, 109)
    const k = 1 + 0.975 * 0.975
    expect(v.scale).toBeCloseTo(k, 12)
    expect(v.x).toBeCloseTo(100 * k + 40 * (k - 1), 9)
  })

  it('keeps two sounds together about as loud as one', () => {
    const out = [{ start: 0, end: 10, dir: 'out' as const, cross: true as const }]
    const into = [{ start: 0, end: 10, dir: 'in' as const, cross: true as const }]
    for (let f = 0; f <= 10; f++) {
      const power = rampGain(out, f) ** 2 + rampGain(into, f) ** 2
      expect(power).toBeGreaterThanOrEqual(0.99)
      expect(power).toBeLessThan(1.2)
    }
    expect(rampOpacity(undefined, 5)).toBe(1)
  })
})

describe('setting one', () => {
  it('sets and removes a transition and fades as one step each, with undo', () => {
    const s = world([clip('c1', 0, 50, 150), clip('c2', 100, 100, 200)])
    const op: Op = { op: 'setItem', sequence: seqOf(s).id, item: 'c1', patch: { transition: cross('c2'), fadeIn: 12 } }
    const r = applyOps(s, [op], human, new Map())
    if (!r.ok) throw new Error(r.error.message)
    expect(cuts(r.state)).toEqual([['c1', 'c2', 90, 100, 110]])
    const back = seqOf(run(r.state, r.inverse)).tracks[0]!.items[0]!
    expect('transition' in back || 'fadeIn' in back).toBe(false)
    const off = seqOf(run(r.state, [{ ...op, patch: { transition: null, fadeIn: null } } as Op])).tracks[0]!.items[0]!
    expect('transition' in off || 'fadeIn' in off).toBe(false)
  })

  it('refuses a kind, a setting or an item it cannot be on', () => {
    const s = world([clip('c1', 0, 50, 150), clip('c2', 100, 100, 200)])
    const said = (transition: unknown, item = 'c1') => {
      const r = applyOps(s, [{ op: 'setItem', sequence: seqOf(s).id, item, patch: { transition } } as Op], human, new Map())
      return r.ok ? 'ok' : r.error.message
    }
    expect(said({ to: 'c2', kind: 'swirl', length: 5 })).toMatch(/dissolve, dip, push/)
    expect(said({ to: 'c2', kind: 'push', length: 5, settings: { direction: 'north' } })).toMatch(/direction must be one of/)
    expect(said({ to: 'c2', kind: 'dissolve', length: 5, settings: { color: '#000000' } })).toMatch(/dissolve has no setting color/)
    expect(said({ to: 'c1', kind: 'dissolve', length: 5 })).toMatch(/another item/)
    expect(said({ to: 'c2', kind: 'dissolve', length: 0 })).toMatch(/length/)
  })
})

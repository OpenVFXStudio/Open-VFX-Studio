import { describe, expect, it } from 'vitest'
import { applyOps, schemaVersion, TrackSchema, type Actor, type Op, type OpState, type Sequence } from '../src/index.js'
import { resolveTimeline } from '../src/resolve.js'
import { duckDb, ducksDb, mixMatrix, panMatrix, toneOf, withoutNoise } from '../src/sound.js'
import levelCases from '../../../conformance/sound/levels.json' with { type: 'json' }
import { runLevelsCase, type LevelsCase } from './conformance-runner.js'

const josh: Actor = { kind: 'human', name: 'josh' }
const TR = { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 }
const clip = (id: string, asset: string) => ({ id, type: 'clip' as const, asset, start: 0, version: 1, in: 0, out: 30, volumeDb: 0, transform: { ...TR } })
const asset = (id: string, kind: 'video' | 'audio') => ({ id, path: `media/${id}`, kind, durationFrames: 300, srcFps: 30, width: 1920, height: 1080, hasAudio: true, vfr: false, proxy: null, meta: {} })

function state(): OpState {
  const main: Sequence = {
    id: 'q',
    name: 'Main',
    tracks: [
      { id: 'v', kind: 'video', name: 'V1', muted: false, items: [clip('c', 'pic')] },
      { id: 'a', kind: 'audio', name: 'A1', muted: false, items: [clip('m', 'song')] },
      { id: 'n', kind: 'video', name: 'V2', muted: false, items: [{ id: 'nest', type: 'sequence', start: 0, version: 1, sequence: 'in', in: 0, out: 30 }] },
    ],
    markers: [],
    comments: [],
  }
  const inner: Sequence = { id: 'in', name: 'Inner', tracks: [{ id: 'ia', kind: 'audio', name: 'A1', muted: false, items: [clip('i', 'song')] }], markers: [], comments: [] }
  return {
    project: { schema: 1, id: 'p', name: 'P', fps: 30, width: 1920, height: 1080, sampleRate: 48000, mainSequence: 'q', sequenceIds: ['q', 'in'], assets: { pic: asset('pic', 'video'), song: asset('song', 'audio') }, settings: { loudnessLufs: -14 } },
    sequences: new Map([
      ['q', main],
      ['in', inner],
    ]),
  }
}
const done = (st: OpState, ops: Op[]) => {
  const r = applyOps(st, ops, josh, new Map())
  if (!r.ok) throw new Error(r.error.message)
  return r
}
const layersOf = (st: OpState) => resolveTimeline(st.project, st.sequences, 'q', { start: 0, end: 30 })
const mixOf = (st: OpState, id: string) => layersOf(st).find((l) => l.itemId === id && l.kind === 'audio')?.mix

describe('ducking', () => {
  const duck = { by: 9, fade: 0.4 }
  const set = (st: OpState, sequence: string, track: string, v: unknown) => done(st, [{ op: 'setTrack', sequence, track, patch: { duck: v } } as Op])
  const ducksOf = (st: OpState, id: string) => layersOf(st).find((l) => l.itemId === id && l.kind === 'audio')?.ducks

  it('is one block of a track, replaced whole and taken off with null', () => {
    const a = set(state(), 'q', 'a', { ...duck, under: ['v'] })
    expect(a.state.sequences.get('q')!.tracks[1]!.duck).toStrictEqual({ ...duck, under: ['v'] })
    expect(schemaVersion(a.state.sequences.values())).toBe(3)
    expect(set(a.state, 'q', 'a', duck).state.sequences.get('q')!.tracks[1]!.duck).toStrictEqual(duck)
    expect('duck' in set(a.state, 'q', 'a', null).state.sequences.get('q')!.tracks[1]!).toBe(false)
  })

  it('is known to every sound that passes the track, in the time of its sequence', () => {
    const st = set(set(state(), 'q', 'n', duck).state, 'in', 'ia', duck).state
    expect(ducksOf(st, 'i')).toStrictEqual([{ sequence: 'in', track: 'ia', shift: 0 }, { sequence: 'q', track: 'n', shift: 0 }])
    expect(ducksOf(st, 'm')).toBeUndefined()
    expect(layersOf(state()).some((l) => 'ducks' in l)).toBe(false)
  })

  it('follows its line between the points and is nothing outside them', () => {
    const line = [[10, 0], [20, -9], [30, -9], [50, 0]] as const
    expect([0, 10, 15, 20, 25, 40, 50, 99].map((f) => duckDb(line, f))).toStrictEqual([0, 0, -4.5, -9, -9, -4.5, 0, 0].map((v) => v + 0))
    expect(duckDb([], 5)).toBe(0)
    expect(ducksDb([{ sequence: 'q', track: 'a', shift: 100 }, { sequence: 'in', track: 'b', shift: 0 }], (s) => (s === 'q' ? line : undefined), 115)).toBe(-4.5)
  })
})

describe("a clip's own sound settings", () => {
  const set = (st: OpState, sound: unknown) => done(st, [{ op: 'setItem', sequence: 'q', item: 'm', patch: { sound } } as Op])
  const soundOf = (st: OpState) => (st.sequences.get('q')!.tracks[1]!.items[0] as { sound?: object }).sound

  it('merges a patch in; 0 and null take a setting off, and no block is left empty', () => {
    const a = set(state(), { pan: -0.5, low: 3, even: 0 })
    expect(soundOf(a.state)).toStrictEqual({ pan: -0.5, low: 3 })
    const b = set(a.state, { low: 0, denoise: 1 })
    expect(soundOf(b.state)).toStrictEqual({ pan: -0.5, denoise: 1 })
    expect(soundOf(set(b.state, { pan: null, denoise: 0 }).state)).toBeUndefined()
    expect(soundOf(set(b.state, null).state)).toBeUndefined()
    const undone = applyOps(b.state, b.inverse, josh, new Map())
    expect(undone.ok && soundOf(undone.state)).toStrictEqual({ pan: -0.5, low: 3 })
  })

  it("takes a model's cleaned sound as an amount, of everyone or of the main voice alone", () => {
    const a = set(state(), { clean: 0.8, oneVoice: true })
    expect(soundOf(a.state)).toStrictEqual({ clean: 0.8, oneVoice: true })
    expect(soundOf(set(a.state, { oneVoice: false }).state)).toStrictEqual({ clean: 0.8 })
    expect(toneOf({ clean: 0.8, oneVoice: true, denoise: 0.2 })).toStrictEqual({ denoise: 0.2, clean: 0.8, oneVoice: true })
    // Whose voice to keep says nothing without an amount.
    expect(toneOf({ oneVoice: true })).toBeUndefined()
    expect(withoutNoise({ low: 1, denoise: 0.2, clean: 0.8, oneVoice: true })).toStrictEqual({ low: 1 })
  })

  it('refuses settings out of range, and a block of another kind', () => {
    for (const sound of [{ clean: 1.1 }, { oneVoice: 1 }, { pan: 1.1 }, { low: 12.5 }, { high: -13 }, { even: 1.1 }, { denoise: -0.1 }, { mid: '3' }, 3, []])
      expect(applyOps(state(), [{ op: 'setItem', sequence: 'q', item: 'm', patch: { sound } } as never], josh, new Map()).ok, JSON.stringify(sound)).toBe(false)
  })

  it('a pan is the first strip the sound passes, the rest its tone; the picture has neither', () => {
    const st = done(state(), [
      { op: 'setTrack', sequence: 'q', track: 'v', patch: { volumeDb: -3 } },
      { op: 'setItem', sequence: 'q', item: 'c', patch: { sound: { pan: 1, clarity: 0.5 } } },
    ]).state
    const [picture, sound] = layersOf(st)
    expect(picture).not.toHaveProperty('tone')
    expect(sound).toMatchObject({ mix: [{ pan: 1 }, { volumeDb: -3 }], tone: { clarity: 0.5 } })
    expect(layersOf(state()).some((l) => 'tone' in l || 'mix' in l)).toBe(false)
  })

  it('a project that uses one is written with version 3', () => {
    expect(schemaVersion(state().sequences.values())).toBe(1)
    expect(schemaVersion(set(state(), { low: 1 }).state.sequences.values())).toBe(3)
  })
})

describe('track and master levels', () => {
  it('a track takes a volume and a pan; 0 and null are stored as absent', () => {
    const r = done(state(), [{ op: 'setTrack', sequence: 'q', track: 'a', patch: { volumeDb: -6, pan: 0.5 } }])
    expect(r.state.sequences.get('q')!.tracks[1]).toMatchObject({ volumeDb: -6, pan: 0.5 })
    expect(r.inverse).toEqual([{ op: 'setTrack', sequence: 'q', track: 'a', patch: { volumeDb: null, pan: null } }])
    const back = done(r.state, [{ op: 'setTrack', sequence: 'q', track: 'a', patch: { volumeDb: 0, pan: null } }])
    expect(back.state.sequences.get('q')).toStrictEqual(state().sequences.get('q'))
  })

  it('refuses levels out of range', () => {
    for (const patch of [{ volumeDb: 12.5 }, { volumeDb: -61 }, { pan: 1.1 }, { pan: -1.1 }, { volumeDb: 'x' }] as never[])
      expect(applyOps(state(), [{ op: 'setTrack', sequence: 'q', track: 'a', patch }], josh, new Map()).ok).toBe(false)
    expect(TrackSchema.safeParse({ id: 'a', kind: 'audio', name: 'A', muted: false, items: [], volumeDb: null }).success).toBe(false)
  })

  it('setLoudness sets how loud the export is; null leaves the mix as it is', () => {
    const r = done(state(), [{ op: 'setLoudness', lufs: -23 }])
    expect(r.state.project.settings).toEqual({ loudnessLufs: -23 })
    expect(r.inverse).toEqual([{ op: 'setLoudness', lufs: -14 }])
    const as = done(r.state, [{ op: 'setLoudness', lufs: null }])
    expect(as.state.project.settings).toEqual({ loudnessLufs: -14, asMixed: true })
    expect(as.inverse).toEqual([{ op: 'setLoudness', lufs: -23 }])
    expect(done(as.state, as.inverse).state.project.settings).toEqual({ loudnessLufs: -23 })
    expect(applyOps(state(), [{ op: 'setLoudness', lufs: -5 }], josh, new Map()).ok).toBe(false)
  })
  it('setMaster sets the sequence master, and its inverse puts back what was there', () => {
    const r = done(state(), [{ op: 'setMaster', sequence: 'q', volumeDb: -3 }])
    expect(r.state.sequences.get('q')!.masterDb).toBe(-3)
    expect(r.inverse).toEqual([{ op: 'setMaster', sequence: 'q', volumeDb: null }])
    expect(r.dirtySequences).toEqual(['q'])
    const off = done(r.state, [{ op: 'setMaster', sequence: 'q', volumeDb: 0 }])
    expect('masterDb' in off.state.sequences.get('q')!).toBe(false)
    expect(off.inverse).toEqual([{ op: 'setMaster', sequence: 'q', volumeDb: -3 }])
    expect(applyOps(state(), [{ op: 'setMaster', sequence: 'q', volumeDb: 40 }], josh, new Map()).ok).toBe(false)
  })

  it('a project that uses them is written with schema 3, and one that does not as before', () => {
    const v = (ops: Op[]) => schemaVersion(done(state(), ops).state.sequences.values())
    expect(schemaVersion(state().sequences.values())).toBe(1)
    expect(v([{ op: 'setTrack', sequence: 'q', track: 'a', patch: { pan: -0.1 } }])).toBe(3)
    expect(v([{ op: 'setMaster', sequence: 'q', volumeDb: 2 }])).toBe(3)
  })
})

describe('the strips a sound passes', () => {
  it('a layer has no mix when no strip changes it', () => {
    for (const l of layersOf(state())) expect('mix' in l).toBe(false)
  })

  it('from its own track out to the master, on sound layers only', () => {
    const st = done(state(), [
      { op: 'setTrack', sequence: 'q', track: 'v', patch: { volumeDb: -4 } },
      { op: 'setTrack', sequence: 'q', track: 'n', patch: { pan: -1 } },
      { op: 'setTrack', sequence: 'in', track: 'ia', patch: { volumeDb: 3 } },
      { op: 'setMaster', sequence: 'q', volumeDb: -2 },
      { op: 'setMaster', sequence: 'in', volumeDb: 1 },
    ]).state
    expect(mixOf(st, 'c')).toEqual([{ volumeDb: -4 }, { volumeDb: -2 }])
    expect(mixOf(st, 'm')).toEqual([{ volumeDb: -2 }])
    expect(mixOf(st, 'i')).toEqual([{ volumeDb: 3 }, { volumeDb: 1 }, { pan: -1 }, { volumeDb: -2 }])
    expect(layersOf(st).filter((l) => l.kind === 'video').every((l) => !('mix' in l))).toBe(true)
  })

  it('pans as a stereo balance that keeps the far side: the StereoPanner rule', () => {
    expect(panMatrix(0)).toEqual([1, 0, 0, 1])
    const left = panMatrix(-1) // everything on the left
    expect(left.map((x) => Math.round(x * 1e6) / 1e6 + 0)).toEqual([1, 1, 0, 0])
    const half = panMatrix(0.5)
    expect(half[0]).toBeCloseTo(Math.SQRT1_2)
    expect(half[2]).toBeCloseTo(Math.SQRT1_2)
    expect(half[3]).toBe(1)
  })

  it('works a chain of strips out to one matrix', () => {
    expect(mixMatrix([{ volumeDb: -20 }, { volumeDb: 20 }]).map((x) => Math.round(x * 1e9) / 1e9)).toEqual([1, 0, 0, 1])
    // Hard right, then hard left: all of it ends on the left.
    const m = mixMatrix([{ pan: 1 }, { pan: -1 }])
    expect(m[0]).toBeCloseTo(1)
    expect(m[1]).toBeCloseTo(1)
    expect(m[2]).toBeCloseTo(0)
    expect(m[3]).toBeCloseTo(0)
  })
})

describe('conformance/sound/levels.json (the render is measured against it)', () => {
  for (const { expect: want, ...c } of levelCases as unknown as LevelsCase[]) it(c.name, () => expect(runLevelsCase(c)).toStrictEqual(want))
})

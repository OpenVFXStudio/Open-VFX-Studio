// Spec 2026-12-22-pro-editor-design, stage 1: track fields, moving and removing tracks, locked tracks, linked clips,
// marker colours and solo.
import { describe, expect, it } from 'vitest'
import { applyOps, createProject, DEFAULT_TRANSFORM, History, SequenceSchema, type Actor, type Asset, type Locks, type Op, type OpState, type Sequence } from '../src/index.js'
import { resolveTimeline } from '../src/resolve.js'

const human: Actor = { kind: 'human', name: 'josh' }
const agent: Actor = { kind: 'agent', name: 'claude' }
const asset = (id: string): Asset => ({ id, path: `media/${id}.mp4`, kind: 'video', durationFrames: 300, srcFps: 30, width: 1920, height: 1080, hasAudio: true, vfr: false, proxy: null, meta: {} })
const clip = (id: string, start: number, inF: number, out: number) => ({ id, type: 'clip' as const, asset: 'a1', start, in: inF, out, volumeDb: 0, transform: DEFAULT_TRANSFORM })

/** Tracks v1 (c1 0-90), a1 (s1 0-90), cc (t1 0-30); `run` records what it applies in a history. */
function setup() {
  const { project, sequence } = createProject('Demo')
  project.assets.a1 = asset('a1')
  const ids = ['v1', 'a1', 'cc']
  sequence.tracks.forEach((t, i) => (t.id = ids[i]!))
  const seq = sequence.id
  let state: OpState = { project, sequences: new Map([[seq, sequence]]) }
  const h = new History()
  const apply = (ops: Op[], actor: Actor = human, locks: Locks = new Map()) => {
    const r = applyOps(state, ops, actor, locks)
    if (r.ok) state = r.state
    return r
  }
  const run = (ops: Op[], actor: Actor = human) => {
    const r = apply(ops, actor)
    if (!r.ok) throw new Error(r.error.message)
    return h.record({ actor, runId: null, description: 'x', ops, inverse: r.inverse, touched: r.touched })
  }
  const version = (id: string) => sequence$().tracks.flatMap((t) => t.items).find((i) => i.id === id)?.version
  /** Undoes one entry as the core does: planned with the state, recorded, marked. */
  const undo = (entryId: string) => {
    const plan = h.undoPlan({ entryId }, version, state)
    if (plan.conflicts.length > 0) return { conflicts: plan.conflicts }
    const r = apply(plan.ops)
    if (!r.ok) throw new Error(r.error.message)
    const e = h.record({ actor: human, runId: null, description: 'undo', ops: plan.ops, inverse: r.inverse, touched: r.touched, undoOf: { entryId } })
    h.markUndone({ entryId })
    return { conflicts: [], id: e.id }
  }
  const sequence$ = (): Sequence => state.sequences.get(seq)!
  run([
    { op: 'addItem', sequence: seq, track: 'v1', item: clip('c1', 0, 0, 90) },
    { op: 'addItem', sequence: seq, track: 'a1', item: clip('s1', 0, 0, 90) },
    { op: 'addItem', sequence: seq, track: 'cc', item: { id: 't1', type: 'caption', start: 0, duration: 30, text: 'hi', style: 'default' } },
  ])
  return {
    seq, h, apply, run, undo,
    get s() { return sequence$() },
    get state() { return state },
    order: () => sequence$().tracks.map((t) => t.id),
    track: (id: string) => sequence$().tracks.find((t) => t.id === id)!,
    err: (op: unknown, actor = human) => {
      const r = apply([op as Op], actor)
      return r.ok ? null : r.error
    },
  }
}
/** The sequence without item versions (they only climb). */
const plain = (s: Sequence) => JSON.parse(JSON.stringify(s, (k, v) => (k === 'version' ? undefined : v)))

describe('setTrack fields', () => {
  it('sets each field, stores false and null as absent, and its inverse restores exactly the keys it changed', () => {
    const s = setup()
    const before = plain(s.s)
    const patch = { name: 'Host', locked: true, solo: true, ripple: false, height: 60, color: '#12abEF', group: 'Talk' }
    const e = s.run([{ op: 'setTrack', sequence: s.seq, track: 'v1', patch }])
    expect(s.track('v1')).toMatchObject(patch)
    expect(e.inverse).toEqual([{ op: 'setTrack', sequence: s.seq, track: 'v1', patch: { name: 'V1', locked: false, solo: false, ripple: true, height: null, color: null, group: null } }])
    s.apply(e.inverse)
    expect(plain(s.s)).toStrictEqual(before)
    expect(Object.keys(s.track('v1')).sort()).toEqual(['id', 'items', 'kind', 'muted', 'name'])
  })

  it('refuses an empty patch, an unknown key and bad values', () => {
    const s = setup()
    const code = (patch: unknown) => s.err({ op: 'setTrack', sequence: s.seq, track: 'v1', patch })?.code
    for (const p of [{}, { kind: 'audio' }, { items: [] }, { locked: 1 }, { solo: null }, { ripple: null }, { ripple: 0 }, { muted: null }, { name: null }, { height: 23 }, { height: 201 }, { height: 40.5 }, { color: 'red' }, { color: '#fff' }, { group: '' }, { group: 'x'.repeat(61) }])
      expect(code(p), JSON.stringify(p)).toBe('Invalid')
    for (const p of [{ height: 24 }, { height: 200 }, { group: 'x'.repeat(60) }]) expect(code(p)).toBeUndefined()
  })

  it('old sequences read as they are; a stored false is refused', () => {
    const s = setup()
    const old = JSON.parse(JSON.stringify(s.s))
    expect(SequenceSchema.parse(old)).toStrictEqual(old)
    old.tracks[0].locked = false
    expect(SequenceSchema.safeParse(old).success).toBe(false)
  })

  it('a track follows ripples unless ripple is false; a stored true is refused', () => {
    const s = setup()
    s.run([{ op: 'setTrack', sequence: s.seq, track: 'a1', patch: { ripple: false } }])
    expect(SequenceSchema.parse(JSON.parse(JSON.stringify(s.s))).tracks[1]!.ripple).toBe(false)
    s.run([{ op: 'setTrack', sequence: s.seq, track: 'a1', patch: { ripple: true } }])
    expect(s.track('a1')).not.toHaveProperty('ripple')
    const old = JSON.parse(JSON.stringify(s.s))
    old.tracks[1].ripple = true
    expect(SequenceSchema.safeParse(old).success).toBe(false)
  })
})

describe('moveTrack and removeTrack', () => {
  it('moves to the index it has after the move; past the end is the end', () => {
    const s = setup()
    s.apply([{ op: 'moveTrack', sequence: s.seq, track: 'v1', index: 1 }])
    expect(s.order()).toEqual(['a1', 'v1', 'cc'])
    s.apply([{ op: 'moveTrack', sequence: s.seq, track: 'a1', index: 9 }])
    expect(s.order()).toEqual(['v1', 'cc', 'a1'])
    for (const index of [-1, 0.5, undefined, '1']) expect(s.err({ op: 'moveTrack', sequence: s.seq, track: 'v1', index })?.code).toBe('Invalid')
    expect(s.err({ op: 'moveTrack', sequence: s.seq, track: 'zz', index: 0 })?.code).toBe('NotFound')
  })

  it('removes a track with its items; undo brings back every field, item and place', () => {
    const s = setup()
    s.run([{ op: 'setTrack', sequence: s.seq, track: 'a1', patch: { muted: true, solo: true, ripple: false, height: 80, color: '#112233', group: 'g' } }])
    const before = plain(s.s)
    const e = s.run([{ op: 'removeTrack', sequence: s.seq, track: 'a1' }])
    expect(s.order()).toEqual(['v1', 'cc'])
    expect(e.touched).toEqual({})
    const u = s.undo(e.id)
    expect(plain(s.s)).toStrictEqual(before)
    // and the undo can be undone (redo)
    s.undo(u.id!)
    expect(s.order()).toEqual(['v1', 'cc'])
  })

  it('refuses a track with a clip someone else holds', () => {
    const s = setup()
    const r = s.apply([{ op: 'removeTrack', sequence: s.seq, track: 'v1' }], human, new Map([['c1', agent]]))
    expect(r.ok ? null : r.error).toMatchObject({ code: 'Locked', item: 'c1' })
    expect(s.order()).toEqual(['v1', 'a1', 'cc'])
  })

  it('refuses the id of a track removed earlier in the batch', () => {
    const s = setup()
    expect(s.apply([{ op: 'removeTrack', sequence: s.seq, track: 'cc' }, { op: 'addTrack', sequence: s.seq, kind: 'caption', name: 'CC', id: 'cc' }]).ok).toBe(false)
  })

  it('undo finds the place after other tracks were removed, moved or added', () => {
    const add = (id: string): Op => ({ op: 'addTrack', sequence: '', kind: 'video', name: id, id })
    const start = () => {
      const s = setup()
      s.run([add('x'), add('y')].map((o) => ({ ...o, sequence: s.seq }) as Op)) // v1 a1 cc x y
      return s
    }
    // removed: the track before it is gone, the one after it is there
    let s = start()
    let e = s.run([{ op: 'removeTrack', sequence: s.seq, track: 'a1' }], agent)
    s.run([{ op: 'removeTrack', sequence: s.seq, track: 'v1' }])
    s.undo(e.id)
    expect(s.order()).toEqual(['a1', 'cc', 'x', 'y'])
    // both neighbours gone: the index, clamped
    s = start()
    e = s.run([{ op: 'removeTrack', sequence: s.seq, track: 'x' }], agent)
    s.run([{ op: 'removeTrack', sequence: s.seq, track: 'cc' }, { op: 'removeTrack', sequence: s.seq, track: 'y' }])
    s.undo(e.id)
    expect(s.order()).toEqual(['v1', 'a1', 'x'])
    // moved: another track went to the front since
    s = start()
    e = s.run([{ op: 'moveTrack', sequence: s.seq, track: 'x', index: 0 }], agent) // x v1 a1 cc y
    s.run([{ op: 'moveTrack', sequence: s.seq, track: 'y', index: 0 }]) // y x v1 a1 cc
    s.undo(e.id)
    expect(s.order()).toEqual(['y', 'v1', 'a1', 'cc', 'x'])
  })

  it('undoing an added track someone has put items on, or changed, is a conflict', () => {
    const s = setup()
    const e = s.run([{ op: 'addTrack', sequence: s.seq, kind: 'video', name: 'New', id: 'n' }], agent)
    s.run([{ op: 'addItem', sequence: s.seq, track: 'n', item: clip('mine', 0, 0, 10) }])
    expect(s.undo(e.id).conflicts).toEqual(['track:n'])
    const e2 = s.run([{ op: 'addTrack', sequence: s.seq, kind: 'video', name: 'New', id: 'm' }], agent)
    s.run([{ op: 'setTrack', sequence: s.seq, track: 'm', patch: { name: 'Mine' } }])
    expect(s.undo(e2.id).conflicts).toEqual(['track:m'])
  })

  it('undo steps back through edits of one track, a deletion between them', () => {
    const s = setup()
    const states = [plain(s.s)]
    const entries = [
      [{ op: 'setTrack', sequence: s.seq, track: 'v1', patch: { name: 'One' } }],
      [{ op: 'moveItem', sequence: s.seq, item: 'c1', start: 20 }],
      [{ op: 'setTrack', sequence: s.seq, track: 'v1', patch: { name: 'Two', color: '#ffffff' } }],
      [{ op: 'moveTrack', sequence: s.seq, track: 'v1', index: 2 }],
      [{ op: 'removeTrack', sequence: s.seq, track: 'v1' }],
    ].map((ops) => {
      const e = s.run(ops as Op[])
      states.push(plain(s.s))
      return e
    })
    states.pop()
    for (const e of entries.reverse()) {
      expect(s.undo(e.id).conflicts).toEqual([])
      expect(plain(s.s)).toStrictEqual(states.pop())
    }
  })

  it('undo of one field leaves another that someone set since', () => {
    const s = setup()
    const e = s.run([{ op: 'setTrack', sequence: s.seq, track: 'v1', patch: { color: '#000000' } }], agent)
    s.run([{ op: 'setTrack', sequence: s.seq, track: 'v1', patch: { height: 90 } }])
    expect(s.undo(e.id).conflicts).toEqual([])
    expect(s.track('v1').color).toBeUndefined()
    expect(s.track('v1').height).toBe(90)
  })

  it('an item whose track is gone is a conflict, not a failed undo', () => {
    const s = setup()
    const e = s.run([{ op: 'deleteItem', sequence: s.seq, item: 'c1' }], agent)
    s.run([{ op: 'removeTrack', sequence: s.seq, track: 'v1' }])
    expect(s.undo(e.id).conflicts).toEqual(['c1'])
  })
})

describe('a locked track', () => {
  const locked = () => {
    const s = setup()
    s.run([
      { op: 'addTrack', sequence: s.seq, kind: 'video', name: 'V2', id: 'v2' },
      { op: 'addItem', sequence: s.seq, track: 'v2', item: clip('c2', 100, 0, 30) },
      { op: 'setTrack', sequence: s.seq, track: 'v1', patch: { locked: true } },
    ])
    return s
  }

  it('refuses every edit of its items with Locked and says what to do', () => {
    const s = locked()
    const it = { sequence: s.seq, item: 'c1' }
    for (const op of [
      { op: 'addItem', sequence: s.seq, track: 'v1', item: clip('n', 200, 0, 10) },
      { op: 'moveItem', ...it, start: 5 },
      { op: 'moveItem', ...it, start: 0, track: 'v2' },
      { op: 'moveItem', sequence: s.seq, item: 'c2', start: 100, track: 'v1' },
      { op: 'trimItem', ...it, edge: 'end', to: 50 },
      { op: 'splitItem', ...it, at: 50 },
      { op: 'deleteItem', ...it },
      { op: 'setItem', ...it, patch: { volumeDb: -3 } },
      { op: 'removeTrack', sequence: s.seq, track: 'v1' },
    ]) expect(s.err(op), op.op).toEqual({ code: 'Locked', message: `op 0 (${op.op}): track V1 (v1) is locked: unlock it with setTrack {locked: false} first` })
    expect(s.err({ op: 'moveTrack', sequence: s.seq, track: 'v1', index: 1 })).toBeNull()
    expect(s.err({ op: 'setTrack', sequence: s.seq, track: 'v1', patch: { name: 'Still' } })).toBeNull()
  })

  it('refuses an edit whose mirror lands on a copy there', () => {
    const s = setup()
    s.run([
      { op: 'addTrack', sequence: s.seq, kind: 'video', name: 'Top', id: 'top' },
      { op: 'addItem', sequence: s.seq, track: 'top', item: { ...clip('copy', 0, 0, 90), linkedTo: 'c1', audio: false } },
      { op: 'setTrack', sequence: s.seq, track: 'top', patch: { locked: true } },
    ])
    expect(s.err({ op: 'setItem', sequence: s.seq, item: 'c1', patch: { transform: { x: 5 } } })?.code).toBe('Locked')
    expect(s.err({ op: 'splitItem', sequence: s.seq, item: 'c1', at: 40 })?.code).toBe('Locked')
    expect(s.err({ op: 'setItem', sequence: s.seq, item: 'c1', patch: { volumeDb: -3 } })).toBeNull()
  })

  it('does not stop an undo', () => {
    const s = setup()
    const e = s.run([{ op: 'moveItem', sequence: s.seq, item: 'c1', start: 40 }])
    s.run([{ op: 'setTrack', sequence: s.seq, track: 'v1', patch: { locked: true } }])
    expect(s.undo(e.id).conflicts).toEqual([])
    expect(s.track('v1').items[0]!.start).toBe(0)
  })

  it('added locked, it can be undone', () => {
    const s = setup()
    const e = s.run([{ op: 'addTrack', sequence: s.seq, kind: 'audio', name: 'A9', id: 'a9', patch: { locked: true, color: '#010203' } }])
    expect(s.track('a9')).toMatchObject({ locked: true, color: '#010203' })
    expect(s.undo(e.id).conflicts).toEqual([])
    expect(s.order()).toEqual(['v1', 'a1', 'cc'])
  })
})

describe('linked clips', () => {
  it('both halves of a pair split at one frame make two pairs', () => {
    const s = setup()
    s.apply(['c1', 's1'].map((item) => ({ op: 'setItem', sequence: s.seq, item, patch: { link: 'L' } })))
    s.apply([{ op: 'splitItem', sequence: s.seq, item: 'c1', at: 30, rightId: 'c1r' }, { op: 'splitItem', sequence: s.seq, item: 's1', at: 30, rightId: 's1r' }])
    const link = (id: string) => (s.s.tracks.flatMap((t) => t.items).find((i) => i.id === id) as { link?: string }).link
    expect(['c1', 's1', 'c1r', 's1r'].map(link)).toEqual(['L', 'L', 'L@30', 'L@30'])
    s.apply([{ op: 'setItem', sequence: s.seq, item: 'c1', patch: { link: null } }])
    expect('link' in s.track('v1').items[0]!).toBe(false)
    expect(s.err({ op: 'setItem', sequence: s.seq, item: 't1', patch: { link: 'L' } })?.code).toBe('Invalid')
  })
})

describe('setMarker', () => {
  it('sets each field; undo steps back; a marker someone changed since is a conflict', () => {
    const s = setup()
    const add = s.run([{ op: 'addMarker', sequence: s.seq, marker: { id: 'm', at: 5, label: 'a', kind: 'marker', color: '#00ff00' } }], agent)
    const e = s.run([{ op: 'setMarker', sequence: s.seq, marker: 'm', patch: { at: 9, label: 'b', kind: 'chapter', color: null } }], agent)
    expect(s.s.markers).toEqual([{ id: 'm', at: 9, label: 'b', kind: 'chapter' }])
    expect(e.inverse).toEqual([{ op: 'setMarker', sequence: s.seq, marker: 'm', patch: { at: 5, label: 'a', kind: 'marker', color: '#00ff00' } }])
    const mine = s.run([{ op: 'setMarker', sequence: s.seq, marker: 'm', patch: { label: 'mine' } }])
    expect(s.undo(e.id).conflicts).toEqual(['marker:m'])
    expect(s.undo(add.id).conflicts).toEqual(['marker:m'])
    s.undo(mine.id)
    expect(s.undo(e.id).conflicts).toEqual([])
    expect(s.s.markers).toEqual([{ id: 'm', at: 5, label: 'a', kind: 'marker', color: '#00ff00' }])
    for (const patch of [{}, { id: 'x' }, { at: -1 }, { at: 1.5 }, { color: 'red' }, { kind: 'x' }, { label: null }]) expect(s.err({ op: 'setMarker', sequence: s.seq, marker: 'm', patch })?.code, JSON.stringify(patch)).toBe('Invalid')
    expect(s.err({ op: 'setMarker', sequence: s.seq, marker: 'zz', patch: { at: 1 } })?.code).toBe('NotFound')
  })

  it('undo puts a removed marker back when others were removed since', () => {
    const s = setup()
    s.run(['a', 'b', 'c'].map((id, at) => ({ op: 'addMarker', sequence: s.seq, marker: { id, at, label: id, kind: 'marker' } }) as Op))
    const e = s.run([{ op: 'removeMarker', sequence: s.seq, marker: 'c' }], agent)
    s.run([{ op: 'removeMarker', sequence: s.seq, marker: 'a' }])
    expect(s.undo(e.id).conflicts).toEqual([])
    expect(s.s.markers.map((m) => m.id)).toEqual(['b', 'c'])
  })
})

describe('solo', () => {
  const heard = (s: ReturnType<typeof setup>, seq = s.seq) => resolveTimeline(s.state.project, s.state.sequences, seq, { start: 0, end: 90 }).map((l) => `${l.kind}:${l.itemId}`)
  const solo = (s: ReturnType<typeof setup>, track: string, sequence = s.seq) => s.run([{ op: 'setTrack', sequence, track, patch: { solo: true } }])

  it('only solo tracks are heard; pictures stay; a muted solo track stays off', () => {
    const s = setup()
    expect(heard(s)).toEqual(['video:c1', 'audio:c1', 'audio:s1', 'caption:t1'])
    solo(s, 'a1')
    expect(heard(s)).toEqual(['video:c1', 'audio:s1', 'caption:t1'])
    solo(s, 'v1')
    expect(heard(s)).toEqual(['video:c1', 'audio:c1', 'audio:s1', 'caption:t1'])
    s.run([{ op: 'setTrack', sequence: s.seq, track: 'a1', patch: { muted: true } }])
    expect(heard(s)).toEqual(['video:c1', 'audio:c1', 'caption:t1'])
  })

  it('counts per sequence: a nested one follows its own, and is silent with the track it is on', () => {
    const s = setup()
    s.run([
      { op: 'addSequence', sequence: { id: 'in', name: 'In', tracks: [{ id: 'iv', kind: 'video', name: 'V', muted: false, items: [] }, { id: 'ia', kind: 'audio', name: 'A', muted: false, items: [] }], markers: [], comments: [] } },
      { op: 'addItem', sequence: 'in', track: 'iv', item: clip('n1', 0, 0, 30) },
      { op: 'addItem', sequence: 'in', track: 'ia', item: clip('n2', 0, 0, 30) },
      { op: 'addTrack', sequence: s.seq, kind: 'video', name: 'N', id: 'n' },
      { op: 'addItem', sequence: s.seq, track: 'n', item: { id: 'nest', type: 'sequence', sequence: 'in', start: 0, in: 0, out: 30 } },
    ])
    const nested = () => heard(s).filter((x) => /:n[12]$/.test(x))
    expect(nested()).toEqual(['video:n1', 'audio:n1', 'audio:n2'])
    solo(s, 'ia', 'in')
    expect(nested()).toEqual(['video:n1', 'audio:n2'])
    solo(s, 'a1')
    expect(nested()).toEqual(['video:n1'])
    solo(s, 'n')
    expect(nested()).toEqual(['video:n1', 'audio:n2'])
  })
})

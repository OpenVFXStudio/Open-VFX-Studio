import { describe, expect, it } from 'vitest'
import {
  applyOps,
  withIds,
  createProject,
  DEFAULT_TRANSFORM,
  type Actor,
  type Asset,
  type ClipItem,
  type Item,
  type Locks,
  type Op,
  type OpState,
  type Sequence,
  clipSpeedMap,
  itemEnd,
  keyTime,
  roomAfter,
  withSpeed,
} from '../src/index.js'

const human: Actor = { kind: 'human', name: 'josh' }
const agent: Actor = { kind: 'agent', name: 'claude' }
const noLocks: Locks = new Map()

function asset(id: string, durationFrames: number): Asset {
  return {
    id,
    path: `media/${id}.mp4`,
    kind: 'video',
    durationFrames,
    srcFps: 30,
    width: 1920,
    height: 1080,
    hasAudio: true,
    vfr: false,
    proxy: null,
    meta: {},
  }
}

function clip(id: string, start: number, inF: number, out: number, assetId = 'a1') {
  return {
    id,
    type: 'clip' as const,
    asset: assetId,
    start,
    in: inF,
    out,
    volumeDb: 0,
    transform: DEFAULT_TRANSFORM,
  }
}

function setup() {
  const { project, sequence } = createProject('Demo')
  project.assets.a1 = asset('a1', 300)
  const state: OpState = { project, sequences: new Map([[sequence.id, sequence]]) }
  const seq = sequence.id
  const v1 = sequence.tracks[0]!.id
  const cc = sequence.tracks[2]!.id
  return { state, seq, v1, cc }
}

/** setup() plus two clips: c1 [0,30) and c2 [30,60) on V1, both version 1. */
function withTwoClips() {
  const s = setup()
  const r = applyOps(
    s.state,
    [
      { op: 'addItem', sequence: s.seq, track: s.v1, item: clip('c1', 0, 0, 30) },
      { op: 'addItem', sequence: s.seq, track: s.v1, item: clip('c2', 30, 30, 60) },
    ],
    human,
    noLocks,
  )
  if (!r.ok) throw new Error(r.error.message)
  return { ...s, state: r.state }
}

function ok(r: ReturnType<typeof applyOps>) {
  if (!r.ok) throw new Error(`expected ok, got ${r.error.code}: ${r.error.message}`)
  return r
}

function items(state: OpState, seq: string, track: string): Item[] {
  return state.sequences.get(seq)!.tracks.find((t) => t.id === track)!.items
}

function find(state: OpState, seq: string, id: string): Item | undefined {
  for (const t of state.sequences.get(seq)!.tracks) {
    const it = t.items.find((i) => i.id === id)
    if (it) return it
  }
  return undefined
}

describe('versions', () => {
  it('moveItem with the current version succeeds and bumps the version; a stale expect is rejected', () => {
    const { state, seq } = withTwoClips()
    expect(find(state, seq, 'c1')!.version).toBe(1)
    expect(find(state, seq, 'c2')!.version).toBe(1)

    const move: Op = { op: 'moveItem', sequence: seq, item: 'c1', start: 100, expect: 1 }
    const r1 = ok(applyOps(state, [move], human, noLocks))
    expect(find(r1.state, seq, 'c1')!.start).toBe(100)
    expect(find(r1.state, seq, 'c1')!.version).toBe(2)
    expect(r1.touched).toEqual({ c1: 2 })
    expect(r1.dirtySequences).toEqual([seq])

    const r2 = applyOps(r1.state, [move], agent, noLocks)
    expect(r2.ok).toBe(false)
    if (!r2.ok) {
      expect(r2.error.code).toBe('StaleVersion')
      expect(r2.error.item).toBe('c1')
    }
  })

  it('never mutates the input state', () => {
    const { state, seq } = withTwoClips()
    const before = structuredClone(state)
    ok(applyOps(state, [{ op: 'moveItem', sequence: seq, item: 'c1', start: 200 }], human, noLocks))
    expect(state).toStrictEqual(before)
  })
})

describe('locks', () => {
  it('a human lock rejects an agent edit but allows the same human', () => {
    const { state, seq } = withTwoClips()
    const locks: Locks = new Map([['c1', human]])
    const set: Op = { op: 'setItem', sequence: seq, item: 'c1', patch: { volumeDb: -6 } }

    const byAgent = applyOps(state, [set], agent, locks)
    expect(byAgent.ok).toBe(false)
    if (!byAgent.ok) {
      expect(byAgent.error.code).toBe('Locked')
      expect(byAgent.error.item).toBe('c1')
    }

    const byOtherHuman = applyOps(state, [set], { kind: 'human', name: 'someone-else' }, locks)
    expect(byOtherHuman.ok).toBe(false)

    const byHuman = ok(applyOps(state, [set], human, locks))
    expect((find(byHuman.state, seq, 'c1') as ClipItem).volumeDb).toBe(-6)
    expect(find(byHuman.state, seq, 'c1')!.version).toBe(2)
  })
})

describe('overlap', () => {
  it('moving onto an occupied range is rejected', () => {
    const { state, seq } = withTwoClips()
    const r = applyOps(state, [{ op: 'moveItem', sequence: seq, item: 'c1', start: 45 }], human, noLocks)
    expect(r.ok).toBe(false)
    if (!r.ok) expect(r.error.code).toBe('Overlap')
  })

  it('adding an item over an existing one is rejected, touching edges are fine', () => {
    const { state, seq, v1 } = withTwoClips()
    const bad = applyOps(state, [{ op: 'addItem', sequence: seq, track: v1, item: clip('c3', 59, 0, 10) }], human, noLocks)
    expect(bad.ok).toBe(false)
    if (!bad.ok) expect(bad.error.code).toBe('Overlap')
    const good = ok(applyOps(state, [{ op: 'addItem', sequence: seq, track: v1, item: clip('c3', 60, 0, 10) }], human, noLocks))
    expect(items(good.state, seq, v1).map((i) => i.id)).toEqual(['c1', 'c2', 'c3'])
  })

  it('keeps track items sorted by start', () => {
    const { state, seq, v1 } = setup()
    const r = ok(
      applyOps(
        state,
        [
          { op: 'addItem', sequence: seq, track: v1, item: clip('x', 100, 0, 10) },
          { op: 'addItem', sequence: seq, track: v1, item: clip('y', 0, 0, 10) },
          { op: 'addItem', sequence: seq, track: v1, item: clip('z', 50, 0, 10) },
          { op: 'moveItem', sequence: seq, item: 'x', start: 20 },
        ],
        human,
        noLocks,
      ),
    )
    expect(items(r.state, seq, v1).map((i) => i.id)).toEqual(['y', 'x', 'z'])
  })
})

describe('split', () => {
  it('splits a clip into aligned halves', () => {
    const { state, seq, v1 } = setup()
    const s1 = ok(applyOps(state, [{ op: 'addItem', sequence: seq, track: v1, item: clip('c1', 0, 0, 30) }], human, noLocks))
    const r = ok(applyOps(s1.state, [{ op: 'splitItem', sequence: seq, item: 'c1', at: 15 }], human, noLocks))
    const [left, right] = items(r.state, seq, v1) as ClipItem[]
    expect(left).toMatchObject({ id: 'c1', start: 0, in: 0, out: 15, version: 2 })
    expect(right).toMatchObject({ start: 15, in: 15, out: 30, version: 1 })
    expect(right!.id).not.toBe('c1')
    expect(r.touched).toEqual({ c1: 2, [right!.id]: 1 })
  })

  it('rejects a split not strictly inside the item', () => {
    const { state, seq } = withTwoClips()
    for (const at of [0, 30, 31]) {
      const r = applyOps(state, [{ op: 'splitItem', sequence: seq, item: 'c1', at }], human, noLocks)
      expect(r.ok).toBe(false)
      if (!r.ok) expect(r.error.code).toBe('Invalid')
    }
  })

  it('splits a caption by duration and honours a caller-chosen right id', () => {
    const { state, seq, cc } = setup()
    const s1 = ok(
      applyOps(
        state,
        [{ op: 'addItem', sequence: seq, track: cc, item: { id: 'k', type: 'caption', start: 10, duration: 20, text: 'hi', style: 'default' } }],
        human,
        noLocks,
      ),
    )
    const r = ok(applyOps(s1.state, [{ op: 'splitItem', sequence: seq, item: 'k', at: 18, rightId: 'k2' }], human, noLocks))
    expect(items(r.state, seq, cc)).toMatchObject([
      { id: 'k', start: 10, duration: 8 },
      { id: 'k2', start: 18, duration: 12, text: 'hi' },
    ])
  })
})

describe('trim', () => {
  it('rejects trimming a clip start before the source', () => {
    const { state, seq } = withTwoClips()
    const r = applyOps(state, [{ op: 'trimItem', sequence: seq, item: 'c1', edge: 'start', to: -5 }], human, noLocks)
    expect(r.ok).toBe(false)
    if (!r.ok) expect(r.error.code).toBe('Invalid')
  })

  it('rejects trimming a clip end past the asset duration', () => {
    const { state, seq, v1 } = setup()
    const s1 = ok(applyOps(state, [{ op: 'addItem', sequence: seq, track: v1, item: clip('c', 0, 250, 290) }], human, noLocks))
    const bad = applyOps(s1.state, [{ op: 'trimItem', sequence: seq, item: 'c', edge: 'end', to: 51 }], human, noLocks)
    expect(bad.ok).toBe(false)
    if (!bad.ok) expect(bad.error.code).toBe('Invalid')
    const edge = ok(applyOps(s1.state, [{ op: 'trimItem', sequence: seq, item: 'c', edge: 'end', to: 50 }], human, noLocks))
    expect(find(edge.state, seq, 'c')).toMatchObject({ start: 0, in: 250, out: 300, version: 2 })
  })

  it('keeps media aligned when trimming a clip start', () => {
    const { state, seq, v1 } = setup()
    const s1 = ok(applyOps(state, [{ op: 'addItem', sequence: seq, track: v1, item: clip('c', 100, 40, 80) }], human, noLocks))
    const later = ok(applyOps(s1.state, [{ op: 'trimItem', sequence: seq, item: 'c', edge: 'start', to: 110 }], human, noLocks))
    expect(find(later.state, seq, 'c')).toMatchObject({ start: 110, in: 50, out: 80 })
    const earlier = ok(applyOps(s1.state, [{ op: 'trimItem', sequence: seq, item: 'c', edge: 'start', to: 70 }], human, noLocks))
    expect(find(earlier.state, seq, 'c')).toMatchObject({ start: 70, in: 10, out: 80 })
  })

  it('trims scenes and captions by duration (R2)', () => {
    const { state, seq, v1 } = setup()
    const s1 = ok(
      applyOps(
        state,
        [{ op: 'addItem', sequence: seq, track: v1, item: { id: 's', type: 'scene', src: 'scenes/a.tsx', start: 10, duration: 20, props: {}, transform: DEFAULT_TRANSFORM } }],
        human,
        noLocks,
      ),
    )
    const end = ok(applyOps(s1.state, [{ op: 'trimItem', sequence: seq, item: 's', edge: 'end', to: 50 }], human, noLocks))
    expect(find(end.state, seq, 's')).toMatchObject({ start: 10, duration: 40 })
    const start = ok(applyOps(s1.state, [{ op: 'trimItem', sequence: seq, item: 's', edge: 'start', to: 5 }], human, noLocks))
    expect(find(start.state, seq, 's')).toMatchObject({ start: 5, duration: 25 })
    const empty = applyOps(s1.state, [{ op: 'trimItem', sequence: seq, item: 's', edge: 'start', to: 30 }], human, noLocks)
    expect(empty.ok).toBe(false)
    if (!empty.ok) expect(empty.error.code).toBe('Invalid')
  })

  it('a scene keeps its place in the scene: trimming the start or splitting moves its in point, which can be set', () => {
    const { state, seq, v1 } = setup()
    const s1 = ok(
      applyOps(
        state,
        [{ op: 'addItem', sequence: seq, track: v1, item: { id: 's', type: 'scene', src: 'scenes/a.tsx', start: 10, duration: 20, props: {}, transform: DEFAULT_TRANSFORM } }],
        human,
        noLocks,
      ),
    )
    // Absent means 0 and stays absent.
    expect(find(s1.state, seq, 's')).not.toHaveProperty('in')
    const later = ok(applyOps(s1.state, [{ op: 'trimItem', sequence: seq, item: 's', edge: 'start', to: 16 }], human, noLocks))
    expect(find(later.state, seq, 's')).toMatchObject({ start: 16, in: 6, duration: 14 })
    // Back before the scene's beginning: it starts at its beginning again (as before in points).
    const back = ok(applyOps(later.state, [{ op: 'trimItem', sequence: seq, item: 's', edge: 'start', to: 4 }], human, noLocks))
    expect(find(back.state, seq, 's')).toMatchObject({ start: 4, duration: 26 })
    expect(find(back.state, seq, 's')).not.toHaveProperty('in')
    const split = ok(applyOps(later.state, [{ op: 'splitItem', sequence: seq, item: 's', at: 20, rightId: 'r' }], human, noLocks))
    expect(find(split.state, seq, 's')).toMatchObject({ start: 16, in: 6, duration: 4 })
    expect(find(split.state, seq, 'r')).toMatchObject({ start: 20, in: 10, duration: 10 })
    const set = ok(applyOps(s1.state, [{ op: 'setItem', sequence: seq, item: 's', patch: { in: 45 } }], human, noLocks))
    expect(find(set.state, seq, 's')).toMatchObject({ start: 10, in: 45, duration: 20 })
    const bad = applyOps(s1.state, [{ op: 'setItem', sequence: seq, item: 's', patch: { in: -1 } }], human, noLocks)
    expect(bad.ok).toBe(false)
  })
})

describe('track kinds (R16)', () => {
  it('rejects items on tracks of the wrong kind, on add and on a track-changing move', () => {
    const { state, seq, v1, cc } = withTwoClips()
    const a1 = state.sequences.get(seq)!.tracks[1]!.id
    const caption = { id: 'k', type: 'caption' as const, start: 0, duration: 10, text: 'x', style: 'default' }
    const scene = { id: 's', type: 'scene' as const, src: 'a.tsx', start: 500, duration: 10, props: {}, transform: DEFAULT_TRANSFORM }
    const bad: Op[] = [
      { op: 'addItem', sequence: seq, track: cc, item: clip('c9', 0, 0, 10) },
      { op: 'addItem', sequence: seq, track: v1, item: { ...caption, start: 500 } },
      { op: 'addItem', sequence: seq, track: a1, item: scene },
      { op: 'moveItem', sequence: seq, item: 'c1', start: 0, track: cc },
    ]
    for (const op of bad) {
      const r = applyOps(state, [op], human, noLocks)
      expect(r.ok, JSON.stringify(op)).toBe(false)
      if (!r.ok) expect(r.error.code).toBe('Invalid')
    }
    ok(applyOps(state, [{ op: 'addItem', sequence: seq, track: cc, item: caption }], human, noLocks))
    ok(applyOps(state, [{ op: 'addItem', sequence: seq, track: v1, item: scene }], human, noLocks))
    ok(applyOps(state, [{ op: 'addItem', sequence: seq, track: a1, item: clip('c9', 0, 0, 10) }], human, noLocks))
    ok(applyOps(state, [{ op: 'moveItem', sequence: seq, item: 'c1', start: 0, track: a1 }], human, noLocks))
  })
})

describe('errors', () => {
  it('reports NotFound for a missing item, track or sequence', () => {
    const { state, seq, v1 } = withTwoClips()
    const cases: Op[] = [
      { op: 'moveItem', sequence: seq, item: 'nope', start: 0 },
      { op: 'addItem', sequence: seq, track: 'nope', item: clip('c9', 500, 0, 10) },
      { op: 'addItem', sequence: 'nope', track: v1, item: clip('c9', 500, 0, 10) },
      { op: 'addItem', sequence: seq, track: v1, item: clip('c9', 500, 0, 10, 'missing-asset') },
    ]
    for (const op of cases) {
      const r = applyOps(state, [op], human, noLocks)
      expect(r.ok, JSON.stringify(op)).toBe(false)
      if (!r.ok) expect(r.error.code).toBe('NotFound')
    }
  })

  it('a failing op in a batch of three leaves state unchanged', () => {
    const { state, seq, v1 } = withTwoClips()
    const before = structuredClone(state)
    const r = applyOps(
      state,
      [
        { op: 'moveItem', sequence: seq, item: 'c1', start: 100, expect: 1 },
        { op: 'addItem', sequence: seq, track: v1, item: clip('c3', 200, 0, 10) },
        { op: 'moveItem', sequence: seq, item: 'c2', start: 105 },
      ],
      human,
      noLocks,
    )
    expect(r.ok).toBe(false)
    if (!r.ok) expect(r.error.code).toBe('Overlap')
    expect(state).toStrictEqual(before)
  })

  it('rejects malformed ops as Invalid instead of throwing', () => {
    const { state, seq } = withTwoClips()
    const bad = [
      { op: 'moveItem', sequence: seq, item: 'c1', start: 'soon' },
      { op: 'moveItem', sequence: seq, item: 'c1', start: 1.5 },
      { op: 'setItem', sequence: seq, item: 'c1', patch: { text: 'clips have no text' } },
      { op: 'setItem', sequence: seq, item: 'c1', patch: { transform: { opacity: 2 } } },
      { op: 'explode' },
    ] as unknown as Op[]
    for (const op of bad) {
      const r = applyOps(state, [op], human, noLocks)
      expect(r.ok, JSON.stringify(op)).toBe(false)
      if (!r.ok) expect(r.error.code).toBe('Invalid')
    }
  })
})

describe('inverse', () => {
  function comment(id: string) {
    return {
      id,
      at: 10,
      region: null,
      drawing: null,
      itemIds: ['c1'],
      text: 'tighten this',
      screenshot: null,
      author: 'josh',
      status: 'pending' as const,
      resolution: null,
      createdAt: '2026-12-06T00:00:00.000Z',
    }
  }

  function base() {
    const s = withTwoClips()
    const r = ok(
      applyOps(
        s.state,
        [
          { op: 'addComment', sequence: s.seq, comment: comment('m1') },
          { op: 'addItem', sequence: s.seq, track: s.cc, item: { id: 'k', type: 'caption', start: 0, duration: 30, text: 'hello', style: 'default' } },
        ],
        human,
        noLocks,
      ),
    )
    return { ...s, state: r.state }
  }

  const nested: Sequence = { id: 'q-nested', name: 'B-roll', tracks: [], markers: [], comments: [] }

  const cases: Array<[string, (b: ReturnType<typeof base>) => Op[]]> = [
    ['addTrack', (b) => [{ op: 'addTrack', sequence: b.seq, kind: 'video', name: 'V2' }]],
    ['addItem', (b) => [{ op: 'addItem', sequence: b.seq, track: b.v1, item: clip('c3', 60, 0, 10) }]],
    ['moveItem', (b) => [{ op: 'moveItem', sequence: b.seq, item: 'c1', start: 100, expect: 1 }]],
    ['moveItem across tracks', (b) => [{ op: 'moveItem', sequence: b.seq, item: 'c2', start: 0, track: b.state.sequences.get(b.seq)!.tracks[1]!.id }]],
    ['trimItem start', (b) => [{ op: 'trimItem', sequence: b.seq, item: 'c2', edge: 'start', to: 40 }]],
    ['trimItem end', (b) => [{ op: 'trimItem', sequence: b.seq, item: 'k', edge: 'end', to: 10 }]],
    ['splitItem', (b) => [{ op: 'splitItem', sequence: b.seq, item: 'c1', at: 15 }]],
    ['deleteItem', (b) => [{ op: 'deleteItem', sequence: b.seq, item: 'c1', expect: 1 }]],
    ['setItem', (b) => [{ op: 'setItem', sequence: b.seq, item: 'c1', patch: { volumeDb: -3, transform: { x: 50 } } }]],
    ['setItem caption', (b) => [{ op: 'setItem', sequence: b.seq, item: 'k', patch: { text: 'bye', style: 'bold' } }]],
    ['addMarker', (b) => [{ op: 'addMarker', sequence: b.seq, marker: { at: 5, label: 'intro', kind: 'chapter' } }]],
    ['addComment', (b) => [{ op: 'addComment', sequence: b.seq, comment: comment('m2') }]],
    ['setComment', (b) => [{ op: 'setComment', sequence: b.seq, comment: 'm1', patch: { status: 'resolved', resolution: 'done' } }]],
    ['addAsset', () => [{ op: 'addAsset', asset: asset('a2', 90) }]],
    ['setAsset', () => [{ op: 'setAsset', asset: 'a1', patch: { proxy: 'cache/a1.mp4', missing: true } }]],
    ['addSequence', () => [{ op: 'addSequence', sequence: nested }]],
    [
      'a mixed batch touching one item repeatedly',
      (b) => [
        { op: 'moveItem', sequence: b.seq, item: 'c1', start: 100 },
        { op: 'splitItem', sequence: b.seq, item: 'c1', at: 110, rightId: 'r' },
        { op: 'trimItem', sequence: b.seq, item: 'r', edge: 'end', to: 125 },
        { op: 'deleteItem', sequence: b.seq, item: 'c2' },
        { op: 'addItem', sequence: b.seq, track: b.v1, item: clip('c4', 30, 0, 20) },
        { op: 'setItem', sequence: b.seq, item: 'c1', patch: { volumeDb: 2 } },
      ],
    ],
  ]

  cases.push([
    'a swap whose undo needs an atomic restore',
    (b) => [
      { op: 'moveItem', sequence: b.seq, item: 'c1', start: 100 },
      { op: 'moveItem', sequence: b.seq, item: 'c2', start: 0 },
      { op: 'moveItem', sequence: b.seq, item: 'c1', start: 30 },
    ],
  ])

  /** Deep copy with every item's `version` removed: versions are monotonic, so undo bumps them (R14). */
  function withoutVersions(s: OpState) {
    const copy = structuredClone(s)
    for (const q of copy.sequences.values())
      for (const t of q.tracks) for (const it of t.items) delete (it as Partial<Item>).version
    return copy
  }

  for (const [name, makeOps] of cases) {
    it(`inverse of ${name} restores a deep-equal state (versions aside)`, () => {
      const b = base()
      const before = structuredClone(b.state)
      const fwd = ok(applyOps(b.state, makeOps(b), human, noLocks))
      expect(withoutVersions(fwd.state)).not.toStrictEqual(withoutVersions(before))
      const back = ok(applyOps(fwd.state, fwd.inverse, human, noLocks))
      expect(withoutVersions(back.state)).toStrictEqual(withoutVersions(before))
      expect(b.state).toStrictEqual(before)
      // every item the undo touched moved to a higher version than it had after the batch
      for (const [id, v] of Object.entries(back.touched)) {
        const prev = fwd.touched[id] ?? find(before, b.seq, id)?.version ?? 0
        expect(v, id).toBeGreaterThan(prev)
      }
    })
  }

  it('undo bumps versions instead of restoring them, so a stale expect is still rejected (ABA, R14)', () => {
    const { state, seq } = withTwoClips()
    const fwd = ok(applyOps(state, [{ op: 'moveItem', sequence: seq, item: 'c1', start: 100 }], human, noLocks))
    expect(find(fwd.state, seq, 'c1')!.version).toBe(2)
    const undo = ok(applyOps(fwd.state, fwd.inverse, human, noLocks))
    expect(find(undo.state, seq, 'c1')).toMatchObject({ start: 0, version: 3 })
    expect(undo.touched).toEqual({ c1: 3 })
    for (const old of [1, 2]) {
      const r = applyOps(undo.state, [{ op: 'moveItem', sequence: seq, item: 'c1', start: 500, expect: old }], agent, noLocks)
      expect(r.ok).toBe(false)
      if (!r.ok) expect(r.error.code).toBe('StaleVersion')
    }
    // redo (inverse of the undo) works too and keeps climbing
    const redo = ok(applyOps(undo.state, undo.inverse, human, noLocks))
    expect(find(redo.state, seq, 'c1')).toMatchObject({ start: 100, version: 4 })
  })

  it('undo of a delete re-creates the item at snapshot version + 1 (R17)', () => {
    const { state, seq } = withTwoClips()
    const fwd = ok(applyOps(state, [{ op: 'deleteItem', sequence: seq, item: 'c1' }], human, noLocks))
    const undo = ok(applyOps(fwd.state, fwd.inverse, human, noLocks))
    expect(find(undo.state, seq, 'c1')).toMatchObject({ start: 0, version: 2 })
  })

  it('coalesces the inverse to one entry per item with expect = its final version', () => {
    const { state, seq } = withTwoClips()
    const fwd = ok(
      applyOps(
        state,
        [
          { op: 'moveItem', sequence: seq, item: 'c1', start: 100 },
          { op: 'setItem', sequence: seq, item: 'c1', patch: { volumeDb: -2 } },
          { op: 'splitItem', sequence: seq, item: 'c1', at: 110, rightId: 'r' },
        ],
        human,
        noLocks,
      ),
    )
    expect(fwd.touched).toEqual({ c1: 4, r: 1 })
    expect(fwd.inverse).toEqual([
      {
        op: 'restoreItems',
        items: [
          { sequence: seq, id: 'c1', expect: 4, put: { track: expect.any(String), item: find(state, seq, 'c1') } },
          { sequence: seq, id: 'r', expect: 1 },
        ],
      },
    ])
  })

  it('inverse item ops carry the version they expect to undo', () => {
    const { state, seq } = withTwoClips()
    const fwd = ok(applyOps(state, [{ op: 'moveItem', sequence: seq, item: 'c1', start: 100 }], human, noLocks))
    expect(fwd.inverse).toHaveLength(1)
    expect(fwd.inverse[0]).toMatchObject({ op: 'restoreItems', items: [{ id: 'c1', expect: 2 }] })
    // someone else edits c1 afterwards: the inverse must fail rather than clobber their edit
    const later = ok(applyOps(fwd.state, [{ op: 'moveItem', sequence: seq, item: 'c1', start: 200 }], agent, noLocks))
    const undo = applyOps(later.state, fwd.inverse, human, noLocks)
    expect(undo.ok).toBe(false)
    if (!undo.ok) expect(undo.error.code).toBe('StaleVersion')
  })
})

describe('performance', () => {
  function addOps(seq: string, track: string, n: number): Op[] {
    const ops: Op[] = []
    for (let i = 0; i < n; i++) ops.push({ op: 'addItem', sequence: seq, track, item: clip(`p${i}`, i * 10, 0, 10) })
    return ops
  }

  it('applies 5,000 addItem ops on one track in one call in < 1500 ms', () => {
    const { state, seq, v1 } = setup()
    const ops = addOps(seq, v1, 5000)
    const t0 = performance.now()
    const r = ok(applyOps(state, ops, human, noLocks))
    const ms = performance.now() - t0
    expect(items(r.state, seq, v1)).toHaveLength(5000)
    expect(ms).toBeLessThan(1500)
  })

  it('averages < 5 ms per call for 500 separate calls on a 5,000-item track', () => {
    const s = setup()
    let state = ok(applyOps(s.state, addOps(s.seq, s.v1, 5000), human, noLocks)).state
    const t0 = performance.now()
    for (let i = 0; i < 500; i++) {
      const id = `p${(i * 7919) % 5000}`
      const r = ok(applyOps(state, [{ op: 'setItem', sequence: s.seq, item: id, patch: { volumeDb: -(i % 10) } }], human, noLocks))
      state = r.state
    }
    const avg = (performance.now() - t0) / 500
    expect(avg).toBeLessThan(5)
  })
})

describe('restoreItems safety', () => {
  it('a put without expect (re-creating a deleted item) fails with StaleVersion if the id exists again', () => {
    const { state, seq, v1 } = withTwoClips()
    const del = ok(applyOps(state, [{ op: 'deleteItem', sequence: seq, item: 'c1' }], human, noLocks))
    const again = ok(applyOps(del.state, [{ op: 'addItem', sequence: seq, track: v1, item: clip('c1', 200, 0, 10) }], agent, noLocks))
    const r = applyOps(again.state, del.inverse, human, noLocks)
    expect(r.ok).toBe(false)
    if (!r.ok) expect(r.error).toMatchObject({ code: 'StaleVersion', item: 'c1' })
    expect(find(again.state, seq, 'c1')).toMatchObject({ start: 200, version: 1 })
  })
})

describe('context inverses', () => {
  function undoes(b: ReturnType<typeof withTwoClips>, ops: Op[]) {
    const before = structuredClone(b.state)
    const fwd = ok(applyOps(b.state, ops, human, noLocks))
    const back = ok(applyOps(fwd.state, fwd.inverse, human, noLocks))
    const strip = (s: OpState) => {
      const c = structuredClone(s)
      for (const q of c.sequences.values()) for (const t of q.tracks) for (const it of t.items) delete (it as Partial<Item>).version
      return c
    }
    expect(strip(back.state)).toStrictEqual(strip(before))
  }

  it('undoes removeTrack T then addTrack U in one batch', () => {
    const b = withTwoClips()
    undoes(b, [
      { op: 'removeTrack', sequence: b.seq, track: b.cc },
      { op: 'addTrack', sequence: b.seq, kind: 'video', name: 'V2', id: 'tU' },
    ])
  })

  it('undoes deleting from T, removing T, adding U and filling U in one batch', () => {
    const b = withTwoClips()
    const r = ok(applyOps(b.state, [{ op: 'addItem', sequence: b.seq, track: b.cc, item: { id: 'k', type: 'caption', start: 0, duration: 30, text: 'hi', style: 'default' } }], human, noLocks))
    const s = { ...b, state: r.state }
    undoes(s, [
      { op: 'deleteItem', sequence: s.seq, item: 'k' },
      { op: 'removeTrack', sequence: s.seq, track: s.cc },
      { op: 'addTrack', sequence: s.seq, kind: 'video', name: 'V2', id: 'tU' },
      { op: 'moveItem', sequence: s.seq, item: 'c1', start: 0, track: 'tU' },
      { op: 'addItem', sequence: s.seq, track: 'tU', item: clip('c9', 50, 0, 10) },
    ])
  })

  it('removes a track that is not the last one and puts it back in its place', () => {
    const b = withTwoClips()
    const a1 = b.state.sequences.get(b.seq)!.tracks[1]!.id
    undoes(b, [{ op: 'removeTrack', sequence: b.seq, track: a1 }])
    // and the inverse of addTrack still works when someone added a track after it
    const add = ok(applyOps(b.state, [{ op: 'addTrack', sequence: b.seq, kind: 'audio', name: 'A2', id: 'tA2' }], agent, noLocks))
    const later = ok(applyOps(add.state, [{ op: 'addTrack', sequence: b.seq, kind: 'audio', name: 'A3', id: 'tA3' }], human, noLocks))
    const undo = ok(applyOps(later.state, add.inverse, agent, noLocks))
    expect(undo.state.sequences.get(b.seq)!.tracks.map((t) => t.id)).toEqual([...b.state.sequences.get(b.seq)!.tracks.map((t) => t.id), 'tA3'])
  })

  it('removes markers, comments and sequences that are not the last one and restores their order', () => {
    const b = withTwoClips()
    const r = ok(
      applyOps(
        b.state,
        [
          { op: 'addMarker', sequence: b.seq, marker: { id: 'm1', at: 1, label: 'a', kind: 'chapter' } },
          { op: 'addMarker', sequence: b.seq, marker: { id: 'm2', at: 2, label: 'b', kind: 'chapter' } },
          { op: 'addSequence', sequence: { id: 'qA', name: 'A', tracks: [], markers: [], comments: [] } },
          { op: 'addSequence', sequence: { id: 'qB', name: 'B', tracks: [], markers: [], comments: [] } },
        ],
        human,
        noLocks,
      ),
    )
    const s = { ...b, state: r.state }
    // agent adds marker m3 / sequence qC, then a human adds m4 / qD: undoing the agent's batch must still work
    const agentBatch = ok(
      applyOps(
        s.state,
        [
          { op: 'addMarker', sequence: s.seq, marker: { id: 'm3', at: 3, label: 'c', kind: 'chapter' } },
          { op: 'addSequence', sequence: { id: 'qC', name: 'C', tracks: [], markers: [], comments: [] } },
        ],
        agent,
        noLocks,
      ),
    )
    const humanBatch = ok(
      applyOps(
        agentBatch.state,
        [
          { op: 'addMarker', sequence: s.seq, marker: { id: 'm4', at: 4, label: 'd', kind: 'chapter' } },
          { op: 'addSequence', sequence: { id: 'qD', name: 'D', tracks: [], markers: [], comments: [] } },
        ],
        human,
        noLocks,
      ),
    )
    const undo = ok(applyOps(humanBatch.state, agentBatch.inverse, agent, noLocks))
    expect(undo.state.sequences.get(s.seq)!.markers.map((m) => m.id)).toEqual(['m1', 'm2', 'm4'])
    expect(undo.state.project.sequenceIds).toEqual([s.seq, 'qA', 'qB', 'qD'])
    expect(undo.state.sequences.has('qC')).toBe(false)
    // direct removal of a middle marker / sequence is exactly reversible
    undoes(s, [
      { op: 'removeMarker', sequence: s.seq, marker: 'm1' },
      { op: 'removeSequence', sequence: 'qA' },
    ])
  })
})

describe('I5: ids are plain tokens', () => {
  const bad = ['..\\..\\x', '../x', 'a/b', 'a b', '', '.', '..', 'x'.repeat(65), 'a:b', 'é']
  it('rejects path-like or odd ids on every kind of new thing', () => {
    const s = setup()
    for (const id of bad) {
      const cases: Op[] = [
        { op: 'addSequence', sequence: { id, name: 'x', tracks: [], markers: [], comments: [] } },
        { op: 'addTrack', sequence: s.seq, kind: 'video', name: 'x', id },
        { op: 'addItem', sequence: s.seq, track: s.v1, item: { ...clip('ok', 0, 0, 10), id } },
        { op: 'addMarker', sequence: s.seq, marker: { id, at: 0, label: 'x', kind: 'marker' } },
        { op: 'addAsset', asset: asset(id, 10) },
      ]
      const two = withTwoClips()
      cases.push({ op: 'splitItem', sequence: two.seq, item: 'c1', at: 10, rightId: id })
      for (const op of cases) {
        const r = applyOps(op.op === 'splitItem' ? two.state : s.state, [op], human, noLocks)
        expect(r.ok, `${op.op} ${JSON.stringify(id)}`).toBe(false)
        if (!r.ok) expect(r.error.code, `${op.op} ${JSON.stringify(id)} ${r.error.message}`).toBe('Invalid')
      }
    }
  })
  it('accepts generated ids', () => {
    const s = setup()
    const r = applyOps(s.state, [{ op: 'addItem', sequence: s.seq, track: s.v1, item: { ...clip('x', 0, 0, 10), id: undefined } as never }], human, noLocks)
    expect(r.ok).toBe(true)
  })
})

describe('masks, silent clips and links (VFX spec)', () => {
  const maskAsset = (id: string, of: string): Asset => ({
    ...asset(id, 300),
    path: `generated/${id}/mask.mkv`,
    hasAudio: false,
    role: 'mask',
    of,
    maskFromSec: 0,
    maskToSec: 10,
  })
  const M = { asset: 'm1', invert: false, feather: 2, grow: 0 }
  function withMask() {
    const s = withTwoClips()
    const r = ok(applyOps(s.state, [{ op: 'addAsset', asset: maskAsset('m1', 'a1') }, { op: 'addAsset', asset: asset('a2', 90) }], human, noLocks))
    return { ...s, state: r.state }
  }
  const set = (seq: string, item: string, patch: Record<string, unknown>): Op => ({ op: 'setItem', sequence: seq, item, patch }) as Op

  it('sets and removes a mask; undo restores', () => {
    const b = withMask()
    const r1 = ok(applyOps(b.state, [set(b.seq, 'c1', { mask: M })], human, noLocks))
    expect((find(r1.state, b.seq, 'c1') as ClipItem).mask).toEqual(M)
    const r2 = ok(applyOps(r1.state, [set(b.seq, 'c1', { mask: null })], human, noLocks))
    expect('mask' in find(r2.state, b.seq, 'c1')!).toBe(false)
    const back = ok(applyOps(r1.state, r1.inverse, human, noLocks))
    expect('mask' in find(back.state, b.seq, 'c1')!).toBe(false)
  })

  it('swaps the source only with its range', () => {
    const b = withMask()
    const bad = applyOps(b.state, [set(b.seq, 'c1', { asset: 'a2' })], human, noLocks)
    expect(!bad.ok && bad.error.code).toBe('Invalid')
    const r = ok(applyOps(b.state, [set(b.seq, 'c1', { asset: 'a2', in: 10, out: 40 })], human, noLocks))
    expect(find(r.state, b.seq, 'c1')).toMatchObject({ asset: 'a2', in: 10, out: 40 })
  })

  it('sets audio and links; null removes the link', () => {
    const b = withMask()
    const r = ok(applyOps(b.state, [set(b.seq, 'c2', { audio: false, linkedTo: 'c1' })], human, noLocks))
    expect(find(r.state, b.seq, 'c2')).toMatchObject({ audio: false, linkedTo: 'c1' })
    const r2 = ok(applyOps(r.state, [set(b.seq, 'c2', { linkedTo: null })], human, noLocks))
    expect('linkedTo' in find(r2.state, b.seq, 'c2')!).toBe(false)
  })

  it('a split copies the mask and the link', () => {
    const b = withMask()
    const r = ok(
      applyOps(b.state, [set(b.seq, 'c1', { mask: M, linkedTo: 'c2', audio: false }), { op: 'splitItem', sequence: b.seq, item: 'c1', at: 10, rightId: 'r' }], human, noLocks),
    )
    expect(find(r.state, b.seq, 'r')).toMatchObject({ mask: M, linkedTo: 'c2', audio: false })
  })

  it('a mask a clip uses cannot be removed', () => {
    const b = withMask()
    const r1 = ok(applyOps(b.state, [set(b.seq, 'c1', { mask: M })], human, noLocks))
    const r = applyOps(r1.state, [{ op: 'removeAsset', asset: 'm1' }], human, noLocks)
    expect(!r.ok && [r.error.code, r.error.item]).toEqual(['Invalid', 'c1'])
  })

  it('checks mask values and the mask asset', () => {
    const b = withMask()
    const code = (patch: Record<string, unknown>, state = b.state) => {
      const r = applyOps(state, [set(b.seq, 'c1', patch)], human, noLocks)
      return r.ok ? 'ok' : r.error.code
    }
    expect(code({ mask: { ...M, feather: 51 } })).toBe('Invalid')
    expect(code({ mask: { ...M, grow: -21 } })).toBe('Invalid')
    expect(code({ mask: { ...M, asset: 'nope' } })).toBe('NotFound')
    expect(code({ mask: { ...M, asset: 'a2' } })).toBe('Invalid')
    const s = ok(applyOps(b.state, [{ op: 'addAsset', asset: maskAsset('m2', 'a2') }], human, noLocks)).state
    expect(code({ mask: { ...M, asset: 'm2' } }, s)).toBe('Invalid')
  })
})

describe('withIds (live check L3)', () => {
  it('fills the ids the engine would make, once, so every copy that replays a batch agrees', () => {
    const s = setup()
    const { id: _drop, ...noId } = clip('x', 0, 0, 30)
    const ops: Op[] = [
      { op: 'addTrack', sequence: s.seq, kind: 'video', name: 'V2' },
      { op: 'addItem', sequence: s.seq, track: s.v1, item: noId },
      { op: 'addItem', sequence: s.seq, track: s.v1, item: clip('given', 40, 0, 30) },
      { op: 'splitItem', sequence: s.seq, item: 'given', at: 50 },
    ]
    const filled = withIds(ops)
    const f = filled as Array<Record<string, any>>
    expect(f[0]!.id).toMatch(/^t/)
    expect(f[1]!.item.id).toMatch(/^i/)
    expect(f[2]!.item.id).toBe('given')
    expect(f[3]!.rightId).toMatch(/^i/)
    expect(ops[1]).not.toHaveProperty('item.id') // the input is not changed
    expect(withIds(filled)).toEqual(filled)
    const a = ok(applyOps(s.state, filled, human, noLocks)).state
    const b = ok(applyOps(s.state, filled, human, noLocks)).state
    expect(items(a, s.seq, s.v1).map((i) => i.id)).toEqual(items(b, s.seq, s.v1).map((i) => i.id))
    expect(items(a, s.seq, s.v1).map((i) => i.id)).toContain(f[1]!.item.id)
    const marker = withIds([{ op: 'addMarker', sequence: s.seq, marker: { at: 1, label: 'm', kind: 'marker' } }])[0] as { marker: { id: string } }
    expect(marker.marker.id).toMatch(/^m/)
  })
})

describe('look pins', () => {
  const pin = (version: number) => ({ version, familyVersion: '1.0.0', variants: { unet: 'fp8' } })
  const okR = (r: ReturnType<typeof applyOps>) => {
    if (!r.ok) throw new Error(`${r.error.code}: ${r.error.message}`)
    return r
  }

  it('setLookPin adds a pin; undo removes it and the project is as before (no lookPins key)', () => {
    const { state } = setup()
    const fwd = okR(applyOps(state, [{ op: 'setLookPin', look: 'neon', pin: pin(2) }], human, noLocks))
    expect(fwd.state.project.lookPins).toEqual({ neon: pin(2) })
    expect(fwd.inverse).toEqual([{ op: 'removeLookPin', look: 'neon' }])
    expect(state.project.lookPins).toBeUndefined()
    const back = okR(applyOps(fwd.state, fwd.inverse, human, noLocks))
    expect(back.state.project).toStrictEqual(state.project)
    expect('lookPins' in back.state.project).toBe(false)
    // redo
    const redo = okR(applyOps(back.state, back.inverse, human, noLocks))
    expect(redo.state.project).toStrictEqual(fwd.state.project)
  })

  it('re-pinning is undone to the old pin', () => {
    const { state } = setup()
    const s1 = okR(applyOps(state, [{ op: 'setLookPin', look: 'neon', pin: pin(1) }], human, noLocks))
    const s2 = okR(applyOps(s1.state, [{ op: 'setLookPin', look: 'neon', pin: { version: 3 } }], human, noLocks))
    expect(s2.state.project.lookPins).toEqual({ neon: { version: 3 } })
    expect(s2.inverse).toEqual([{ op: 'setLookPin', look: 'neon', pin: pin(1) }])
    const back = okR(applyOps(s2.state, s2.inverse, human, noLocks))
    expect(back.state.project).toStrictEqual(s1.state.project)
  })

  it('removeLookPin is undone by setLookPin; an unknown look is a no-op with no inverse', () => {
    const { state } = setup()
    const s1 = okR(applyOps(state, [{ op: 'setLookPin', look: 'neon', pin: pin(1) }], human, noLocks))
    const s2 = okR(applyOps(s1.state, [{ op: 'removeLookPin', look: 'neon' }], human, noLocks))
    expect('lookPins' in s2.state.project).toBe(false)
    expect(s2.inverse).toEqual([{ op: 'setLookPin', look: 'neon', pin: pin(1) }])
    const back = okR(applyOps(s2.state, s2.inverse, human, noLocks))
    expect(back.state.project).toStrictEqual(s1.state.project)
    const none = okR(applyOps(state, [{ op: 'removeLookPin', look: 'nope' }], human, noLocks))
    expect(none.state.project).toStrictEqual(state.project)
    expect(none.inverse).toEqual([])
  })

  it('rejects malformed pins with Invalid and leaves the state alone', () => {
    const { state } = setup()
    const bad = [
      { op: 'setLookPin', look: '', pin: pin(1) },
      { op: 'setLookPin', look: 'neon' },
      { op: 'setLookPin', look: 'neon', pin: { version: 0 } },
      { op: 'setLookPin', look: 'neon', pin: { version: 1.5 } },
      { op: 'setLookPin', look: 'neon', pin: { version: 1, variants: { a: 3 } } },
      { op: 'removeLookPin' },
    ] as unknown as Op[]
    for (const op of bad) {
      const r = applyOps(state, [op], human, noLocks)
      expect(r.ok).toBe(false)
      if (!r.ok) expect(r.error.code).toBe('Invalid')
    }
    const r = applyOps(state, [{ op: 'setLookPin', look: 'neon', pin: pin(1) }, { op: 'removeAsset', asset: 'zzz' }], human, noLocks)
    expect(r.ok).toBe(false)
    expect(state.project.lookPins).toBeUndefined()
  })
})

describe('technique pins', () => {
  const pin = (version: number) => ({ version, models: { flux: { familyVersion: '1.0.0', variants: { unet: 'fp8' } }, depth: {} } })
  const okR = (r: ReturnType<typeof applyOps>) => {
    if (!r.ok) throw new Error(`${r.error.code}: ${r.error.message}`)
    return r
  }

  it('setTechniquePin adds a pin; undo removes it and the project is as before (no techniquePins key)', () => {
    const { state } = setup()
    const fwd = okR(applyOps(state, [{ op: 'setTechniquePin', technique: 'relight', pin: pin(2) }], human, noLocks))
    expect(fwd.state.project.techniquePins).toEqual({ relight: pin(2) })
    expect(fwd.inverse).toEqual([{ op: 'removeTechniquePin', technique: 'relight' }])
    expect(state.project.techniquePins).toBeUndefined()
    const back = okR(applyOps(fwd.state, fwd.inverse, human, noLocks))
    expect(back.state.project).toStrictEqual(state.project)
    expect('techniquePins' in back.state.project).toBe(false)
    const redo = okR(applyOps(back.state, back.inverse, human, noLocks))
    expect(redo.state.project).toStrictEqual(fwd.state.project)
  })

  it('re-pinning is undone to the old pin', () => {
    const { state } = setup()
    const s1 = okR(applyOps(state, [{ op: 'setTechniquePin', technique: 'relight', pin: pin(1) }], human, noLocks))
    const s2 = okR(applyOps(s1.state, [{ op: 'setTechniquePin', technique: 'relight', pin: { version: 3, models: {} } }], human, noLocks))
    expect(s2.state.project.techniquePins).toEqual({ relight: { version: 3, models: {} } })
    expect(s2.inverse).toEqual([{ op: 'setTechniquePin', technique: 'relight', pin: pin(1) }])
    const back = okR(applyOps(s2.state, s2.inverse, human, noLocks))
    expect(back.state.project).toStrictEqual(s1.state.project)
  })

  it('removeTechniquePin is undone by setTechniquePin; an unknown technique is a no-op with no inverse', () => {
    const { state } = setup()
    const s1 = okR(applyOps(state, [{ op: 'setTechniquePin', technique: 'relight', pin: pin(1) }], human, noLocks))
    const s2 = okR(applyOps(s1.state, [{ op: 'removeTechniquePin', technique: 'relight' }], human, noLocks))
    expect('techniquePins' in s2.state.project).toBe(false)
    expect(s2.inverse).toEqual([{ op: 'setTechniquePin', technique: 'relight', pin: pin(1) }])
    const back = okR(applyOps(s2.state, s2.inverse, human, noLocks))
    expect(back.state.project).toStrictEqual(s1.state.project)
    const none = okR(applyOps(state, [{ op: 'removeTechniquePin', technique: 'nope' }], human, noLocks))
    expect(none.state.project).toStrictEqual(state.project)
    expect(none.inverse).toEqual([])
  })

  it('rejects malformed pins with Invalid and a failed batch leaves the state alone', () => {
    const { state } = setup()
    const bad = [
      { op: 'setTechniquePin', technique: '', pin: pin(1) },
      { op: 'setTechniquePin', technique: 'relight' },
      { op: 'setTechniquePin', technique: 'relight', pin: { version: 0, models: {} } },
      { op: 'setTechniquePin', technique: 'relight', pin: { version: 1.5, models: {} } },
      { op: 'setTechniquePin', technique: 'relight', pin: { version: 1 } },
      { op: 'setTechniquePin', technique: 'relight', pin: { version: 1, models: { m: { variants: { a: 3 } } } } },
      { op: 'removeTechniquePin' },
    ] as unknown as Op[]
    for (const op of bad) {
      const r = applyOps(state, [op], human, noLocks)
      expect(r.ok).toBe(false)
      if (!r.ok) expect(r.error.code).toBe('Invalid')
    }
    const r = applyOps(state, [{ op: 'setTechniquePin', technique: 'relight', pin: pin(1) }, { op: 'removeAsset', asset: 'zzz' }], human, noLocks)
    expect(r.ok).toBe(false)
    expect(state.project.techniquePins).toBeUndefined()
  })
})

describe('colour, effects and linked copies (keyframes spec)', () => {
  const set = (seq: string, item: string, patch: Record<string, unknown>, extra: Record<string, unknown> = {}): Op => ({ op: 'setItem', sequence: seq, item, patch, ...extra }) as Op
  const fx = (id: string) => ({ id, effect: 'flash', on: true, settings: { at: 0, length: 5, strength: 1 }, channels: { wash: [{ f: 0, v: 1 }, { f: 5, v: 0 }] } })
  const linked = () => {
    const b = withTwoClips()
    const r = ok(applyOps(b.state, [set(b.seq, 'c2', { linkedTo: 'c1' })], human, noLocks))
    return { ...b, state: r.state }
  }

  it('setItem merges a colour patch and null removes it', () => {
    const b = withTwoClips()
    const r1 = ok(applyOps(b.state, [set(b.seq, 'c1', { color: { exposure: 1 } })], human, noLocks))
    const r2 = ok(applyOps(r1.state, [set(b.seq, 'c1', { color: { saturation: -0.5 } })], human, noLocks))
    expect((find(r2.state, b.seq, 'c1') as ClipItem).color).toEqual({ exposure: 1, saturation: -0.5 })
    const r3 = ok(applyOps(r2.state, [set(b.seq, 'c1', { color: null })], human, noLocks))
    expect('color' in find(r3.state, b.seq, 'c1')!).toBe(false)
  })

  it('setItem with keyed opacity out of range is Invalid', () => {
    const b = withTwoClips()
    const r = applyOps(b.state, [set(b.seq, 'c1', { transform: { opacity: { keys: [{ f: 0, v: 2, ease: 'linear' }] } } })], human, noLocks)
    expect(!r.ok && r.error.code).toBe('Invalid')
  })

  it('a transform edit on the original is mirrored to its linked copy and the inverse restores both', () => {
    const b = linked()
    const r = ok(applyOps(b.state, [set(b.seq, 'c1', { transform: { x: 40 }, color: { exposure: 1 }, effects: [fx('e1')] })], human, noLocks))
    for (const id of ['c1', 'c2']) {
      expect(find(r.state, b.seq, id)).toMatchObject({ transform: { x: 40 }, color: { exposure: 1 }, effects: [{ id: 'e1' }] })
    }
    expect(find(r.state, b.seq, 'c2')!.version).toBe(3)
    expect(Object.keys(r.touched).sort()).toEqual(['c1', 'c2'])
    const back = ok(applyOps(r.state, r.inverse, human, noLocks))
    for (const id of ['c1', 'c2']) {
      const it = find(back.state, b.seq, id) as ClipItem
      expect(it.transform.x).toBe(0)
      expect('color' in it).toBe(false)
      expect('effects' in it).toBe(false)
    }
  })

  it('an edit on the linked copy leaves the original', () => {
    const b = linked()
    const r = ok(applyOps(b.state, [set(b.seq, 'c2', { transform: { x: 40 } })], human, noLocks))
    expect((find(r.state, b.seq, 'c1') as ClipItem).transform.x).toBe(0)
    expect(find(r.state, b.seq, 'c1')!.version).toBe(1)
    expect((find(r.state, b.seq, 'c2') as ClipItem).transform.x).toBe(40)
  })

  it('an edit that does not touch the linked fields leaves the copy alone', () => {
    const b = linked()
    const r = ok(applyOps(b.state, [set(b.seq, 'c1', { volumeDb: -3 })], human, noLocks))
    expect(find(r.state, b.seq, 'c2')!.version).toBe(2)
  })

  it('a copy held by another run refuses the whole edit', () => {
    const b = linked()
    const r = applyOps(b.state, [set(b.seq, 'c1', { transform: { x: 40 } })], agent, new Map([['c2', human]]))
    expect(!r.ok && [r.error.code, r.error.item]).toEqual(['Locked', 'c2'])
  })

  it('split keeps keys and effects on both halves', () => {
    const b = withTwoClips()
    const keys = { keys: [{ f: 0, v: 0, ease: 'linear' }, { f: 20, v: 100, ease: 'linear' }] }
    const r1 = ok(applyOps(b.state, [set(b.seq, 'c1', { transform: { x: keys }, effects: [fx('e1')] })], human, noLocks))
    const r = ok(applyOps(r1.state, [{ op: 'splitItem', sequence: b.seq, item: 'c1', at: 10, rightId: 'r' }], human, noLocks))
    for (const id of ['c1', 'r']) expect(find(r.state, b.seq, id)).toMatchObject({ transform: { x: keys }, effects: [{ id: 'e1' }] })
  })
})

describe('clip speed (stage 2)', () => {
  const set = (seq: string, item: string, patch: Record<string, unknown>): Op => ({ op: 'setItem', sequence: seq, item, patch }) as Op
  const clipOf = (state: OpState, seq: string, id: string) => find(state, seq, id) as ClipItem
  /** c1 [20,50) in 10..40 and c2 [200,230) on V1; a second 300-frame video a2 and a still `im`. */
  const base = () => {
    const s = setup()
    s.state.project.assets.a2 = asset('a2', 300)
    s.state.project.assets.im = { ...asset('im', 1), kind: 'image' }
    s.state.project.assets.s40 = asset('s40', 40)
    const r = ok(
      applyOps(
        s.state,
        [
          { op: 'addItem', sequence: s.seq, track: s.v1, item: clip('c1', 20, 10, 40) },
          { op: 'addItem', sequence: s.seq, track: s.v1, item: clip('c2', 200, 100, 130) },
        ],
        human,
        noLocks,
      ),
    )
    return { ...s, state: r.state }
  }
  /** base() with c1 at `speed` from `from` lasting `duration` (`in`/`out` filled in by the engine). */
  const slow = (speed: number, from: number, duration: number) => {
    const b = base()
    const r = ok(applyOps(b.state, [set(b.seq, 'c1', { speed, speedFrom: from, duration })], human, noLocks))
    return { ...b, state: r.state }
  }
  const pick = (c: ClipItem) => ({ start: c.start, in: c.in, out: c.out, speed: c.speed, speedFrom: c.speedFrom, speedCut: c.speedCut, duration: c.duration })

  it('setItem sets the speed fields and in/out become the range the map shows', () => {
    const b = base()
    // A range the map would overwrite is refused with a sentence, not ignored.
    const bad = applyOps(b.state, [set(b.seq, 'c1', { speed: 0.5, speedFrom: 10, duration: 60, asset: 'a1', in: 10, out: 17 })], human, noLocks)
    expect(!bad.ok && [bad.error.code, bad.error.message]).toEqual(['Invalid', 'op 0 (setItem): clip c1 has speed, so in and out are the range its speed shows (10 to 40 here), not 10 to 17: leave speedFrom out to move the map with in'])
    const r = ok(applyOps(b.state, [set(b.seq, 'c1', { speed: 0.5, speedFrom: 10, duration: 60 })], human, noLocks))
    const c = clipOf(r.state, b.seq, 'c1')
    expect(pick(c)).toEqual({ start: 20, in: 10, out: 40, speed: 0.5, speedFrom: 10, speedCut: undefined, duration: 60 })
    expect('speedCut' in c).toBe(false)
    expect(itemEnd(c)).toBe(80)
    const back = ok(applyOps(r.state, r.inverse, human, noLocks))
    expect(pick(clipOf(back.state, b.seq, 'c1'))).toEqual({ start: 20, in: 10, out: 40, speed: undefined, speedFrom: undefined, speedCut: undefined, duration: undefined })
  })

  it('trimming the end of a 0.5x clip changes its duration and the range it shows', () => {
    const b = slow(0.5, 10, 60)
    const r = ok(applyOps(b.state, [{ op: 'trimItem', sequence: b.seq, item: 'c1', edge: 'end', to: 61 }], human, noLocks))
    expect(pick(clipOf(r.state, b.seq, 'c1'))).toEqual({ start: 20, in: 10, out: 31, speed: 0.5, speedFrom: 10, speedCut: undefined, duration: 41 })
  })

  it('trimming the start of a 0.5x clip adds to speedCut and keeps every frame where it was', () => {
    const b = slow(0.5, 10, 60)
    const whole = clipSpeedMap(clipOf(b.state, b.seq, 'c1'))!
    const r = ok(applyOps(b.state, [{ op: 'trimItem', sequence: b.seq, item: 'c1', edge: 'start', to: 35 }], human, noLocks))
    const c = clipOf(r.state, b.seq, 'c1')
    expect(pick(c)).toEqual({ start: 35, in: 17, out: 40, speed: 0.5, speedFrom: 10, speedCut: 15, duration: 45 })
    for (let t = 0; t < 45; t++) expect(keyTime(clipSpeedMap(c)!, t)).toBe(keyTime(whole, 15 + t))
  })

  it('trimming the start back out past the map start makes speedCut negative', () => {
    const b = slow(0.5, 10, 60)
    const r = ok(applyOps(b.state, [{ op: 'trimItem', sequence: b.seq, item: 'c1', edge: 'start', to: 10 }], human, noLocks))
    expect(pick(clipOf(r.state, b.seq, 'c1'))).toEqual({ start: 10, in: 5, out: 40, speed: 0.5, speedFrom: 10, speedCut: -10, duration: 70 })
  })

  it('a start trimmed back to where the map starts drops speedCut', () => {
    const b = slow(0.5, 10, 60)
    const r1 = ok(applyOps(b.state, [{ op: 'trimItem', sequence: b.seq, item: 'c1', edge: 'start', to: 35 }], human, noLocks))
    const r2 = ok(applyOps(r1.state, [{ op: 'trimItem', sequence: b.seq, item: 'c1', edge: 'start', to: 20 }], human, noLocks))
    const c = clipOf(r2.state, b.seq, 'c1')
    expect('speedCut' in c).toBe(false)
    expect(pick(c)).toEqual({ start: 20, in: 10, out: 40, speed: 0.5, speedFrom: 10, speedCut: undefined, duration: 60 })
  })

  it('a split of a 0.25x clip between two source frames is seamless', () => {
    const b = slow(0.25, 10, 120)
    const whole = clipSpeedMap(clipOf(b.state, b.seq, 'c1'))!
    const r = ok(applyOps(b.state, [{ op: 'splitItem', sequence: b.seq, item: 'c1', at: 41, rightId: 'r' }], human, noLocks))
    const left = clipOf(r.state, b.seq, 'c1')
    const right = clipOf(r.state, b.seq, 'r')
    expect(pick(left)).toEqual({ start: 20, in: 10, out: 16, speed: 0.25, speedFrom: 10, speedCut: undefined, duration: 21 })
    expect(pick(right)).toEqual({ start: 41, in: 15, out: 40, speed: 0.25, speedFrom: 10, speedCut: 21, duration: 99 })
    for (let t = 0; t < 99; t++) expect(keyTime(clipSpeedMap(right)!, t)).toBe(keyTime(whole, 21 + t))
  })

  it('trimming the end of a reversed clip shows less of the start of its range', () => {
    const b = slow(-0.5, 40, 60)
    const r = ok(applyOps(b.state, [{ op: 'trimItem', sequence: b.seq, item: 'c1', edge: 'end', to: 61 }], human, noLocks))
    expect(pick(clipOf(r.state, b.seq, 'c1'))).toEqual({ start: 20, in: 19, out: 40, speed: -0.5, speedFrom: 40, speedCut: undefined, duration: 41 })
  })

  it('a reversed clip trimmed back out past the map start shows frames after speedFrom', () => {
    const b = slow(-0.5, 40, 60)
    const r = ok(applyOps(b.state, [{ op: 'trimItem', sequence: b.seq, item: 'c1', edge: 'start', to: 10 }], human, noLocks))
    expect(pick(clipOf(r.state, b.seq, 'c1'))).toEqual({ start: 10, in: 10, out: 45, speed: -0.5, speedFrom: 40, speedCut: -10, duration: 70 })
  })

  it('a speedCut of 0 is dropped by setItem and addItem', () => {
    const b = slow(0.5, 10, 60)
    const r1 = ok(applyOps(b.state, [{ op: 'trimItem', sequence: b.seq, item: 'c1', edge: 'start', to: 35 }], human, noLocks))
    const r = ok(applyOps(r1.state, [set(b.seq, 'c1', { speedCut: 0 })], human, noLocks))
    const c = clipOf(r.state, b.seq, 'c1')
    expect('speedCut' in c).toBe(false)
    expect(pick(c)).toEqual({ start: 35, in: 10, out: 33, speed: 0.5, speedFrom: 10, speedCut: undefined, duration: 45 })
    const a = ok(applyOps(b.state, [{ op: 'addItem', sequence: b.seq, track: b.v1, item: { ...clip('n', 100, 50, 60), speed: 0.5, speedFrom: 50, speedCut: 0, duration: 20 } }], human, noLocks))
    expect('speedCut' in clipOf(a.state, b.seq, 'n')).toBe(false)
  })

  it('a reverse split is seamless', () => {
    const b = slow(-0.5, 40, 60)
    expect(pick(clipOf(b.state, b.seq, 'c1'))).toMatchObject({ in: 10, out: 40 })
    const r = ok(applyOps(b.state, [{ op: 'splitItem', sequence: b.seq, item: 'c1', at: 31, rightId: 'r' }], human, noLocks))
    expect(pick(clipOf(r.state, b.seq, 'c1'))).toEqual({ start: 20, in: 34, out: 40, speed: -0.5, speedFrom: 40, speedCut: undefined, duration: 11 })
    expect(pick(clipOf(r.state, b.seq, 'r'))).toEqual({ start: 31, in: 10, out: 35, speed: -0.5, speedFrom: 40, speedCut: 11, duration: 49 })
  })

  it('a ramp clip split keeps its keys on both pieces', () => {
    const b = base()
    const ramp = { keys: [{ f: 0, v: 1, ease: 'inOut' as const }, { f: 20, v: 0.5 }] }
    const w = withSpeed(clipOf(b.state, b.seq, 'c1'), ramp, roomAfter(b.state.sequences.get(b.seq)!, 'c1'))
    const r1 = ok(applyOps(b.state, [set(b.seq, 'c1', { speed: w.speed, speedFrom: w.speedFrom, duration: w.duration })], human, noLocks))
    const r = ok(applyOps(r1.state, [{ op: 'splitItem', sequence: b.seq, item: 'c1', at: 30, rightId: 'r' }], human, noLocks))
    expect(clipOf(r.state, b.seq, 'c1').speed).toEqual(ramp)
    expect(clipOf(r.state, b.seq, 'r').speed).toEqual(ramp)
    expect(clipOf(r.state, b.seq, 'r').speedCut).toBe(10)
  })

  it('speed on an image clip is refused', () => {
    const b = base()
    const r0 = ok(applyOps(b.state, [{ op: 'addItem', sequence: b.seq, track: b.v1, item: clip('p', 100, 0, 30, 'im') }], human, noLocks))
    const r = applyOps(r0.state, [set(b.seq, 'p', { speed: 0.5, speedFrom: 0, duration: 60 })], human, noLocks)
    expect(!r.ok && [r.error.code, r.error.item]).toEqual(['Invalid', 'p'])
    expect(!r.ok && r.error.message).toMatch(/speed/)
  })

  it('a speed clip running into the next item is Overlap', () => {
    const b = slow(0.5, 10, 60)
    const r = applyOps(b.state, [set(b.seq, 'c1', { duration: 200 })], human, noLocks)
    expect(!r.ok && r.error.code).toBe('Overlap')
  })

  it('an asset swap on a speed clip moves speedFrom with in, and must keep out - in', () => {
    const b = slow(0.5, 10, 60)
    const r = ok(applyOps(b.state, [set(b.seq, 'c1', { asset: 'a2', in: 50, out: 80 })], human, noLocks))
    expect(clipOf(r.state, b.seq, 'c1')).toMatchObject({ asset: 'a2', in: 50, out: 80, speedFrom: 50, duration: 60 })
    const bad = applyOps(b.state, [set(b.seq, 'c1', { asset: 'a2', in: 50, out: 81 })], human, noLocks)
    expect(!bad.ok && bad.error.code).toBe('Invalid')
    const given = ok(applyOps(b.state, [set(b.seq, 'c1', { asset: 'a2', in: 52, out: 82, speedFrom: 52 })], human, noLocks))
    expect(clipOf(given.state, b.seq, 'c1')).toMatchObject({ in: 52, out: 82, speedFrom: 52 })
    const ignored = applyOps(b.state, [set(b.seq, 'c1', { asset: 'a2', in: 50, out: 80, speedFrom: 52 })], human, noLocks)
    expect(!ignored.ok && ignored.error.code).toBe('Invalid')
  })

  it('speed null removes the group and keeps the range shown', () => {
    const b = slow(0.5, 10, 60)
    const r = ok(applyOps(b.state, [set(b.seq, 'c1', { speed: null })], human, noLocks))
    const c = clipOf(r.state, b.seq, 'c1')
    expect(pick(c)).toEqual({ start: 20, in: 10, out: 40, speed: undefined, speedFrom: undefined, speedCut: undefined, duration: undefined })
    for (const k of ['speed', 'speedFrom', 'speedCut', 'duration']) expect(k in c).toBe(false)
    const mixed = applyOps(b.state, [set(b.seq, 'c1', { speed: null, speedFrom: 12 })], human, noLocks)
    expect(!mixed.ok && mixed.error.code).toBe('Invalid')
  })

  it('addItem with speed fields stores the range the map shows', () => {
    const b = base()
    const r = ok(applyOps(b.state, [{ op: 'addItem', sequence: b.seq, track: b.v1, item: { ...clip('n', 100, 0, 1), speed: 2, speedFrom: 50, duration: 10 } }], human, noLocks))
    expect(pick(clipOf(r.state, b.seq, 'n'))).toEqual({ start: 100, in: 50, out: 69, speed: 2, speedFrom: 50, speedCut: undefined, duration: 10 })
  })

  it('roomAfter is the frames from the start to the next item on its track', () => {
    const b = base()
    const seq = b.state.sequences.get(b.seq)!
    expect(roomAfter(seq, 'c1')).toBe(180)
    expect(roomAfter(seq, 'c2')).toBeNull()
    expect(roomAfter(seq, 'nope')).toBeNull()
  })

  describe('linked copies', () => {
    /** base() plus track V2 holding k1, a Subject-on-top copy of c1 starting `offset` frames later (trimmed). */
    const linked = (offset = 0, copyAsset = 'a1') => {
      const b = base()
      const r = ok(
        applyOps(
          b.state,
          [
            { op: 'addTrack', sequence: b.seq, kind: 'video', name: 'Subject', id: 'v2' },
            { op: 'addItem', sequence: b.seq, track: 'v2', item: { ...clip('k1', 20 + offset, 10 + offset, 40, copyAsset), linkedTo: 'c1', audio: false } },
          ],
          human,
          noLocks,
        ),
      )
      return { ...b, state: r.state }
    }
    const slowLinked = (offset = 0) => {
      const b = linked(offset)
      const r = ok(applyOps(b.state, [set(b.seq, 'c1', { speed: 0.5, speedFrom: 10, duration: 60 })], human, noLocks))
      return { ...b, state: r.state, inverse: r.inverse, touched: r.touched }
    }

    it('a linked copy takes the original speed and map, and its length', () => {
      const b = slowLinked()
      expect(pick(clipOf(b.state, b.seq, 'k1'))).toEqual({ start: 20, in: 10, out: 40, speed: 0.5, speedFrom: 10, speedCut: undefined, duration: 60 })
      expect(Object.keys(b.touched).sort()).toEqual(['c1', 'k1'])
    })

    it('a copy starting later takes speedCut + its offset and the original length less the offset', () => {
      const b = slowLinked(10)
      const k = clipOf(b.state, b.seq, 'k1')
      expect(pick(k)).toEqual({ start: 30, in: 15, out: 40, speed: 0.5, speedFrom: 10, speedCut: 10, duration: 50 })
      const c = clipOf(b.state, b.seq, 'c1')
      for (let t = 0; t < 50; t++) expect(keyTime(clipSpeedMap(k)!, t)).toBe(keyTime(clipSpeedMap(c)!, 10 + t))
    })

    it('a copy takes the timing of a speed change whatever its own length', () => {
      const b = slowLinked()
      const r1 = ok(applyOps(b.state, [{ op: 'trimItem', sequence: b.seq, item: 'k1', edge: 'end', to: 60 }], human, noLocks))
      const r = ok(applyOps(r1.state, [set(b.seq, 'c1', { speed: 0.25 })], human, noLocks))
      const c = pick(clipOf(r.state, b.seq, 'c1'))
      expect(c).toEqual({ start: 20, in: 10, out: 25, speed: 0.25, speedFrom: 10, speedCut: undefined, duration: 60 })
      expect(pick(clipOf(r.state, b.seq, 'k1'))).toEqual(c)
    })

    it('a copy of another source than its original refuses the speed edit (the map counts the frames of the original)', () => {
      const b = linked(0, 's40')
      const r = applyOps(b.state, [set(b.seq, 'c1', { speed: 2, speedFrom: 10, duration: 30 })], human, noLocks)
      expect(!r.ok && [r.error.code, r.error.item]).toEqual(['Invalid', 'k1'])
      expect(!r.ok && r.error.message).toMatch(/shows s40, not a1 as c1 does, so it cannot follow its speed/)
    })

    it('a copy starting after its original ends refuses the speed edit', () => {
      const b = linked(25)
      const r = applyOps(b.state, [set(b.seq, 'c1', { speed: 2, speedFrom: 10, duration: 15 })], human, noLocks)
      expect(!r.ok && [r.error.code, r.error.item]).toEqual(['Invalid', 'k1'])
    })

    it('undo of a speed change restores the copy', () => {
      const b = slowLinked()
      const back = ok(applyOps(b.state, b.inverse, human, noLocks))
      for (const id of ['c1', 'k1']) expect(pick(clipOf(back.state, b.seq, id))).toMatchObject({ in: 10, out: 40, speed: undefined, duration: undefined })
    })

    it('a copy held by another run refuses the speed edit', () => {
      const b = linked()
      const r = applyOps(b.state, [set(b.seq, 'c1', { speed: 0.5, speedFrom: 10, duration: 60 })], agent, new Map([['k1', human]]))
      expect(!r.ok && [r.error.code, r.error.item]).toEqual(['Locked', 'k1'])
    })

    it('trimming the original leaves its copy', () => {
      const b = slowLinked()
      const k = clipOf(b.state, b.seq, 'k1')
      for (const op of [
        { op: 'trimItem', sequence: b.seq, item: 'c1', edge: 'start', to: 35 },
        { op: 'trimItem', sequence: b.seq, item: 'c1', edge: 'end', to: 61 },
      ] as Op[]) {
        const r = ok(applyOps(b.state, [op], agent, new Map([['k1', human]])))
        expect(clipOf(r.state, b.seq, 'k1')).toEqual(k)
      }
    })

    it('splitting the original splits its copy at the same frame; the right half follows the right piece', () => {
      const b = slowLinked()
      const r = ok(applyOps(b.state, [{ op: 'splitItem', sequence: b.seq, item: 'c1', at: 41, rightId: 'r' } as Op], human, new Map()))
      const [c1, right, k1, kr] = ['c1', 'r', 'k1', 'r-k1'].map((id) => clipOf(r.state, b.seq, id))
      expect([k1!.linkedTo, kr!.linkedTo]).toEqual(['c1', 'r'])
      for (const [o, c] of [[c1!, k1!], [right!, kr!]] as const) expect([c.start, c.in, c.out, c.speedCut, c.duration]).toEqual([o.start, o.in, o.out, o.speedCut, o.duration])
      // A held copy refuses the split, as it refuses a speed edit.
      expect(applyOps(b.state, [{ op: 'splitItem', sequence: b.seq, item: 'c1', at: 41, rightId: 'r' } as Op], agent, new Map([['k1', human]]))).toMatchObject({ ok: false, error: { code: 'Locked' } })
    })

    it('an asset swap with speedFrom given is not a speed edit: it leaves the copy', () => {
      const b = slowLinked()
      const r = ok(applyOps(b.state, [set(b.seq, 'c1', { asset: 'a2', in: 50, out: 80, speedFrom: 50 })], agent, new Map([['k1', human]])))
      expect(clipOf(r.state, b.seq, 'k1')).toEqual(clipOf(b.state, b.seq, 'k1'))
    })

    it('a speed patch that leaves a held copy in step succeeds without touching it', () => {
      const b = slowLinked()
      const r = ok(applyOps(b.state, [set(b.seq, 'c1', { speed: 0.5 })], agent, new Map([['k1', human]])))
      expect(clipOf(r.state, b.seq, 'k1').version).toBe(clipOf(b.state, b.seq, 'k1').version)
      expect(Object.keys(r.touched)).toEqual(['c1'])
    })

    /** linked() plus k2, a second copy of c1 on track v3, on `asset2`; k1 on `asset1`. */
    const twoCopies = (asset1: string, asset2: string) => {
      const b = linked(0, asset1)
      const r = ok(
        applyOps(
          b.state,
          [
            { op: 'addTrack', sequence: b.seq, kind: 'video', name: 'Subject 2', id: 'v3' },
            { op: 'addItem', sequence: b.seq, track: 'v3', item: { ...clip('k2', 20, 10, 40, asset2), linkedTo: 'c1', audio: false } },
          ],
          human,
          noLocks,
        ),
      )
      return { ...b, state: r.state }
    }
    const fast = (seq: string) => set(seq, 'c1', { speed: 2, speedFrom: 10, duration: 30 })

    it('every copy is lock-checked before any copy range: a held copy refuses as Locked', () => {
      const b = twoCopies('s40', 'a1')
      const r = applyOps(b.state, [fast(b.seq)], agent, new Map([['k2', human]]))
      expect(!r.ok && [r.error.code, r.error.item]).toEqual(['Locked', 'k2'])
    })

    it('of two copies that cannot follow, the first in track order is named', () => {
      const b = twoCopies('s40', 's40')
      const r = applyOps(b.state, [fast(b.seq)], human, noLocks)
      expect(!r.ok && [r.error.code, r.error.item]).toEqual(['Invalid', 'k1'])
    })

    it('an asset swap of the original leaves the copy (its own asset and frames)', () => {
      const b = slowLinked()
      const r = ok(applyOps(b.state, [set(b.seq, 'c1', { asset: 'a2', in: 50, out: 80 })], agent, new Map([['k1', human]])))
      expect(clipOf(r.state, b.seq, 'k1')).toEqual(clipOf(b.state, b.seq, 'k1'))
    })

    it('the original losing its speed gives the copy its range', () => {
      const b = slowLinked()
      const r = ok(applyOps(b.state, [set(b.seq, 'c1', { speed: null })], human, noLocks))
      expect(pick(clipOf(r.state, b.seq, 'k1'))).toEqual({ start: 20, in: 10, out: 40, speed: undefined, speedFrom: undefined, speedCut: undefined, duration: undefined })
    })

    it('a copy starting later ends with its original when the original loses its speed', () => {
      const b = slowLinked(10)
      const r = ok(applyOps(b.state, [set(b.seq, 'c1', { speed: null })], human, noLocks))
      expect(pick(clipOf(r.state, b.seq, 'k1'))).toEqual({ start: 30, in: 20, out: 40, speed: undefined, speedFrom: undefined, speedCut: undefined, duration: undefined })
      expect(itemEnd(clipOf(r.state, b.seq, 'k1'))).toBe(itemEnd(clipOf(r.state, b.seq, 'c1')))
    })
  })
})

import { describe, expect, it } from 'vitest'
import { ClipItemSchema, ProjectSchema, SequenceSchema, createProject, itemEnd, newId, schemaVersion } from '../src/index.js'

describe('createProject', () => {
  it('builds a default project with one sequence and three tracks', () => {
    const { project, sequence } = createProject('Demo')
    expect(project.fps).toBe(30)
    expect(project.width).toBe(1920)
    expect(project.height).toBe(1080)
    expect(project.sampleRate).toBe(48000)
    expect(project.mainSequence).toBe(sequence.id)
    expect(project.sequenceIds).toEqual([sequence.id])
    expect(sequence.tracks.map((t) => [t.name, t.kind])).toEqual([
      ['V1', 'video'],
      ['A1', 'audio'],
      ['CC', 'caption'],
    ])
    expect(ProjectSchema.parse(project)).toEqual(project)
    expect(SequenceSchema.parse(sequence)).toEqual(sequence)
  })

  it('honours overrides', () => {
    const { project } = createProject('X', { fps: 24, width: 1280, height: 720 })
    expect([project.fps, project.width, project.height]).toEqual([24, 1280, 720])
  })
})

describe('schema validation', () => {
  it('rejects a clip with out <= in', () => {
    const { sequence } = createProject('Demo')
    const clip = {
      type: 'clip', id: 'c1', start: 0, version: 1, asset: 'a1',
      in: 10, out: 10, volumeDb: 0,
      transform: { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 },
    }
    const bad = { ...sequence, tracks: [{ ...sequence.tracks[0]!, items: [clip] }] }
    expect(SequenceSchema.safeParse(bad).success).toBe(false)
    const good = { ...bad, tracks: [{ ...bad.tracks[0]!, items: [{ ...clip, out: 11 }] }] }
    expect(SequenceSchema.safeParse(good).success).toBe(true)
  })
})

describe('itemEnd', () => {
  it('computes clip and scene ends', () => {
    const t = { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 }
    const clip = { type: 'clip', id: 'c', start: 10, version: 1, asset: 'a', in: 5, out: 20, volumeDb: 0, transform: t } as const
    const scene = { type: 'scene', id: 's', start: 10, version: 1, src: 'scenes/x.tsx', duration: 30, props: {}, transform: t } as const
    expect(itemEnd(clip)).toBe(25)
    expect(itemEnd(scene)).toBe(40)
  })
})

describe('newId', () => {
  it('is prefix + 8 base36 chars', () => {
    expect(newId('c')).toMatch(/^c[0-9a-z]{8}$/)
    expect(newId('c')).not.toBe(newId('c'))
  })
})

describe('look pins', () => {
  it('a project without lookPins parses and serialises unchanged', () => {
    const { project } = createProject('Demo')
    const json = JSON.stringify(project)
    expect(json).not.toContain('lookPins')
    expect(JSON.stringify(ProjectSchema.parse(JSON.parse(json)))).toBe(json)
  })

  it('pins round trip and keep their order; a bad version is rejected', () => {
    const { project } = createProject('Demo')
    const withPins = {
      ...project,
      lookPins: { zeta: { version: 2, familyVersion: '1.0.0', variants: { unet: 'fp8', text: 'q4' } }, alpha: { version: 1 } },
    }
    const json = JSON.stringify(withPins)
    expect(JSON.stringify(ProjectSchema.parse(JSON.parse(json)))).toBe(json)
    expect(ProjectSchema.safeParse({ ...project, lookPins: { a: { version: 0 } } }).success).toBe(false)
  })
})

describe('empty lookPins', () => {
  it('an explicit empty lookPins is dropped on parse, so it is written back as absent', () => {
    const { project } = createProject('Demo')
    const parsed = ProjectSchema.parse({ ...project, lookPins: {} })
    expect('lookPins' in parsed).toBe(false)
    expect(JSON.stringify(parsed)).toBe(JSON.stringify(project))
  })
})

describe('technique pins', () => {
  it('old_project_without_technique_pins_round_trips_byte_identical', () => {
    const { project } = createProject('Demo')
    const json = JSON.stringify(project)
    expect(json).not.toContain('techniquePins')
    expect(JSON.stringify(ProjectSchema.parse(JSON.parse(json)))).toBe(json)
  })

  it('pins round trip and keep their order; bad ones are rejected', () => {
    const { project } = createProject('Demo')
    const withPins = {
      ...project,
      techniquePins: {
        zeta: { version: 2, models: { flux: { familyVersion: '1.0.0', variants: { unet: 'fp8', text: 'q4' } }, depth: {} } },
        alpha: { version: 1, models: {} },
      },
    }
    const json = JSON.stringify(withPins)
    expect(JSON.stringify(ProjectSchema.parse(JSON.parse(json)))).toBe(json)
    expect(ProjectSchema.safeParse({ ...project, techniquePins: { a: { version: 0, models: {} } } }).success).toBe(false)
    expect(ProjectSchema.safeParse({ ...project, techniquePins: { a: { version: 1 } } }).success).toBe(false)
    expect(ProjectSchema.safeParse({ ...project, techniquePins: { a: { version: 1, models: { m: { variants: { a: 3 } } } } } }).success).toBe(false)
  })

  it('an explicit empty techniquePins is dropped on parse, so it is written back as absent', () => {
    const { project } = createProject('Demo')
    const parsed = ProjectSchema.parse({ ...project, techniquePins: {} })
    expect('techniquePins' in parsed).toBe(false)
    expect(JSON.stringify(parsed)).toBe(JSON.stringify(project))
  })

  it('both pin maps empty are both dropped', () => {
    const { project } = createProject('Demo')
    const parsed = ProjectSchema.parse({ ...project, lookPins: {}, techniquePins: {} })
    expect(JSON.stringify(parsed)).toBe(JSON.stringify(project))
  })
})

describe('keyed schema', () => {
  const base = {
    type: 'clip', id: 'c1', start: 0, version: 1, asset: 'a1', in: 0, out: 30, volumeDb: 0,
    transform: { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 },
  }
  const parse = (clip: unknown) => {
    const { sequence } = createProject('Demo')
    return SequenceSchema.safeParse({ ...sequence, tracks: [{ ...sequence.tracks[0]!, items: [clip] }] })
  }
  const shake = {
    id: 'e1', effect: 'shake', on: true,
    settings: { at: 0, length: 10, strength: 5 },
    channels: { x: [{ f: 0, v: 0 }, { f: 5, v: 3 }] },
  }

  it('accepts keyed transform fields and new optional fields', () => {
    const clip = {
      ...base,
      transform: {
        ...base.transform,
        x: { keys: [{ f: 0, v: 0 }, { f: 10, v: 50, ease: 'out' }] },
        cropLeft: 0.1, flipX: true, blend: 'screen',
      },
      color: { exposure: { keys: [{ f: 3, v: 1 }] } },
      effects: [shake],
    }
    const r = parse(clip)
    expect(r.success).toBe(true)
    if (r.success) expect(r.data.tracks[0]!.items[0]).toEqual(clip)
  })

  it('rejects keys out of order or on the same frame', () => {
    const t = (keys: unknown) => parse({ ...base, volumeDb: { keys } }).success
    expect(t([{ f: 5, v: 0 }, { f: 2, v: 0 }])).toBe(false)
    expect(t([{ f: 2, v: 0 }, { f: 2, v: 1 }])).toBe(false)
    expect(t([])).toBe(false)
    expect(t([{ f: 2, v: 0 }, { f: 3, v: 1 }])).toBe(true)
  })

  it('rejects an opacity key above 1', () => {
    const r = parse({ ...base, transform: { ...base.transform, opacity: { keys: [{ f: 0, v: 1.5 }] } } })
    expect(r.success).toBe(false)
  })

  it('rejects two effects with one id', () => {
    expect(parse({ ...base, effects: [shake, shake] }).success).toBe(false)
    expect(parse({ ...base, effects: [shake, { ...shake, id: 'e2' }] }).success).toBe(true)
  })

  it('a clip without new fields parses to exactly its input', () => {
    const r = parse(base)
    expect(r.success).toBe(true)
    if (r.success) expect(r.data.tracks[0]!.items[0]).toStrictEqual(base)
  })
})

describe('schema version', () => {
  const T = { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 }
  const clip = (over: Record<string, unknown> = {}, t: Record<string, unknown> = {}) => ({
    type: 'clip', id: 'c1', start: 0, version: 1, asset: 'a1', in: 0, out: 30, volumeDb: 0, transform: { ...T, ...t }, ...over,
  })
  const scene = (t: Record<string, unknown>) => ({ type: 'scene', id: 's1', start: 0, version: 1, src: 'scenes/a.tsx', duration: 30, props: {}, transform: { ...T, ...t } })
  const seq = (item: unknown) => {
    const { sequence } = createProject('Demo')
    return SequenceSchema.parse({ ...sequence, tracks: [{ ...sequence.tracks[0]!, items: [item] }] })
  }
  const KEYS = { keys: [{ f: 0, v: 0 }, { f: 10, v: 1 }] }

  it('reads schema 1 to 3, and refuses any other', () => {
    const { project } = createProject('Demo')
    expect(ProjectSchema.safeParse({ ...project, schema: 2 }).success).toBe(true)
    expect(ProjectSchema.safeParse({ ...project, schema: 3 }).success).toBe(true)
    expect(ProjectSchema.safeParse({ ...project, schema: 4 }).success).toBe(false)
    expect(ProjectSchema.safeParse({ ...project, schema: 0 }).success).toBe(false)
  })

  it('is 1 for a project that uses none of stage 1, 2 once one field of it is used', () => {
    expect(schemaVersion([seq(clip())])).toBe(1)
    expect(schemaVersion([seq(scene({}))])).toBe(1)
    const uses = [
      clip({}, { x: KEYS }),
      clip({}, { opacity: { keys: [{ f: 0, v: 1 }] } }),
      clip({ volumeDb: { keys: [{ f: 0, v: -6 }] } }),
      clip({ color: {} }),
      clip({ effects: [] }),
      clip({}, { scaleX: 1 }),
      clip({}, { scaleY: 2 }),
      clip({}, { cropLeft: 0.1 }),
      clip({}, { cropBottom: 0 }),
      clip({}, { anchorX: 5 }),
      clip({}, { anchorY: 0 }),
      clip({}, { flipX: false }),
      clip({}, { flipY: true }),
      clip({}, { blend: 'normal' }),
      scene({ rotation: KEYS }),
      scene({ flipX: true }),
    ]
    for (const it of uses) expect(schemaVersion([seq(it)]), JSON.stringify(it)).toBe(2)
  })
})

describe('clip speed fields', () => {
  const T = { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 }
  // In the order the schema writes, so the written text can be compared.
  const clip = (over: Record<string, unknown> = {}) => ({ id: 'c1', start: 0, version: 1, type: 'clip', asset: 'a1', in: 0, out: 30, volumeDb: 0, transform: T, ...over })
  const issues = (c: unknown): string[] => {
    const r = ClipItemSchema.safeParse(c)
    return r.success ? [] : r.error.issues.map((i) => `${i.path.join('.')}: ${i.message}`)
  }

  it('a clip with speed round-trips and makes schema 2', () => {
    const c = clip({ speed: 0.5, speedFrom: 0, duration: 20 })
    const { sequence } = createProject('Demo')
    const seq = SequenceSchema.parse({ ...sequence, tracks: [{ ...sequence.tracks[0]!, items: [c] }] })
    expect(JSON.stringify(seq.tracks[0]!.items[0])).toBe(JSON.stringify(c))
    expect(schemaVersion([seq])).toBe(2)
    const ramp = clip({ speed: { keys: [{ f: 0, v: -1 }, { f: 9, v: -0.25, ease: 'out' }] }, speedFrom: 30, speedCut: -4, duration: 50 })
    expect(JSON.stringify(ClipItemSchema.parse(ramp))).toBe(JSON.stringify(ramp))
    expect(itemEnd(ClipItemSchema.parse(c))).toBe(20)
  })

  it('a project without speed keeps schema 1 and its bytes', () => {
    const { sequence } = createProject('Demo')
    const seq = SequenceSchema.parse({ ...sequence, tracks: [{ ...sequence.tracks[0]!, items: [clip()] }] })
    expect(schemaVersion([seq])).toBe(1)
    expect(JSON.stringify(seq.tracks[0]!.items[0])).toBe(JSON.stringify(clip()))
  })

  it('refuses speeds out of range, a ramp across 0, and fields without the others', () => {
    const range = 'speed must be 0.1 to 16 in size (negative plays backwards)'
    const sped = (speed: unknown) => clip({ speed, speedFrom: 0, duration: 20 })
    expect(issues(sped(0.5))).toEqual([])
    expect(issues(sped(-16))).toEqual([])
    expect(issues(sped(20))).toEqual([`speed: ${range}`])
    expect(issues(sped(0.05))).toEqual([`speed: ${range}`])
    expect(issues(sped(0))).toEqual([`speed: ${range}`])
    expect(issues(sped({ keys: [{ f: 0, v: 1 }, { f: 5, v: 17 }] }))).toEqual([`speed.keys.1.v: ${range}`])
    expect(issues(sped({ keys: [{ f: 0, v: 1 }, { f: 5, v: -1 }] }))).toEqual(['speed.keys: a speed ramp cannot cross 0'])
    expect(issues(sped({ keys: [{ f: 0, v: 1 }, { f: 3456001, v: 2 }] }))).toEqual(['speed.keys: a speed ramp can span at most 3456000 frames (four hours at 240 fps)'])
    expect(issues(sped({ keys: [{ f: 5, v: 1 }, { f: 2, v: 2 }] }))).not.toEqual([])
    expect(issues(clip({ speed: 0.5, speedFrom: 0 }))).toEqual(['duration: speed, speedFrom and duration are set together'])
    expect(issues(clip({ duration: 20 }))).toEqual(['speed: speed, speedFrom and duration are set together', 'speedFrom: speed, speedFrom and duration are set together'])
    expect(issues(clip({ speedCut: 3 }))).toEqual(['speedCut: speedCut needs speed'])
    const big = 'Number must be less than or equal to 9007199254740992'
    const small = 'Number must be greater than or equal to -9007199254740992'
    expect(issues(sped({ keys: [{ f: -9e18, v: 1 }, { f: 9e18, v: 2 }] }))).toEqual([
      `speed.keys.0.f: ${small}`,
      `speed.keys.1.f: ${big}`,
      'speed.keys: a speed ramp can span at most 3456000 frames (four hours at 240 fps)',
    ])
    expect(issues(clip({ speed: 0.5, speedFrom: 1e17, speedCut: -1e17, duration: 20 }))).toEqual([`speedFrom: ${big}`, `speedCut: ${small}`])
    expect(issues(clip({ speed: 0.5, speedFrom: -1, duration: 0 }))).toEqual(['speedFrom: Number must be greater than or equal to 0', 'duration: Number must be greater than or equal to 1'])
  })
})

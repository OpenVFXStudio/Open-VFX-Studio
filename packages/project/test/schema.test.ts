import { describe, expect, it } from 'vitest'
import { ProjectSchema, SequenceSchema, createProject, itemEnd, newId } from '../src/index.js'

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

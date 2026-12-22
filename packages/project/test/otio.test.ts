import { describe, expect, it } from 'vitest'
import { createProject, DEFAULT_TRANSFORM, toOtio, type Asset, type Item, type Sequence } from '../src/index.js'

const asset: Asset = { id: 'a', path: 'media/a.mp4', kind: 'video', durationFrames: 300, srcFps: 30, width: 1920, height: 1080, hasAudio: true, vfr: false, proxy: null, meta: {} }

function setup() {
  const { project, sequence } = createProject('Demo')
  project.assets.a = { ...asset }
  const sequences = new Map<string, Sequence>([[sequence.id, sequence]])
  return { project, sequence, sequences, v1: sequence.tracks[0]!, a1: sequence.tracks[1]!, cc: sequence.tracks[2]! }
}
const clip = (id: string, start: number, i: number, o: number): Item => ({ id, type: 'clip', start, version: 1, asset: 'a', in: i, out: o, volumeDb: 0, transform: DEFAULT_TRANSFORM })

/** Minimal OTIO shape check: every object has OTIO_SCHEMA and the keys its schema requires. */
function checkShape(o: any, path = 'root'): void {
  expect(typeof o.OTIO_SCHEMA, path).toBe('string')
  const req: Record<string, string[]> = {
    'Timeline.1': ['name', 'tracks', 'metadata'],
    'Stack.1': ['name', 'children', 'markers', 'metadata', 'source_range', 'effects', 'enabled'],
    'Track.1': ['name', 'kind', 'children', 'metadata', 'source_range', 'effects', 'enabled'],
    'Clip.1': ['name', 'source_range', 'media_reference', 'metadata', 'effects', 'markers', 'enabled'],
    'Gap.1': ['source_range', 'metadata', 'effects', 'markers', 'enabled'],
    'ExternalReference.1': ['target_url', 'metadata'],
    'RationalTime.1': ['rate', 'value'],
    'TimeRange.1': ['start_time', 'duration'],
    'Marker.2': ['name', 'marked_range', 'color', 'metadata'],
    'LinearTimeWarp.1': ['name', 'effect_name', 'time_scalar', 'metadata'],
  }
  expect(req[o.OTIO_SCHEMA], `${path}: unknown schema ${o.OTIO_SCHEMA}`).toBeDefined()
  for (const k of req[o.OTIO_SCHEMA]!) expect(o, `${path}.${k}`).toHaveProperty(k)
  for (const [k, v] of Object.entries(o)) {
    if (Array.isArray(v)) v.forEach((x, i) => x && typeof x === 'object' && checkShape(x, `${path}.${k}[${i}]`))
    else if (v && typeof v === 'object' && (v as any).OTIO_SCHEMA) checkShape(v, `${path}.${k}`)
  }
}

describe('toOtio', () => {
  it('start 30, in 10, out 40 becomes Gap 30 then Clip(start 10, dur 30) at rate 30', () => {
    const { project, sequence, sequences, v1 } = setup()
    v1.items.push(clip('c1', 30, 10, 40))
    const t: any = toOtio(project, sequences, sequence.id, { sceneFiles: {}, projectDir: 'C:/proj' })
    expect(t.OTIO_SCHEMA).toBe('Timeline.1')
    expect(t.tracks.OTIO_SCHEMA).toBe('Stack.1')
    const track = t.tracks.children[0]
    expect(track.OTIO_SCHEMA).toBe('Track.1')
    expect(track.kind).toBe('Video')
    expect(track.children[0].OTIO_SCHEMA).toBe('Gap.1')
    expect(track.children[0].source_range.duration.value).toBe(30)
    const c = track.children[1]
    expect(c.OTIO_SCHEMA).toBe('Clip.1')
    expect(c.source_range.start_time.value).toBe(10)
    expect(c.source_range.duration.value).toBe(30)
    expect(c.source_range.duration.rate).toBe(30)
    expect(c.media_reference.OTIO_SCHEMA).toBe('ExternalReference.1')
    expect(c.media_reference.target_url).toBe('file:///C:/proj/media/a.mp4')
    checkShape(t)
  })

  it('a keyed volume is written as its first value, a number', () => {
    const { project, sequence, sequences, v1 } = setup()
    v1.items.push({ ...clip('c1', 0, 0, 30), volumeDb: { keys: [{ f: 0, v: -6 }, { f: 10, v: 0 }] } } as Item)
    const t: any = toOtio(project, sequences, sequence.id, { sceneFiles: {} })
    expect(t.tracks.children[0].children[0].metadata.ovs.volumeDb).toBe(-6)
  })
  it('a constant speed is a LinearTimeWarp over (in, duration); a ramp keeps its fields in metadata.ovs', () => {
    const { project, sequence, sequences, v1 } = setup()
    const ramp = { keys: [{ f: 0, v: 1 }, { f: 20, v: 0.5 }] }
    v1.items.push({ ...clip('c1', 0, 10, 40), speed: 0.5, speedFrom: 10, duration: 60 } as Item, { ...clip('c2', 60, 0, 30), speed: ramp, speedFrom: 0, speedCut: 3, duration: 40 } as Item)
    const t: any = toOtio(project, sequences, sequence.id, { sceneFiles: {} })
    const [c1, c2] = t.tracks.children[0].children
    expect([c1.source_range.start_time.value, c1.source_range.duration.value]).toEqual([10, 60])
    expect(c1.effects).toEqual([{ OTIO_SCHEMA: 'LinearTimeWarp.1', name: '', effect_name: 'LinearTimeWarp', time_scalar: 0.5, metadata: {} }])
    expect(c1.metadata.ovs).toEqual({ item: 'c1', volumeDb: 0 })
    expect([c2.source_range.start_time.value, c2.source_range.duration.value]).toEqual([0, 40])
    expect(c2.effects).toEqual([])
    expect(c2.metadata.ovs).toEqual({ item: 'c2', volumeDb: 0, speed: ramp, speedFrom: 0, speedCut: 3 })
    checkShape(t)
  })

  it('adjacent clips have no gap; audio track is Audio; caption track is not a track', () => {
    const { project, sequence, sequences, v1, a1 } = setup()
    v1.items.push(clip('c1', 0, 0, 30), clip('c2', 30, 0, 30))
    a1.items.push(clip('c3', 0, 0, 60))
    const t: any = toOtio(project, sequences, sequence.id, { sceneFiles: {} })
    expect(t.tracks.children).toHaveLength(2)
    expect(t.tracks.children[0].children.map((c: any) => c.OTIO_SCHEMA)).toEqual(['Clip.1', 'Clip.1'])
    expect(t.tracks.children[1].kind).toBe('Audio')
  })

  it('captions and markers become markers; scenes use the rendered file; nested sequences become Stacks', () => {
    const { project, sequence, sequences, v1, cc } = setup()
    cc.items.push({ id: 'cap', type: 'caption', start: 15, version: 1, duration: 45, text: 'Hello', style: 'default' })
    sequence.markers.push({ id: 'm', at: 5, label: 'Intro', kind: 'chapter' })
    v1.items.push({ id: 's1', type: 'scene', start: 0, version: 1, src: 'scenes/title.tsx', duration: 60, props: {}, transform: DEFAULT_TRANSFORM })
    const inner: Sequence = { id: 'q2', name: 'Inner', tracks: [{ id: 'ti', kind: 'video', name: 'V1', muted: false, items: [clip('ic', 0, 0, 20)] }], markers: [], comments: [] }
    sequences.set('q2', inner)
    v1.items.push({ id: 'n1', type: 'sequence', start: 60, version: 1, sequence: 'q2', in: 0, out: 20 })
    const t: any = toOtio(project, sequences, sequence.id, { sceneFiles: { 's1': 'C:/p/cache/scenes/x.mov' } })
    expect(t.tracks.markers.map((m: any) => [m.name, m.marked_range.start_time.value, m.marked_range.duration.value])).toEqual([['Intro', 5, 0], ['Hello', 15, 45]])
    const kids = t.tracks.children[0].children
    expect(kids[0].media_reference.target_url).toBe('file:///C:/p/cache/scenes/x.mov')
    expect(kids[1].OTIO_SCHEMA).toBe('Stack.1')
    expect(kids[1].source_range.duration.value).toBe(20)
    expect(kids[1].children[0].children[0].OTIO_SCHEMA).toBe('Clip.1')
    checkShape(t)
  })

  it("a track's and a marker's own fields and a clip's link ride in metadata.ovs, only when set", () => {
    const { project, sequence, sequences, v1, a1 } = setup()
    v1.items.push({ ...clip('c1', 0, 0, 30), link: 'L' } as Item, clip('c2', 30, 0, 30))
    Object.assign(v1, { locked: true, solo: true, ripple: false, height: 60, color: '#112233', group: 'Talk' })
    sequence.markers.push({ id: 'm', at: 5, label: 'x', kind: 'marker', color: '#00ff00' }, { id: 'n', at: 6, label: 'y', kind: 'marker' })
    const t: any = toOtio(project, sequences, sequence.id, { sceneFiles: {} })
    const [v, a] = t.tracks.children
    expect(v.metadata.ovs).toEqual({ track: v1.id, locked: true, solo: true, ripple: false, height: 60, color: '#112233', group: 'Talk' })
    expect(a.metadata.ovs).toStrictEqual({ track: a1.id })
    expect(v.children[0].metadata.ovs.link).toBe('L')
    expect(v.children[1].metadata.ovs).not.toHaveProperty('link')
    expect(t.tracks.markers.map((m: any) => m.metadata.ovs)).toStrictEqual([{ kind: 'marker', color: '#00ff00' }, { kind: 'marker' }])
    checkShape(t)
  })

  it('throws for a scene without a rendered file and for a self-containing sequence', () => {
    const { project, sequence, sequences, v1 } = setup()
    v1.items.push({ id: 's1', type: 'scene', start: 0, version: 1, src: 'scenes/t.tsx', duration: 10, props: {}, transform: DEFAULT_TRANSFORM })
    expect(() => toOtio(project, sequences, sequence.id, { sceneFiles: {} })).toThrow(/rendered file/)
    v1.items.length = 0
    v1.items.push({ id: 'n', type: 'sequence', start: 0, version: 1, sequence: sequence.id, in: 0, out: 5 })
    expect(() => toOtio(project, sequences, sequence.id, { sceneFiles: {} })).toThrow(/contains itself/)
  })

  it('nested sequence with in > 0 keeps source_range, and a gap follows a nested stack', () => {
    const { project, sequence, sequences, v1 } = setup()
    const inner: Sequence = { id: 'q2', name: 'Inner', tracks: [{ id: 'ti', kind: 'video', name: 'V1', muted: false, items: [clip('ic', 0, 0, 100)] }], markers: [], comments: [] }
    sequences.set('q2', inner)
    v1.items.push({ id: 'n1', type: 'sequence', start: 0, version: 1, sequence: 'q2', in: 20, out: 50 }, clip('c2', 40, 0, 10))
    const t: any = toOtio(project, sequences, sequence.id, { sceneFiles: {} })
    const kids = t.tracks.children[0].children
    expect(kids.map((k: any) => k.OTIO_SCHEMA)).toEqual(['Stack.1', 'Gap.1', 'Clip.1'])
    expect([kids[0].source_range.start_time.value, kids[0].source_range.duration.value]).toEqual([20, 30])
    expect(kids[1].source_range.duration.value).toBe(10)
    checkShape(t)
  })

  it('throws on overlapping items and on a clip out beyond its asset', () => {
    const { project, sequence, sequences, v1 } = setup()
    v1.items.push(clip('c1', 0, 0, 30), clip('c2', 20, 0, 30))
    expect(() => toOtio(project, sequences, sequence.id, { sceneFiles: {} })).toThrow(/overlap/)
    v1.items.length = 0
    v1.items.push(clip('c3', 0, 0, 301))
    expect(() => toOtio(project, sequences, sequence.id, { sceneFiles: {} })).toThrow(/exceeds asset/)
  })
})

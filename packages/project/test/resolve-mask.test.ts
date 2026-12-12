// VFX spec: resolve carries a clip's mask to its video layer, and silent clips give no audio layer.
import { describe, expect, it } from 'vitest'
import { createProject, DEFAULT_TRANSFORM, type Asset } from '../src/index.js'
import { resolveTimeline } from '../src/resolve.js'

const asset = (id: string, over: Partial<Asset> = {}): Asset => ({
  id, path: `media/${id}.mp4`, kind: 'video', durationFrames: 300, srcFps: 30, width: 1920, height: 1080, hasAudio: true, vfr: false, proxy: null, meta: {}, ...over,
})

function setup(clipOver: Record<string, unknown>) {
  const { project, sequence } = createProject('t')
  project.assets.a1 = asset('a1')
  project.assets.k1 = asset('k1', { path: 'generated/j/mask.mkv', hasAudio: false, role: 'mask', of: 'a1', maskFromSec: 1, maskToSec: 3 })
  sequence.tracks[0]!.items.push({ id: 'c1', type: 'clip', asset: 'a1', start: 0, version: 1, in: 0, out: 60, volumeDb: 0, transform: DEFAULT_TRANSFORM, ...clipOver } as never)
  return { project, sequences: new Map([[sequence.id, sequence]]), seq: sequence.id }
}

describe('resolve: masks and silent clips', () => {
  it('carries the mask to the video layer', () => {
    const s = setup({ mask: { asset: 'k1', invert: true, feather: 4, grow: -2 } })
    const layers = resolveTimeline(s.project, s.sequences, s.seq, { start: 0, end: 60 }, 'C:/proj')
    const v = layers.find((l) => l.kind === 'video')!
    expect(v.mask).toEqual({ file: 'C:/proj/generated/j/mask.mkv', assetId: 'k1', fromSec: 1, toSec: 3, invert: true, feather: 4, grow: -2 })
    expect(layers.find((l) => l.kind === 'audio')!.mask).toBeUndefined()
  })

  it('a silent clip has no audio layer', () => {
    const s = setup({ audio: false })
    expect(resolveTimeline(s.project, s.sequences, s.seq, { start: 0, end: 60 }).map((l) => l.kind)).toEqual(['video'])
  })

  it('a missing mask asset is Invalid', () => {
    const s = setup({ mask: { asset: 'gone', invert: false, feather: 2, grow: 0 } })
    expect(() => resolveTimeline(s.project, s.sequences, s.seq, { start: 0, end: 60 })).toThrow('mask asset gone not found')
  })
})

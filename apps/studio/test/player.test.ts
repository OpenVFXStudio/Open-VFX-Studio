import { describe, expect, it } from 'vitest'
import { layersAt, needsResync, dbToVolume, followLinked, sceneStandby, type LayerSource } from '../src/preview/player'
import { buildFixture } from './fixtures'

const fx = buildFixture()
const src: LayerSource = { project: fx.project, sequences: fx.sequences, currentSequence: fx.seqId }

describe('player.layersAt', () => {
  it('returns the scene iframe and two videos for a frame where they overlap, bottom to top', () => {
    const ls = layersAt(150, src)
    expect(ls.map((l) => [l.type, l.itemId])).toEqual([['video', 'clipA'], ['video', 'clipB'], ['scene', 'scene1'], ['caption', 'cap1']])
    expect(ls.filter((l) => l.type === 'video')).toHaveLength(2)
    expect(ls.filter((l) => l.type === 'scene')).toHaveLength(1)
    expect(ls.map((l) => l.z)).toEqual([...ls.map((l) => l.z)].sort((a, b) => a - b))
  })

  it('drops layers that are not active at the frame', () => {
    expect(layersAt(10, src).map((l) => l.itemId)).toEqual(['clipA'])
    expect(layersAt(60, src).map((l) => l.itemId)).toEqual(['clipA', 'scene1'])
    expect(layersAt(400, src)).toEqual([])
  })

  it('maps asset ids to proxy-or-original project paths and computes source time / scene frame / volume', () => {
    const [a, b, s] = layersAt(150, src)
    expect(a).toMatchObject({ type: 'video', assetId: 'a', variant: 'proxy', path: 'cache/proxies/a.mp4', mediaSec: 5, volume: 1, hasAudio: true })
    expect(b).toMatchObject({ type: 'video', assetId: 'b', variant: 'original', path: 'media/한 글.mp4' })
    expect(b!.type === 'video' && b!.mediaSec).toBeCloseTo((30 + 50) / 30)
    expect(b!.type === 'video' && b!.volume).toBeCloseTo(dbToVolume(-6))
    expect(s).toMatchObject({ type: 'scene', src: 'scenes/title.tsx', props: { title: 'Hi' }, sceneFrame: 100, duration: 200 })
  })

  it('computes normalized bounds from transform and asset aspect (fit inside scale x frame)', () => {
    const [a, b] = layersAt(150, src)
    expect(a!.bounds).toEqual({ x: 0, y: 0, w: 1, h: 1 })
    // 1080x1920 portrait asset at scale .5 of 1920x1080 -> height 540px, width 303.75px, centred at (960+480, 540-270)
    const bb = b!.bounds!
    expect(bb.h).toBeCloseTo(0.5)
    expect(bb.w).toBeCloseTo(303.75 / 1920)
    expect(bb.x + bb.w / 2).toBeCloseTo(1440 / 1920)
    expect(bb.y + bb.h / 2).toBeCloseTo(270 / 1080)
  })

  it('carries the proxy height, so a proxy made again (at the project height) loads under a new URL', () => {
    const project = structuredClone(fx.project)
    project.assets.a!.meta = { ...project.assets.a!.meta, proxyHeight: 1080 }
    const [a, b] = layersAt(150, { ...src, project })
    expect(a).toMatchObject({ type: 'video', variant: 'proxy', version: '1080' })
    expect(b).toMatchObject({ type: 'video', variant: 'original', version: '' })
  })

  it('a keyed volume follows the playhead', () => {
    // clipB (in 30, from frame 100) fades from -30 dB at source frame 30 to 0 dB at source frame 90 (timeline 100..160).
    const sequences = structuredClone(fx.sequences)
    const clip = sequences.get(fx.seqId)!.tracks.flatMap((t) => t.items).find((i) => i.id === 'clipB') as any
    clip.volumeDb = { keys: [{ f: 30, v: -30 }, { f: 90, v: 0 }] }
    const volumeAt = (frame: number) => {
      const b = layersAt(frame, { ...src, sequences }).find((l) => l.itemId === 'clipB')!
      return b.type === 'video' ? b.volume : NaN
    }
    expect(volumeAt(100)).toBeCloseTo(dbToVolume(-30))
    expect(volumeAt(130)).toBeCloseTo(dbToVolume(-15))
    expect(volumeAt(160)).toBeCloseTo(1)
    expect(volumeAt(250)).toBeCloseTo(1)
  })

  it('is empty without a project', () => {
    expect(layersAt(0, { project: null, sequences: new Map(), currentSequence: null })).toEqual([])
  })
})

describe('player helpers', () => {
  it('lets playing media run: the frame-stepped playhead lagging by a frame or two is not drift', () => {
    // Each re-seek of a playing <audio>/<video> is an audible click; seeking every other frame crackled (91 seeks in 6 s).
    expect(needsResync(5.0, 5.0 + 1.5 / 30, 30)).toBe(false)
    expect(needsResync(5.1, 5.0, 30)).toBe(false)
    expect(needsResync(5.0, 5.0 + 0.14, 30)).toBe(false)
  })
  it('re-syncs playing media that has really drifted, by more than 0.15 s or a frame', () => {
    expect(needsResync(5.0, 5.2, 30)).toBe(true)
    expect(needsResync(5.3, 5.0, 60)).toBe(true)
    // At a very low frame rate one frame is the larger step.
    expect(needsResync(5.0, 5.18, 4)).toBe(false)
    expect(needsResync(5.0, 5.3, 4)).toBe(true)
  })
  it('converts dB to linear volume clamped to 1', () => {
    expect(dbToVolume(0)).toBe(1)
    expect(dbToVolume(6)).toBe(1)
    expect(dbToVolume(-20)).toBeCloseTo(0.1)
  })
})

describe('masks in the preview (VFX spec)', () => {
  function masked(fromSec: number, toSec: number) {
    const f = buildFixture()
    const project = structuredClone(f.project)
    project.assets.ka = { ...project.assets.a!, id: 'ka', path: 'generated/j/mask.mkv', proxy: null, hasAudio: false, role: 'mask', of: 'a', maskFromSec: fromSec, maskToSec: toSec }
    const seqs = structuredClone(f.sequences)
    const clip = seqs.get(f.seqId)!.tracks.flatMap((t) => t.items).find((i) => i.id === 'clipA') as any
    clip.mask = { asset: 'ka', invert: true, feather: 3, grow: 1 }
    return { project, sequences: seqs, currentSequence: f.seqId } as LayerSource
  }

  it('a masked video carries its mask', () => {
    const a = layersAt(150, masked(4, 6)).find((l) => l.itemId === 'clipA')!
    expect(a).toMatchObject({ type: 'video', mask: { assetId: 'ka', fromSec: 4, toSec: 6, invert: true, feather: 3, grow: 1 } })
  })

  it('shows nothing of a masked clip outside its mask range, as the render', () => {
    // At frame 150 clipA shows source 5 s; a mask covering 6–8 s keeps nothing there.
    expect(layersAt(150, masked(6, 8)).map((l) => l.itemId)).not.toContain('clipA')
  })

  it('a linked copy follows its original within half a frame', () => {
    expect(followLinked(5.0, 5.0 + 0.4 / 30, 30)).toBeNull()
    expect(followLinked(5.0, 5.0 + 0.6 / 30, 30)).toBeCloseTo(5.0 + 0.6 / 30)
  })

  it('a silent clip (Subject on top copy) is marked so its video plays no sound (final review)', () => {
    const src = masked(4, 6)
    const clip = src.sequences.get(src.currentSequence!)!.tracks.flatMap((t) => t.items).find((i) => i.id === 'clipA') as any
    clip.audio = false
    const a = layersAt(150, src).find((l) => l.itemId === 'clipA')!
    expect(a).toMatchObject({ type: 'video', silent: true })
  })

  it('a masked image carries its mask too (final review)', () => {
    const f = buildFixture()
    const project = structuredClone(f.project)
    project.assets.img = { ...project.assets.a!, id: 'img', kind: 'image', path: 'media/logo.png', proxy: null, hasAudio: false }
    project.assets.ki = { ...project.assets.a!, id: 'ki', kind: 'image', path: 'generated/j/mask.png', proxy: null, hasAudio: false, role: 'mask', of: 'img', maskFromSec: 0, maskToSec: 0 }
    const seqs = structuredClone(f.sequences)
    const clip = seqs.get(f.seqId)!.tracks.flatMap((t) => t.items).find((i) => i.id === 'clipA') as any
    clip.asset = 'img'
    clip.mask = { asset: 'ki', invert: false, feather: 2, grow: 0 }
    const a = layersAt(150, { project, sequences: seqs, currentSequence: f.seqId }).find((l) => l.itemId === 'clipA')!
    expect(a).toMatchObject({ type: 'image', mask: { assetId: 'ki' } })
  })
})

describe('player.sceneStandby', () => {
  // Scenes near the playhead are loaded before it reaches them, so they show at once (a scene page takes a moment
  // to build: the preview was black for 0.2–0.5 s when the playhead entered one).
  const fx = buildFixture()
  const src: LayerSource = { project: fx.project, sequences: fx.sequences, currentSequence: fx.seqId }
  it('lists a scene just ahead, on its first frame', () => {
    const s = sceneStandby(10, src)
    expect(s.map((l) => [l.itemId, l.sceneFrame])).toEqual([['scene1', 0]])
  })
  it('leaves out a scene that is on screen', () => {
    expect(sceneStandby(60, src)).toEqual([])
  })
  it('keeps a scene just behind on its last frame', () => {
    expect(sceneStandby(300, src).map((l) => [l.itemId, l.sceneFrame])).toEqual([['scene1', 199]])
  })
})


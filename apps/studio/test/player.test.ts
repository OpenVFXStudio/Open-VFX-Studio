import { describe, expect, it } from 'vitest'
import { NEUTRAL, type FrameValues } from '@ovs/project/values'
import { withSpeed } from '@ovs/project/timemap'
import { valueAt, type Keyed } from '@ovs/project/keys'
import type { ClipItem } from '@ovs/project'
import { cutsAhead, effectCrop, effectStandby, effectTiming, framesPast, layersAt, transportClock, madeMedia, madeMediaChanged, mediaTiming, onMadeMedia, maskRequest, maskedReady, MAX_EFFECT_HOSTS, mediaStep, needsResync, dbToVolume, followLinked, shownClocks, shownTime, videoClocks, placeStyle, sceneStandby, sequenceEnd, shownPicture, speedKey, speedReady, speedRequest, type LayerSource, type PlayerLayer } from '../src/preview/player'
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

  it('and its colours: one made again at the same height loads under a new URL too', () => {
    const project = structuredClone(fx.project)
    project.assets.a!.meta = { ...project.assets.a!.meta, proxyHeight: 1080, proxyColour: 'bt709' }
    expect(layersAt(150, { ...src, project })[0]).toMatchObject({ variant: 'proxy', version: '1080-bt709' })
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

  it('values follow keys at the frame', () => {
    // clipA (in 0, from frame 0) moves x from 0 to 100 over source frames 0..10; it is flipped and screened.
    const sequences = structuredClone(fx.sequences)
    const clip = sequences.get(fx.seqId)!.tracks.flatMap((t) => t.items).find((i) => i.id === 'clipA') as any
    clip.transform = { ...clip.transform, x: { keys: [{ f: 0, v: 0 }, { f: 10, v: 100 }] }, flipX: true, blend: 'screen' }
    const at = (frame: number) => layersAt(frame, { ...src, sequences }).find((l) => l.itemId === 'clipA')!
    expect(at(5).values.x).toBe(50)
    expect(at(0).values.x).toBe(0)
    expect(at(20).values.x).toBe(100)
    expect(at(5)).toMatchObject({ flipX: true, blend: 'screen', picture: { w: 1920, h: 1080 } })
    // Its on-screen box moves with it.
    expect(at(5).bounds!.x).toBeCloseTo(50 / 1920)
  })

  it('is empty without a project', () => {
    expect(layersAt(0, { project: null, sequences: new Map(), currentSequence: null })).toEqual([])
  })
})

describe('player.placeStyle', () => {
  const W = 1920
  const H = 1080
  const v = (o: Partial<FrameValues>): FrameValues => ({ ...NEUTRAL, ...o })
  const pc = (s: unknown) => Number(String(s).replace('%', '')) / 100

  it('fits the picture and centres it', () => {
    // A 1080×1920 portrait picture fits the 1920×1080 frame at 0.5625: 607.5 × 1080, then scale 0.5 by transform.
    const { box, inner } = placeStyle(v({ x: 480, y: -270, scale: 0.5, opacity: 0.8 }), {}, { w: 1080, h: 1920 }, W, H)
    expect(box).toMatchObject({ position: 'absolute', left: '75%', top: '25%', width: '31.640625%', height: '100%', opacity: 0.8 })
    expect(box.transform).toBe('translate(-50%, -50%) scale(0.5, 0.5) rotate(0deg)')
    expect(box.transformOrigin).toBeUndefined()
    expect(box.clipPath).toBeUndefined()
    expect(box.mixBlendMode).toBeUndefined()
    expect(inner).toEqual({ width: '100%', height: '100%' })
    // An unknown size takes the whole frame (its media fits with `contain`, as before).
    expect(placeStyle(v({}), {}, null, W, H).box).toMatchObject({ left: '50%', top: '50%', width: '100%', height: '100%' })
  })

  it('anchor is the transform origin', () => {
    const { box } = placeStyle(v({ anchorX: 96, anchorY: -54 }), {}, { w: 1920, h: 1080 }, W, H)
    // Project pixels from the picture's centre, as % of the box (the picture as fitted).
    expect(box.transformOrigin).toBe('55% 45%')
    // Moving the anchor alone moves nothing: the box is where it was.
    expect(box).toMatchObject({ left: '50%', top: '50%', transform: 'translate(-50%, -50%) scale(1, 1) rotate(0deg)' })
  })

  /** Where CSS puts the picture's centre (layout corner + origin + translate + S·R·(centre − origin)), read back
   *  from the style strings, and where the render's `place` (ovs-render compose/chain.rs) puts it: frame centre +
   *  (x, y) + a − M·a, M = diag(sx, sy)·R. */
  function centres(val: FrameValues, picture: { w: number; h: number }) {
    const { box } = placeStyle(val, {}, picture, W, H)
    const [sx, sy] = [val.scale * val.scaleX, val.scale * val.scaleY]
    const bw = pc(box.width) * W
    const bh = pc(box.height) * H
    const [ox, oy] = box.transformOrigin ? (String(box.transformOrigin).split(' ').map((s, i) => pc(s) * (i === 0 ? bw : bh)) as [number, number]) : [bw / 2, bh / 2]
    const a = (val.rotation * Math.PI) / 180
    const turn = (x: number, y: number) => [x * Math.cos(a) - y * Math.sin(a), x * Math.sin(a) + y * Math.cos(a)] as const
    const [rx, ry] = turn(bw / 2 - ox, bh / 2 - oy)
    const css = { x: pc(box.left) * W + ox - bw / 2 + sx * rx, y: pc(box.top) * H + oy - bh / 2 + sy * ry }
    const [ax, ay] = turn(val.anchorX, val.anchorY)
    const render = { x: W / 2 + val.x + val.anchorX - sx * ax, y: H / 2 + val.y + val.anchorY - sy * ay }
    return { box, css, render }
  }

  it('width and height scale after rotation', () => {
    const val = v({ x: 100, y: -40, scale: 2, scaleX: 1.5, scaleY: 0.75, rotation: 30, anchorX: 200, anchorY: 50 })
    const { box, css, render } = centres(val, { w: 1280, h: 720 })
    // CSS applies the list right to left: turn first, then scale in frame axes (the render: rotate, then scale).
    expect(box.transform).toBe('translate(-50%, -50%) scale(3, 1.5) rotate(30deg)')
    expect(css.x).toBeCloseTo(render.x, 3)
    expect(css.y).toBeCloseTo(render.y, 3)
  })

  it('anchor on a letterboxed picture: % of the fitted picture, not of the frame', () => {
    // A 1000×1000 picture fits the 1920×1080 frame at 1.08: a 1080 × 1080 box, 56.25 % wide.
    const val = v({ x: -30, y: 12, scale: 1.25, scaleX: 0.8, scaleY: 1.4, rotation: -20, anchorX: 40, anchorY: -20 })
    const { box, css, render } = centres(val, { w: 1000, h: 1000 })
    expect(box).toMatchObject({ width: '56.25%', height: '100%', transformOrigin: '53.703704% 48.148148%' })
    expect(css.x).toBeCloseTo(render.x, 3)
    expect(css.y).toBeCloseTo(render.y, 3)
    // The anchor alone, on the letterboxed picture, still moves nothing.
    const still = centres(v({ anchorX: 40, anchorY: -20 }), { w: 1000, h: 1000 })
    expect(still.css.x).toBeCloseTo(W / 2, 3)
    expect(still.css.y).toBeCloseTo(H / 2, 3)
  })

  it('the picture as shown: a turned phone video keeps its source pixels, the other way round', () => {
    // The asset holds the coded size (1920×1080); the loaded media (autorotated, maybe a smaller proxy) is portrait.
    expect(shownPicture({ w: 1920, h: 1080 }, { w: 608, h: 1080 })).toEqual({ w: 1080, h: 1920 })
    // Same way round: the asset's own size (the render crops its source pixels, not the proxy's).
    expect(shownPicture({ w: 1920, h: 1080 }, { w: 1280, h: 720 })).toEqual({ w: 1920, h: 1080 })
    // Not loaded yet, or a square either side: the asset's; no asset size: the media's.
    expect(shownPicture({ w: 1920, h: 1080 }, null)).toEqual({ w: 1920, h: 1080 })
    expect(shownPicture({ w: 1000, h: 1000 }, { w: 500, h: 600 })).toEqual({ w: 1000, h: 1000 })
    expect(shownPicture(null, { w: 1080, h: 1920 })).toEqual({ w: 1080, h: 1920 })
    expect(shownPicture(null, { w: 0, h: 0 })).toBeNull()
  })

  it('takes the shape the media is shown in when its pixels are not square', () => {
    // HDV: stored 1440x1080, shown 16:9. The preview copy is smaller and keeps that shape.
    expect(shownPicture({ w: 1440, h: 1080 }, { w: 960, h: 540 })).toEqual({ w: 1920, h: 1080 })
    // DV: pixels higher than wide. The render makes it higher, never narrower.
    expect(shownPicture({ w: 720, h: 480 }, { w: 640, h: 480 })).toEqual({ w: 720, h: 540 })
    expect(shownPicture({ w: 1440, h: 1080 }, { w: 1080, h: 1920 })).toEqual({ w: 1080, h: 1920 })
    // A small preview copy's rounded side is no other shape.
    expect(shownPicture({ w: 1918, h: 1080 }, { w: 158, h: 90 })).toEqual({ w: 1918, h: 1080 })
  })

  it('crop is an inset outside the flipped picture (crop after flip, as the render)', () => {
    // flipX with cropLeft: the left of the picture as shown is cut, not the left of the source.
    const { box, inner } = placeStyle(v({ cropLeft: 0.25 }), { flipX: true }, { w: 1920, h: 1080 }, W, H)
    expect(box.clipPath).toBe('inset(0% 0% 0% 25%)')
    expect(inner).toEqual({ width: '100%', height: '100%', transform: 'scale(-1, 1)' })
    expect(placeStyle(v({}), { flipY: true }, null, W, H).inner.transform).toBe('scale(1, -1)')
  })

  it('crops cover part source pixels, as the render’s boxes do', () => {
    // drawbox truncates its position toward zero: 6.4 px of a 100 px picture covers 7 columns, 0.32 px covers 1.
    const { box } = placeStyle(v({ cropLeft: 0.064, cropRight: 0.0032, cropTop: 0.1 }), {}, { w: 100, h: 50 }, W, H)
    expect(box.clipPath).toBe('inset(10% 1% 0% 7%)')
    // Out of range sides are clamped to 0..1; with no known size the fractions are used as they are.
    expect(placeStyle(v({ cropBottom: 1.5, cropLeft: 0.064 }), {}, null, W, H).box.clipPath).toBe('inset(0% 0% 100% 6.4%)')
  })

  it('blend add is plus-lighter', () => {
    const blend = (b: 'normal' | 'add' | 'screen' | 'multiply' | undefined) => placeStyle(v({}), { blend: b }, null, W, H).box.mixBlendMode
    expect(blend('add')).toBe('plus-lighter')
    expect(blend('screen')).toBe('screen')
    expect(blend('multiply')).toBe('multiply')
    expect(blend('normal')).toBeUndefined()
    expect(blend(undefined)).toBeUndefined()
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
  it('re-seeks a muted video whose sound is its speed WAV past two frames and one of its own (a re-seek makes no click)', () => {
    // 7-9 frames behind at 0.25x were seen with the 0.15 s tolerance; the picture must stay with its WAV. Its time is
    // read in steps of its own frames while a ramp changes its rate: one of them (4 timeline frames at 0.25x) is not drift.
    expect(needsResync(5.0, 5.0 + 2.5 / 30, 30, true)).toBe(false)
    expect(needsResync(5.0, 5.0 + 3.5 / 30, 30, true)).toBe(true)
    expect(needsResync(5.0, 5.0 + 5.5 / 30, 30, true, 0.25)).toBe(false)
    expect(needsResync(5.0, 5.0 + 6.5 / 30, 30, true, 0.25)).toBe(true)
    expect(needsResync(5.0, 5.15, 30, true)).toBe(true)
    // Media playing its own sound keeps the click-free tolerance.
    expect(needsResync(5.0, 5.1, 30)).toBe(false)
  })
  it('converts dB to a linear gain, above 1 for positive dB (the render applies the full gain too)', () => {
    expect(dbToVolume(0)).toBe(1)
    expect(dbToVolume(6)).toBeCloseTo(1.995, 3)
    expect(dbToVolume(10)).toBeCloseTo(3.162, 3)
    expect(dbToVolume(-20)).toBeCloseTo(0.1)
    expect(dbToVolume(-Infinity)).toBe(0)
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

  it('a clip is shown where its effect host\'s video is, else where its own element is (the ghost of 2026-12-21)', () => {
    // A Subject-on-top copy follows the picture the viewer sees of its original. With page effects that picture is
    // the effect host's own video, which runs apart from the clip's hidden element: following the element left the
    // copy one to two frames off, a double of the person while playing.
    const el = document.createElement('video')
    el.currentTime = 2
    videoClocks.set('orig', { el, clock: { base: 1, sign: 1 } })
    try {
      expect(shownTime('orig')).toBeCloseTo(3, 9)
      shownClocks.set('orig', () => 3.25)
      expect(shownTime('orig')).toBeCloseTo(3.25, 9)
      expect(shownTime('none')).toBeUndefined()
    } finally {
      videoClocks.delete('orig')
      shownClocks.delete('orig')
    }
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

  it('with a solo track, the other pictures stay and play muted, as the render sounds; nested sequences too', () => {
    const silent = (change: (s: ReturnType<typeof buildFixture>) => void) => {
      const f = buildFixture()
      change(f)
      return layersAt(150, { project: f.project, sequences: f.sequences, currentSequence: f.seqId })
        .filter((l) => l.type === 'video')
        .map((l) => [l.itemId, l.type === 'video' && !!l.silent])
    }
    const main = (f: ReturnType<typeof buildFixture>) => f.sequences.get(f.seqId)!
    expect(silent(() => undefined)).toEqual([['clipA', false], ['clipB', false]])
    expect(silent((f) => void (main(f).tracks[1]!.solo = true))).toEqual([['clipA', true], ['clipB', false]])
    // A clip inside a nested sequence whose track is not heard, and one whose own sound is off there.
    const nest = (f: ReturnType<typeof buildFixture>) => {
      const inner = structuredClone({ ...main(f), id: 'qIn' })
      inner.tracks = inner.tracks.slice(0, 2)
      f.sequences.set('qIn', inner)
      const t = main(f).tracks
      t[0]!.items = [{ id: 'n1', type: 'sequence', start: 0, version: 1, sequence: 'qIn', in: 0, out: 300 }]
      t[1]!.items = []
      return { inner, tracks: t }
    }
    expect(silent((f) => void nest(f))).toEqual([['clipA', false], ['clipB', false]])
    expect(silent((f) => void (nest(f).tracks[1]!.solo = true))).toEqual([['clipA', true], ['clipB', true]])
    expect(silent((f) => void (nest(f).inner.tracks[0]!.solo = true))).toEqual([['clipA', false], ['clipB', true]])
    expect(silent((f) => void ((nest(f).inner.tracks[0]!.items[0] as ClipItem).audio = false))).toEqual([['clipA', true], ['clipB', false]])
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

describe('player.cutsAhead', () => {
  const T = { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 }
  /** Clips of `len` frames one after the other, on `rows` tracks. */
  const many = (len: number, rows = 1): LayerSource => {
    const f = buildFixture()
    const items = (r: number) => Array.from({ length: 20 }, (_, i) => ({ id: `c${r}-${i}`, type: 'clip', start: i * len, version: 1, asset: 'a', in: 0, out: len, volumeDb: 0, transform: T }))
    const seq = { ...f.sequences.get(f.seqId)!, tracks: Array.from({ length: rows }, (_, r) => ({ id: `t${r}`, kind: 'video', name: 't', muted: false, items: items(r) })) }
    return { project: f.project, sequences: new Map([[seq.id, seq]]), currentSequence: seq.id } as never
  }
  it('the cuts of the next two seconds, further at a higher speed, never past where playback goes back', () => {
    expect(cutsAhead(0, 1, 1e9, many(50))).toEqual([50])
    expect(cutsAhead(50, 1, 1e9, many(50))).toEqual([100])
    expect(cutsAhead(0, 2, 1e9, many(50))).toEqual([50, 100])
    expect(cutsAhead(0, 1, 50, many(50))).toEqual([])
    expect(cutsAhead(0, 1, 1e9, many(100))).toEqual([])
  })
  it('as playback goes on none is missed where the resolved window ends', () => {
    const src = many(50)
    for (let f = 0; f < 900; f++) expect(cutsAhead(f, 1, 1e9, src)[0], `at ${f}`).toBe((Math.floor(f / 50) + 1) * 50)
  })
  it('few of quick cuts; all that the next one needs', () => {
    expect(cutsAhead(0, 1, 1e9, many(5))).toHaveLength(6)
    expect(cutsAhead(0, 1, 1e9, many(20, 4))).toEqual([20])
    expect(cutsAhead(0, 1, 1e9, many(20, 9))).toEqual([20])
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


describe('sequenceEnd', () => {
  const T = { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 }
  const seq = (items: unknown[]) => ({ id: 'q', name: 'Main', tracks: [{ id: 't', kind: 'video', name: 'V1', muted: false, items }], markers: [], comments: [] }) as never
  it('ends at a slowed clip last on the timeline (its duration, not its source range)', () => {
    const slow = { id: 'c2', type: 'clip', start: 30, version: 1, asset: 'a', in: 0, out: 30, volumeDb: 0, transform: T, speed: 0.5, speedFrom: 0, duration: 60 }
    const plain = { id: 'c1', type: 'clip', start: 0, version: 1, asset: 'a', in: 10, out: 40, volumeDb: 0, transform: T }
    expect(sequenceEnd(seq([plain, slow]))).toBe(90)
    expect(sequenceEnd(seq([plain]))).toBe(30)
    expect(sequenceEnd(seq([{ id: 'n', type: 'sequence', start: 5, version: 1, sequence: 'x', in: 2, out: 12 }]))).toBe(15)
    expect(sequenceEnd(undefined)).toBe(0)
  })
})

describe('speed in the preview (clip speed, stage 2)', () => {
  // clipB: asset b (with sound), from timeline frame 100, source 30..330, at 30 fps.
  function sped(speed: Keyed, edit?: (c: any) => void): LayerSource {
    const f = buildFixture()
    const seqs = structuredClone(f.sequences)
    const track = seqs.get(f.seqId)!.tracks.find((t) => t.items.some((i) => i.id === 'clipB'))!
    const at = track.items.findIndex((i) => i.id === 'clipB')
    const clip = withSpeed(track.items[at] as ClipItem, speed, null) as any
    edit?.(clip)
    track.items[at] = clip
    return { project: f.project, sequences: seqs, currentSequence: f.seqId }
  }
  const of = (ls: PlayerLayer[], type: string) => ls.filter((l) => l.itemId === 'clipB' && l.type === type)

  it('a 0.5x clip shows the frame its time map gives and plays at half rate, its own sound', () => {
    const ls = layersAt(103, sped(0.5))
    const [v] = of(ls, 'video')
    // Timeline frame 3 of the clip is key time 30 + 1.5: source frame 31.
    expect(v).toMatchObject({ type: 'video', mediaSec: 31 / 30, rate: 0.5, speed: { reverse: false, ramp: false, item: 'clipB', asset: 'b', in: 30, out: 330, wav: false } })
    // The <video> carries its own sound (pitch kept), so there is no WAV layer.
    expect(of(ls, 'audio')).toEqual([])
  })

  it('a clip without speed plays at rate 1', () => {
    const [b] = of(layersAt(150, src), 'video')
    expect(b).toMatchObject({ rate: 1 })
    expect(b!.type === 'video' && b!.speed).toBeUndefined()
  })

  it('a ramp changes its rate with the frame, plays the WAV for its sound and its video muted', () => {
    const s = sped({ keys: [{ f: 0, v: 0.5 }, { f: 60, v: 2 }] })
    const at = (frame: number) => layersAt(frame, s)
    const [v0] = of(at(100), 'video')
    const [v1] = of(at(130), 'video')
    expect(v0).toMatchObject({ rate: 0.5, speed: { ramp: true, reverse: false, wav: true } })
    expect(v1!.type === 'video' && v1!.rate).toBeCloseTo(1.25)
    const [a] = of(at(130), 'audio')
    // The WAV is timed to the clip on the timeline: 30 frames in.
    expect(a).toMatchObject({ type: 'audio', speedSound: { sequence: s.currentSequence, item: 'clipB' }, mediaSec: 1, rate: 1 })
    // The request names the clip and the map the studio plays, so the core answers for exactly that clip.
    const clip = s.sequences.get(s.currentSequence!)!.tracks.flatMap((t) => t.items).find((i) => i.id === 'clipB') as ClipItem
    const q = new URL(speedRequest(a!)!, 'http://studio')
    expect(q.pathname).toBe('/api/speed/sound')
    expect(Object.fromEntries(q.searchParams)).toEqual({
      sequence: s.currentSequence, item: 'clipB', speed: JSON.stringify(clip.speed), from: String(clip.speedFrom), cut: '0',
      duration: String(clip.duration), in: String(clip.in), out: String(clip.out), tone: 'null',
    })
  })

  it('a reversed clip asks for its reversed proxy and counts its media time in that file', () => {
    const s = sped(-1)
    const [v0] = of(layersAt(100, s), 'video')
    const [v1] = of(layersAt(110, s), 'video')
    // Frame 0 shows source 329 (the range's last frame), the reversed file's first.
    expect(v0).toMatchObject({ mediaSec: 0, rate: 1, speed: { reverse: true, asset: 'b', in: 30, out: 330, wav: true, sourceSec: 329 / 30 } })
    expect(v1).toMatchObject({ mediaSec: 10 / 30, speed: { sourceSec: 319 / 30 } })
    expect(speedRequest(v0!)).toBe('/api/speed/reversed?asset=b&in=30&out=330')
    expect(of(layersAt(110, s), 'audio')).toHaveLength(1)
    // A forward clip asks for nothing.
    expect(speedRequest(of(layersAt(103, sped(0.5)), 'video')[0]!)).toBeNull()
  })

  it('a masked clip with speed keeps nothing outside its mask range, read through the time map', () => {
    const s = sped(0.5, (c) => (c.mask = { asset: 'kb', invert: false, feather: 0, grow: 0 }))
    s.project!.assets.kb = { ...s.project!.assets.b!, id: 'kb', path: 'generated/j/mask.mkv', proxy: null, hasAudio: false, role: 'mask', of: 'b', maskFromSec: 2, maskToSec: 3 }
    // Frame 150 is 50 frames in: source 30 + 25 = 55 (1.83 s), before the mask's range; read linearly it would be 2.67 s.
    expect(of(layersAt(150, s), 'video')).toEqual([])
    // Frame 170: source 65 (2.17 s), inside.
    expect(of(layersAt(170, s), 'video')).toHaveLength(1)
  })
})

describe('player.mediaStep (the media clock, one rule for Media and the effect frame)', () => {
  const want = (o: Partial<Parameters<typeof mediaStep>[1]> = {}) => ({ at: 5, play: 5, fps: 30, rate: 0, layerRate: 1, wavBacked: false, stepped: false, ...o })

  it('paused: off by 2 ms seeks just inside the frame; within 1 ms stays', () => {
    expect(mediaStep({ currentTime: 5.002, paused: true }, want())).toEqual({ seekTo: 5 + 1e-5, playbackRate: 1, run: null, nudge: 1, scrub: false })
    expect(mediaStep({ currentTime: 5.0005, paused: true }, want())).toEqual({ seekTo: null, playbackRate: 1, run: null, nudge: 1, scrub: false })
    // A playing element is paused when the transport stops.
    expect(mediaStep({ currentTime: 5, paused: false }, want())).toEqual({ seekTo: null, playbackRate: 1, run: 'pause', nudge: 1, scrub: false })
  })

  it('playing in step is left to run; drifted beyond PLAY_DRIFT_SEC it seeks to `play`', () => {
    expect(mediaStep({ currentTime: 5.005, paused: false }, want({ rate: 1, at: 5.2, play: 5.0 }))).toEqual({ seekTo: null, playbackRate: 1, run: null, nudge: 1, scrub: false })
    expect(mediaStep({ currentTime: 5.0, paused: false }, want({ rate: 1, at: 5.2, play: 5.2 }))).toEqual({ seekTo: 5.2 + 1e-5, playbackRate: 1, run: null, nudge: 1, scrub: false })
    // Starting to play: the element is told to run.
    expect(mediaStep({ currentTime: 5.0, paused: true }, want({ rate: 1 }))).toEqual({ seekTo: null, playbackRate: 1, run: 'play', nudge: 1, scrub: false })
  })

  it('a WAV-backed video at 0.25x is re-seeked past six frames in timeline time; one playing its own sound is nudged instead', () => {
    // 1.8 frames of media at 0.25x is 7.2 timeline frames: the muted video is re-seeked.
    const far = want({ rate: 1, layerRate: 0.25, play: 5 + 1.8 / 30, wavBacked: true })
    expect(mediaStep({ currentTime: 5.0, paused: false }, far)).toEqual({ seekTo: 5 + 1.8 / 30 + 1e-5, playbackRate: 0.25, run: null, nudge: 1, scrub: false })
    // 0.6 frame of media is 2.4 timeline frames (0.08 s): both catch up 8 % faster, never a click.
    const lag = { currentTime: 5.0, paused: false }
    const w = want({ rate: 1, layerRate: 0.25, play: 5 + 0.6 / 30 })
    expect(mediaStep(lag, { ...w, wavBacked: true }).nudge).toBeCloseTo(1.08, 9)
    const s = mediaStep(lag, w)
    expect(s.seekTo).toBeNull()
    expect(s.nudge).toBeCloseTo(1.08, 9)
    expect(s.playbackRate).toBeCloseTo(0.25 * 1.08, 9)
  })

  it('stepped (a reversed clip without its proxy) seeks every frame and never plays', () => {
    const s = mediaStep({ currentTime: 9, paused: true }, want({ rate: 1, at: 10.5, play: 11, stepped: true, layerRate: 1, wavBacked: true }))
    expect(s).toEqual({ seekTo: 10.5 + 1e-5, playbackRate: 1, run: null, nudge: 1, scrub: false })
    expect(mediaStep({ currentTime: 10.5, paused: false }, want({ rate: 1, at: 10.5 + 1 / 30, stepped: true })).run).toBe('pause')
  })

  it('the rate is the clip rate times the transport rate, inside 0.0625..16', () => {
    expect(mediaStep({ currentTime: 5, paused: false }, want({ rate: 4, layerRate: 4 })).playbackRate).toBe(16)
    expect(mediaStep({ currentTime: 5, paused: false }, want({ rate: 1, layerRate: 0.01 })).playbackRate).toBe(0.0625)
    expect(mediaStep({ currentTime: 5, paused: false }, want({ rate: 2, layerRate: 0.5 })).playbackRate).toBe(1)
  })
})

describe('player.mediaStep keeps slowed clips with the playhead (known issue: 0.5x ran ~80 ms behind)', () => {
  const want = (o: Partial<Parameters<typeof mediaStep>[1]> = {}) => ({ at: 5, play: 5, fps: 30, rate: 1, layerRate: 1, wavBacked: false, stepped: false, ...o })
  /** An element `frames` timeline frames behind `play` at the clip's `rate` (negative: ahead). */
  const behind = (frames: number, rate: number, play = 5, nudge?: number) => ({ currentTime: play - (frames / 30) * rate, paused: false, ...(nudge ? { nudge } : {}) })

  it('the lag seen in the app (3.2 frames at 0.5x, its own sound) is caught up by playing faster, not by a seek', () => {
    const s = mediaStep(behind(3.2, 0.5), want({ layerRate: 0.5 }))
    expect(s.seekTo).toBeNull()
    // 0.107 s behind wants 10.7 % for a second: held to the largest nudge, 10 %.
    expect(s.nudge).toBeCloseTo(1.1, 9)
    expect(s.playbackRate).toBeCloseTo(0.55, 9)
    // 5.3 frames at 0.25x (also seen) the same way.
    const q = mediaStep(behind(5.3, 0.25), want({ layerRate: 0.25 }))
    expect(q.seekTo).toBeNull()
    expect(q.playbackRate).toBeCloseTo(0.275, 9)
  })

  it('media ahead of the playhead is slowed; within half a frame it plays at its rate', () => {
    const s = mediaStep(behind(-1, 0.5), want({ layerRate: 0.5 }))
    expect(s.nudge).toBeLessThan(1)
    expect(s.nudge).toBeGreaterThanOrEqual(0.9)
    expect(mediaStep(behind(0.4, 0.5), want({ layerRate: 0.5 }))).toMatchObject({ seekTo: null, nudge: 1, playbackRate: 0.5 })
    expect(mediaStep(behind(-0.4, 0.5), want({ layerRate: 0.5 }))).toMatchObject({ seekTo: null, nudge: 1, playbackRate: 0.5 })
  })

  it('small nudges for small lags (at least 2 %), and one nudge is kept until it has caught up (one rate change each way)', () => {
    // 0.6 frame behind: 2 %.
    expect(mediaStep(behind(0.6, 0.5), want({ layerRate: 0.5 })).nudge).toBeCloseTo(1.02, 9)
    // Under way at 5 % and still 0.3 frame behind: kept, though a fresh start would not nudge for so little.
    expect(mediaStep(behind(0.3, 0.5, 5, 1.05), want({ layerRate: 0.5 })).nudge).toBe(1.05)
    // Caught up (within 0.1 frame) or past: back to the clip's rate.
    expect(mediaStep(behind(0.05, 0.5, 5, 1.05), want({ layerRate: 0.5 })).nudge).toBe(1)
    expect(mediaStep(behind(-0.2, 0.5, 5, 1.05), want({ layerRate: 0.5 })).nudge).toBe(1)
    // Falling further behind under way: the nudge grows, never shrinks while it runs.
    expect(mediaStep(behind(2.4, 0.5, 5, 1.02), want({ layerRate: 0.5 })).nudge).toBeCloseTo(1.08, 9)
  })

  it('it is kept to where the clock is: `past` (the fraction of a frame the playhead drops) is not a lag', () => {
    // The clock is 0.4 frame past the playhead's frame: media there is in step, media at `play` is 0.4 frame behind.
    const at = { currentTime: 5 + (0.4 / 30) * 0.5, paused: false }
    expect(mediaStep(at, want({ layerRate: 0.5, past: 0.4 })).nudge).toBe(1)
    expect(mediaStep(behind(0.3, 0.5), want({ layerRate: 0.5, past: 0.4 })).nudge).toBeGreaterThan(1)
    // A seek goes to where the clock is.
    expect(mediaStep({ currentTime: 4, paused: false }, want({ past: 0.5 })).seekTo).toBeCloseTo(5 + 0.5 / 30 + 1e-5, 9)
  })

  it('framesPast: the fraction of a frame the transport clock is past a playhead frame, 0 off that frame', () => {
    transportClock.pos = 150.4
    expect(framesPast(150)).toBeCloseTo(0.4, 9)
    expect(framesPast(149)).toBe(0)
    expect(framesPast(151)).toBe(0)
    transportClock.pos = 150
    expect(framesPast(150)).toBe(0)
  })

  it('a seek starts afresh (no nudge), and a nudge never takes the rate outside 0.0625..16', () => {
    expect(mediaStep({ currentTime: 4, paused: false, nudge: 1.1 }, want())).toMatchObject({ seekTo: 5 + 1e-5, nudge: 1, playbackRate: 1 })
    expect(mediaStep(behind(0.8, 16), want({ layerRate: 16 }))).toMatchObject({ seekTo: null, playbackRate: 16 })
    // At 16x it cannot play faster to catch up: past a frame behind it is re-seeked (a 16x clip started 2.3 frames late
    // in the app and stayed so).
    expect(mediaStep(behind(2.3, 16), want({ layerRate: 16 })).seekTo).toBeCloseTo(5 + 1e-5, 9)
  })

  /**
   * Steady playback, one effect run per timeline frame (the Preview runs mediaStep when the playhead moves): the
   * element plays at the rate it was given since the last run, and starts `start` frames behind (the app's startup).
   * Returns the lag (timeline frames) at each run and the seeks.
   */
  function play(rateAt: (frame: number) => number, keyAt: (frame: number) => number, o: { start: number; frames: number; wavBacked?: boolean }) {
    const fps = 30
    const past = 0.25
    let cur = keyAt(past) / fps - (o.start / fps) * rateAt(0)
    let nudge = 1
    let elRate = rateAt(0)
    let seeks = 0
    let changes = 0
    const lags: number[] = []
    for (let f = 0; f < o.frames; f++) {
      const r = rateAt(f)
      lags.push(((keyAt(f + past) / fps - cur) * fps) / r)
      const s = mediaStep({ currentTime: cur, paused: false, nudge }, { at: Math.floor(keyAt(f)) / fps, play: keyAt(f) / fps, fps, rate: 1, layerRate: r, wavBacked: !!o.wavBacked, stepped: false, past })
      if (s.seekTo !== null) {
        seeks++
        cur = s.seekTo
      }
      if (s.playbackRate !== elRate) changes++
      nudge = s.nudge
      elRate = s.playbackRate
      // One timeline frame of wall time: the element runs at its rate (the clip's rate changes under it on a ramp).
      cur += elRate / fps
    }
    return { lags, seeks, changes }
  }
  const settled = (lags: number[]) => Math.max(...lags.slice(60).map(Math.abs))

  it('0.5x and 0.25x with their own sound: within one frame of the playhead after two seconds, no seek, few rate changes', () => {
    for (const [rate, start] of [[0.5, 3.2], [0.25, 5.3]] as const) {
      const r = play(() => rate, (f) => f * rate, { start, frames: 300 })
      expect(r.seeks).toBe(0)
      expect(settled(r.lags)).toBeLessThan(1)
      // A nudge goes on and comes off; it does not hunt.
      expect(r.changes).toBeLessThanOrEqual(4)
    }
  })

  it('a ramp (its video muted, its sound the WAV) stays within one frame while its rate changes', () => {
    // 0.25x to 1x over 240 frames, as the app's check clip: rate and key time from the map.
    const map = { speed: { keys: [{ f: 0, v: 0.25 }, { f: 240, v: 1 }] }, from: 0, cut: 0 }
    const rateAt = (f: number) => valueAt(map.speed, f)
    let kt = 0
    const keys = [0]
    for (let f = 0; f < 400; f++) keys.push((kt += (rateAt(f) + rateAt(f + 1)) / 2))
    const keyAt = (t: number) => {
      const i = Math.floor(t)
      return keys[i]! + (keys[i + 1]! - keys[i]!) * (t - i)
    }
    const r = play(rateAt, keyAt, { start: 1, frames: 390, wavBacked: true })
    expect(r.seeks).toBe(0)
    expect(settled(r.lags)).toBeLessThan(1)
  })
})

describe('player.mediaStep above Chromium\'s 16x (known issue: it ran behind and re-seeked)', () => {
  const want = (o: Partial<Parameters<typeof mediaStep>[1]> = {}) => ({ at: 5, play: 5.01, fps: 30, rate: 1, layerRate: 1, wavBacked: false, stepped: false, ...o })

  it('above 16x the picture steps: seeked to the frame under the playhead, paused, without sound (a scrub)', () => {
    // A 4x clip at the transport's 8x is 32x.
    const s = mediaStep({ currentTime: 3, paused: false }, want({ rate: 8, layerRate: 4 }))
    expect(s).toEqual({ seekTo: 5 + 1e-5, playbackRate: 1, run: 'pause', nudge: 1, scrub: true })
    // On that frame already: left there.
    expect(mediaStep({ currentTime: 5 + 1e-5, paused: true }, want({ rate: 1, layerRate: 20 }))).toEqual({ seekTo: null, playbackRate: 1, run: null, nudge: 1, scrub: true })
  })

  it('at 16x and below it plays as before, with its sound', () => {
    expect(mediaStep({ currentTime: 5.01, paused: true }, want({ rate: 1, layerRate: 16 }))).toMatchObject({ seekTo: null, playbackRate: 16, run: 'play', scrub: false })
    expect(mediaStep({ currentTime: 5.01, paused: false }, want({ rate: 2, layerRate: 8 }))).toMatchObject({ playbackRate: 16, scrub: false })
  })

  it('paused or stepped is no scrub (its sound is not taken away)', () => {
    expect(mediaStep({ currentTime: 5, paused: true }, want({ rate: 0, layerRate: 20 })).scrub).toBe(false)
    expect(mediaStep({ currentTime: 5, paused: true }, want({ rate: 8, layerRate: 4, stepped: true })).scrub).toBe(false)
  })
})

describe('player.effectCrop (crop on an effect layer, the Rust effect_crop)', () => {
  it('turns % of the picture into % of the frame the page draws', () => {
    expect(effectCrop([0.1, 0, 0, 0], { w: 1080, h: 1920 }, 1920, 1080)).toEqual([0.3734375, 0, 0, 0])
    // A picture filling the frame keeps its crops; out of range sides clamp; an unknown size passes them through.
    expect(effectCrop([0.25, 0.5, 0, 1.5], { w: 1920, h: 1080 }, 1920, 1080)).toEqual([0.25, 0.5, 0, 1])
    expect(effectCrop([0.1, 0.2, 0.3, 0.4], { w: 0, h: 0 }, 1920, 1080)).toEqual([0.1, 0.2, 0.3, 0.4])
    // A landscape picture in a portrait frame: the top margin is cut with the crop.
    const [, , t, b] = effectCrop([0, 0, 0.1, 0], { w: 1920, h: 1080 }, 1080, 1920)
    expect(t).toBeCloseTo((1920 - 607.5) / 2 / 1920 + (0.1 * 607.5) / 1920)
    expect(b).toBe(0)
  })
})

describe('page effects in the player model (stage 3)', () => {
  const page = (o: Record<string, unknown> = {}) => ({ id: 'fx1', effect: 'effects/glow.html', on: true, settings: { amount: { keys: [{ f: 30, v: 0 }, { f: 40, v: 10 }] }, tint: '#ff0000', soft: true }, ...o })
  function paged(edit: (c: any) => void = () => undefined, clipId = 'clipB'): LayerSource {
    const f = buildFixture()
    const seqs = structuredClone(f.sequences)
    const track = seqs.get(f.seqId)!.tracks.find((t) => t.items.some((i) => i.id === clipId))!
    const at = track.items.findIndex((i) => i.id === clipId)
    const clip = structuredClone(track.items[at]) as any
    clip.effects = [{ id: 'p1', effect: 'shake', on: true, settings: {}, channels: {} }, page()]
    edit(clip)
    track.items[at] = clip
    return { project: structuredClone(f.project), sequences: seqs, currentSequence: f.seqId }
  }
  const vid = (ls: PlayerLayer[], id = 'clipB') => ls.find((l) => l.itemId === id && (l.type === 'video' || l.type === 'image')) as Extract<PlayerLayer, { type: 'video' | 'image' }>

  it('a clip with a page effect at a 0.5x map: clip frame, key time and props read there', () => {
    const s = paged((c) => Object.assign(c, withSpeed(c, 0.5, null)))
    const v = vid(layersAt(103, s))
    expect(v).toMatchObject({ clipFrame: 3, sourceFrame: 31.5, pages: [page()], pageProps: [{ amount: 1.5, tint: '#ff0000', soft: true }] })
    // Far into the clip, where the resolved window starts after the clip does: still counted from the clip's first frame.
    const far = vid(layersAt(400, s))
    expect(far).toMatchObject({ clipFrame: 300, sourceFrame: 180 })
  })

  it('a clip without speed: clip frame and key time from its in point; a clip with no page effect carries none', () => {
    const v = vid(layersAt(110, paged()))
    expect(v).toMatchObject({ clipFrame: 10, sourceFrame: 40, pageProps: [{ amount: 10 }] })
    const plain = vid(layersAt(150, src))
    expect(plain).toMatchObject({ clipFrame: 50, sourceFrame: 80 })
    expect(plain.pages).toBeUndefined()
    expect(plain.pageProps).toBeUndefined()
    expect(plain.effectSource).toBeUndefined()
    // An effect that is off is no page.
    expect(vid(layersAt(110, paged((c) => (c.effects[1].on = false)))).pages).toBeUndefined()
  })

  it('the effect source: the asset proxy, else bitmaps; an image always bitmaps', () => {
    expect(vid(layersAt(10, paged(undefined, 'clipA')), 'clipA').effectSource).toEqual({ kind: 'video', path: 'cache/proxies/a.mp4' })
    expect(vid(layersAt(110, paged())).effectSource).toEqual({ kind: 'bitmap' })
    const img = paged(undefined, 'clipA')
    img.project!.assets.img = { ...img.project!.assets.a!, id: 'img', kind: 'image', path: 'media/logo.png', proxy: null, hasAudio: false }
    ;(img.sequences.get(img.currentSequence!)!.tracks[0]!.items[0] as any).asset = 'img'
    const i = vid(layersAt(10, img), 'clipA')
    expect(i).toMatchObject({ type: 'image', effectSource: { kind: 'bitmap' }, pages: [page()] })
  })

  it('a reversed clip goes by bitmaps until its reversed proxy is known, then by that file', () => {
    speedReady.clear()
    const s = paged((c) => Object.assign(c, withSpeed(c, -1, null)))
    const v = vid(layersAt(110, s))
    expect(v.effectSource).toEqual({ kind: 'bitmap' })
    speedReady.set(speedKey(speedRequest(v)!, v.type === 'video' ? v.speed!.version : ''), 'cache/speed/rev b.mp4')
    expect(vid(layersAt(111, s)).effectSource).toEqual({ kind: 'video', path: 'cache/speed/rev b.mp4' })
    // Its file was made again (the project got another size): the reversed one is asked for again too.
    const b = { ...s.project!.assets.b!, proxy: 'cache/proxies/b.mp4', meta: { proxyHeight: 1920 } }
    expect(vid(layersAt(112, { ...s, project: { ...s.project!, assets: { ...s.project!.assets, b } } })).effectSource).toEqual({ kind: 'bitmap' })
    speedReady.clear()
  })

  it('a masked clip goes by its masked proxy once known', () => {
    maskedReady.clear()
    const s = paged((c) => (c.mask = { asset: 'kb', invert: false, feather: 0, grow: 0 }))
    s.project!.assets.kb = { ...s.project!.assets.b!, id: 'kb', path: 'generated/j/mask.mkv', proxy: null, hasAudio: false, role: 'mask', of: 'b', maskFromSec: 0, maskToSec: 20 }
    const v = vid(layersAt(110, s))
    expect(v.effectSource).toEqual({ kind: 'bitmap' })
    maskedReady.set(maskRequest(v), 'cache/vfx/masked.webm')
    expect(vid(layersAt(111, s)).effectSource).toEqual({ kind: 'video', path: 'cache/vfx/masked.webm' })
    // Another file took the clip's place: its masked proxy is asked for anew.
    const b = { ...s.project!.assets.b!, meta: { madeOf: 'f2' } }
    const now = vid(layersAt(112, { ...s, project: { ...s.project!, assets: { ...s.project!.assets, b } } }))
    expect(maskRequest(now)).not.toBe(maskRequest(v))
    expect(now.effectSource).toEqual({ kind: 'bitmap' })
    maskedReady.clear()
  })

  it('effect clips ahead in the window are on standby, nearest first, at their first frame', () => {
    const s = paged()
    const a = s.sequences.get(s.currentSequence!)!.tracks[0]!.items[0] as any
    a.effects = [page({ id: 'fx2' })]
    a.start = 130
    // At frame 50: clipB (from 100) is nearer than clipA (from 130); neither is on screen.
    const st = effectStandby(50, s)
    expect(st.map((l) => [l.itemId, l.start, (l as any).clipFrame])).toEqual([['clipB', 100, 0], ['clipA', 130, 0]])
    // On screen or behind: not on standby.
    expect(effectStandby(110, s).map((l) => l.itemId)).toEqual(['clipA'])
    expect(effectStandby(200, s)).toEqual([])
    expect(MAX_EFFECT_HOSTS).toBe(6)
  })

  it('the effect clip just behind the playhead stays on standby too, at its last frame (as scenes)', () => {
    const s = paged()
    const a = s.sequences.get(s.currentSequence!)!.tracks[0]!.items[0] as any
    a.effects = [page({ id: 'fx2' })]
    a.out = 60 // clipA covers frames 0..59
    // At 105: clipB is on screen; clipA ended 46 frames ago, in the window: kept at its last frame.
    const st = effectStandby(105, s)
    expect(st.map((l) => [l.itemId, (l as any).clipFrame])).toEqual([['clipA', 59]])
  })

  it('sourceFrame is the key time the page props are read at, on a clip cut inside its speed map', () => {
    // A 0.5x clip whose map starts 20 speed frames in (`speedCut`, as after a split): the page setting and the
    // transform carry the same keys, so both read at one key time.
    const keys = { keys: [{ f: 0, v: 0 }, { f: 200, v: 100 }] }
    const s = paged((c) => {
      Object.assign(c, withSpeed(c, 0.5, null))
      c.speedCut = 20
      c.transform = { ...c.transform, x: keys }
      c.effects[1].settings = { amount: keys }
    })
    for (const f of [100, 113, 160]) {
      const v = vid(layersAt(f, s))
      expect(v.pageProps![0]!.amount).toBeCloseTo(valueAt(keys, v.sourceFrame), 9)
      expect(v.values.x).toBeCloseTo(v.pageProps![0]!.amount as number, 9)
    }
    const uncut = paged((c) => Object.assign(c, withSpeed(c, 0.5, null)))
    expect(vid(layersAt(100, s)).sourceFrame).not.toBe(vid(layersAt(100, uncut)).sourceFrame)
  })

  it('a reversed masked clip goes by bitmaps even once its masked proxy is known (that proxy runs forward)', () => {
    maskedReady.clear()
    const s = paged((c) => {
      Object.assign(c, withSpeed(c, -1, null))
      c.mask = { asset: 'kb', invert: false, feather: 0, grow: 0 }
    })
    s.project!.assets.kb = { ...s.project!.assets.b!, id: 'kb', path: 'generated/j/mask.mkv', proxy: null, hasAudio: false, role: 'mask', of: 'b', maskFromSec: 0, maskToSec: 20 }
    const v = vid(layersAt(110, s))
    maskedReady.set(maskRequest(v), 'cache/vfx/masked.webm')
    expect(vid(layersAt(111, s)).effectSource).toEqual({ kind: 'bitmap' })
    maskedReady.clear()
  })
})

describe('media timing (one rule for the clip element and the effect host video)', () => {
  const at = (s: LayerSource, f: number, id = 'clipB') => layersAt(f, s).find((l) => l.itemId === id && l.type === 'video') as Extract<PlayerLayer, { type: 'video' }>
  const withClip = (edit: (c: any) => void): LayerSource => {
    const f = buildFixture()
    const seqs = structuredClone(f.sequences)
    const t = seqs.get(f.seqId)!.tracks[1]!
    const c = structuredClone(t.items[0]) as any
    edit(c)
    t.items[0] = c
    return { project: structuredClone(f.project), sequences: seqs, currentSequence: f.seqId }
  }

  it('plain, masked (shifted), reversed (counted back from the last frame) and stepped', () => {
    const plain = at(src, 150)
    expect(mediaTiming(plain, 'asset', 30)).toEqual({ at: plain.mediaSec, play: plain.playSec, clock: { base: 0, sign: 1 }, stepped: false })
    const masked = { ...plain, mask: { assetId: 'k', invert: false, feather: 0, grow: 0, fromSec: 2, toSec: 20 } } as any
    expect(mediaTiming(masked, 'masked', 30)).toEqual({ at: plain.mediaSec - 2, play: plain.playSec - 2, clock: { base: 2, sign: 1 }, stepped: false })
    // Without its masked proxy yet, a masked clip plays the asset at its own time.
    expect(mediaTiming(masked, 'asset', 30).clock).toEqual({ base: 0, sign: 1 })
    const rev = at(withClip((c) => Object.assign(c, withSpeed(c, -1, null))), 110)
    expect(mediaTiming(rev, 'reversed', 30)).toEqual({ at: rev.mediaSec, play: rev.playSec, clock: { base: (rev.speed!.out - 1) / 30, sign: -1 }, stepped: false })
    // No reversed proxy (yet): the asset, seeked to the source frame on every frame.
    expect(mediaTiming(rev, 'asset', 30)).toEqual({ at: rev.speed!.sourceSec, play: rev.playSec, clock: { base: 0, sign: 1 }, stepped: true })
  })

  it("the effect host's video follows the file its effect source names", () => {
    speedReady.clear()
    const s = withClip((c) => {
      Object.assign(c, withSpeed(c, -1, null))
      c.effects = [{ id: 'fx', effect: 'effects/x.html', on: true, settings: {} }]
    })
    const v = at(s, 110)
    expect(effectTiming(v, 30)).toBeNull() // bitmaps: the studio's own element is seeked
    speedReady.set(speedKey(speedRequest(v)!, v.speed!.version), 'cache/speed/rev.mp4')
    const r = at(s, 111)
    expect(effectTiming(r, 30)).toEqual(mediaTiming(r, 'reversed', 30))
    speedReady.clear()
  })

  it('made media is a version the preview memo listens to', () => {
    const before = madeMedia()
    let told = 0
    const off = onMadeMedia(() => told++)
    madeMediaChanged()
    off()
    madeMediaChanged()
    expect(madeMedia()).toBe(before + 2)
    expect(told).toBe(1)
  })
})

// The project's size changes (refit.ts): what a person sees of a clip is worked out here on its own, as the render's
// `place` puts it, and compared before and after.
import { describe, expect, it } from 'vitest'
import { refitItems, type FrameSize } from '../src/refit.js'
import { valueAt } from '../src/keys.js'
import type { Asset, Item, Sequence, Transform } from '../src/schema.js'

const WIDE: FrameSize = { width: 1920, height: 1080 }
const TALL: FrameSize = { width: 1080, height: 1920 }
const SQUARE: FrameSize = { width: 1080, height: 1080 }
const TR: Transform = { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 }

const asset = (id: string, width: number | null, height: number | null): Asset => ({ id, path: `media/${id}.mp4`, kind: 'video', durationFrames: 300, srcFps: 30, width, height, hasAudio: false, vfr: false, proxy: null, meta: {} })
const assets: Record<string, Asset> = { wide: asset('wide', 1920, 1080), tall: asset('tall', 1080, 1920), logo: asset('logo', 400, 400), odd: asset('odd', 1366, 768), z1344x768: asset('z1344x768', 1344, 768), z1280x704: asset('z1280x704', 1280, 704), z832x480: asset('z832x480', 832, 480), unknown: asset('unknown', null, null) }

const clip = (id: string, a: string, t: Partial<Transform> = {}, start = 0): Item => ({ id, type: 'clip', version: 1, asset: a, start, in: 0, out: 100, volumeDb: 0, transform: { ...TR, ...t } })
const seq = (tracks: Item[][], id = 'q'): Sequence => ({ id, name: id, tracks: tracks.map((items, i) => ({ id: `${id}-t${i}`, kind: 'video', name: `V${i}`, muted: false, items })), markers: [], comments: [] })
const run = (s: Sequence | Sequence[], from: FrameSize, to: FrameSize, pictures = {}) => {
  const list = Array.isArray(s) ? s : [s]
  return new Map(refitItems(new Map(list.map((q) => [q.id, q])), assets, from, to, pictures).map((x) => [x.item.id, x.item]))
}
/** The clip after the change: the changed item, or the one that was there. */
const one = (item: Item, from: FrameSize, to: FrameSize, pictures = {}): Item => run(seq([[item]]), from, to, pictures).get(item.id) ?? item

/** Where the picture lies at key time `f`: left, top, right, bottom in the frame's pixels (no rotation, no anchor). */
function seen(item: Item, frame: FrameSize, f = 0, pic?: [number, number]): [number, number, number, number] {
  if (item.type !== 'clip') throw new Error('a clip')
  const a = assets[item.asset]!
  const [pw, ph] = pic ?? [a.width!, a.height!]
  const t = item.transform
  const k = Math.min(frame.width / pw, frame.height / ph) * valueAt(t.scale, f)
  const [w, h] = [pw * k * valueAt(t.scaleX ?? 1, f), ph * k * valueAt(t.scaleY ?? 1, f)]
  const [cx, cy] = [frame.width / 2 + valueAt(t.x, f), frame.height / 2 + valueAt(t.y, f)]
  return [cx - w / 2, cy - h / 2, cx + w / 2, cy + h / 2]
}
const fills = (r: number[], frame: FrameSize) => r[0]! <= 0.01 && r[1]! <= 0.01 && r[2]! >= frame.width - 0.01 && r[3]! >= frame.height - 0.01
const inside = (r: number[], frame: FrameSize) => r[0]! >= -0.01 && r[1]! >= -0.01 && r[2]! <= frame.width + 0.01 && r[3]! <= frame.height + 0.01

describe('a picture that fills the frame', () => {
  it.each([[WIDE, TALL], [WIDE, SQUARE], [TALL, WIDE], [WIDE, { width: 2560, height: 1080 }], [WIDE, { width: 1080, height: 1350 }]] as [FrameSize, FrameSize][])('goes on filling it: %o to %o', (from, to) => {
    const c = clip('c', from.width > from.height ? 'wide' : 'tall')
    expect(fills(seen(one(c, from, to), to), to)).toBe(true)
  })

  it('is no bigger than it has to be', () => {
    const r = seen(one(clip('c', 'wide'), WIDE, TALL), TALL)
    expect(r[1]).toBeCloseTo(0, 2)
    expect(r[3]).toBeCloseTo(1920, 2)
  })

  it('is as it was after a change there and back', () => {
    const c = clip('c', 'wide', { scale: 1.2 })
    expect(one(one(c, WIDE, TALL), TALL, WIDE)).toEqual(c)
  })

  it('needs no change when only the number of pixels changes', () => {
    expect(run(seq([[clip('c', 'wide')]]), WIDE, { width: 3840, height: 2160 }).size).toBe(0)
  })

  it('keeps what is in the middle there, as far as the picture reaches', () => {
    // Zoomed in on something 300 px left of the middle: it is still at the middle.
    const c = one(clip('c', 'wide', { scale: 2, x: 300 }), WIDE, SQUARE)
    if (c.type !== 'clip') throw new Error()
    // The picture is 3840 wide in both, so the place is the same.
    expect(c.transform.x).toBeCloseTo(300, 3)
    // At the picture's edge it stops: no empty strip.
    const edge = one(clip('e', 'wide', { scale: 2, x: 960, y: 540 }), WIDE, { width: 2560, height: 1080 })
    expect(fills(seen(edge, { width: 2560, height: 1080 }), { width: 2560, height: 1080 })).toBe(true)
  })

  it('keeps its zoom while it moves', () => {
    const c = clip('c', 'wide', { scale: { keys: [{ f: 0, v: 1 }, { f: 50, v: 1.5 }] }, x: { keys: [{ f: 0, v: 0 }, { f: 50, v: 400 }] } })
    const n = one(c, WIDE, TALL)
    for (const f of [0, 10, 25, 40, 50, 80]) expect(fills(seen(n, TALL, f), TALL)).toBe(true)
    if (n.type !== 'clip') throw new Error()
    expect(valueAt(n.transform.scale, 50) / valueAt(n.transform.scale, 0)).toBeCloseTo(1.5, 5)
  })

  it('that is nearly the frame leaves no line', () => {
    expect(fills(seen(one(clip('c', 'odd'), WIDE, TALL), TALL), TALL)).toBe(true)
    // The sizes image and video models make for 16:9, too.
    for (const id of ['z1344x768', 'z1280x704', 'z832x480']) expect([id, fills(seen(one(clip('c', id), WIDE, TALL), TALL), TALL)]).toEqual([id, true])
  })

  it('and is turned a quarter: its sides are swapped', () => {
    const c = clip('c', 'wide', { rotation: 90, scale: 1920 / 1080 })
    const n = one(c, TALL, WIDE)
    if (n.type !== 'clip') throw new Error()
    // 1080 wide and 1920 tall in 9:16; 1920 wide now.
    expect(n.transform.scale).toBeCloseTo(1920 / 1080, 5)
  })
})

describe('a picture shown whole', () => {
  it('is shown whole again', () => {
    expect(run(seq([[clip('c', 'tall')]]), WIDE, TALL).size).toBe(0)
    expect(run(seq([[clip('c', 'wide')]]), SQUARE, WIDE).size).toBe(0)
  })

  it('turned on its side it goes by how it lies', () => {
    const scale = (t: Partial<Transform>) => (one(clip('c', 'wide', { rotation: 90, ...t }), WIDE, TALL) as { transform: Transform }).transform.scale
    // 607.5x1080 in the wide frame, all of the tall one: its own 1080x607.5 there, 1920 long.
    expect(scale({ scale: 0.5625 })).toBeCloseTo(1920 / 1080, 5)
    // Reaching over the top and the bottom (1080x1920): it fills the tall frame, and no more than that.
    expect(scale({})).toBeCloseTo(1920 / 1080, 5)
  })

  it('a phone video is judged by the size it is shown at', () => {
    const c = clip('c', 'wide')
    // Stored on its side as 1920x1080, shown as 1080x1920: whole in 16:9, so nothing to change in 9:16.
    expect(run(seq([[c]]), WIDE, TALL, { wide: [1080, 1920] }).size).toBe(0)
    const n = one(c, TALL, WIDE, { wide: [1080, 1920] })
    expect(fills(seen(n, WIDE, 0, [1080, 1920]), WIDE)).toBe(true)
  })
})

describe('a placed picture', () => {
  it('stays in its corner, in the same size', () => {
    // 200 px, 40 px from the right and the bottom.
    const c = clip('c', 'logo', { scale: 200 / 1080, x: 820, y: 400 })
    const n = one(c, WIDE, TALL)
    const r = seen(n, TALL)
    expect(inside(r, TALL)).toBe(true)
    expect(r[2]! - r[0]!).toBeCloseTo(200, 2)
    expect(1080 - r[2]!).toBeGreaterThan(5)
    expect(1080 - r[2]!).toBeLessThan(60)
    expect(r[1]).toBeGreaterThan(1920 / 2)
    expect(one(n, TALL, WIDE)).toEqual(c)
  })

  it('gets smaller only where it would not fit', () => {
    const r = seen(one(clip('c', 'wide', { scale: 0.75, y: 100 }), WIDE, TALL), TALL)
    expect(inside(r, TALL)).toBe(true)
    expect(r[2]! - r[0]!).toBeCloseTo(1080, 2)
  })

  it('that slides in from outside starts outside', () => {
    const c = clip('c', 'logo', { scale: 0.5, x: { keys: [{ f: 0, v: -1300 }, { f: 20, v: -600, ease: 'out' }] } })
    const n = one(c, WIDE, TALL)
    expect(seen(n, TALL, 0)[2]).toBeLessThanOrEqual(0.01)
    expect(inside(seen(n, TALL, 20), TALL)).toBe(true)
  })

  it('a full picture that shrinks into a corner does so again', () => {
    const c = clip('c', 'wide', {
      scale: { keys: [{ f: 0, v: 1 }, { f: 30, v: 0.3 }] },
      x: { keys: [{ f: 0, v: 0 }, { f: 30, v: 600 }] },
      y: { keys: [{ f: 0, v: 0 }, { f: 30, v: -340 }] },
    })
    const n = one(c, WIDE, TALL)
    expect(fills(seen(n, TALL, 0), TALL)).toBe(true)
    const r = seen(n, TALL, 30)
    expect(inside(r, TALL)).toBe(true)
    expect(r[3]).toBeLessThan(960)
    expect((r[0]! + r[2]!) / 2).toBeGreaterThan(540)
  })
})

describe('the rest', () => {
  it('nothing is stretched, and curves keep their shape', () => {
    const c = clip('c', 'wide', { scaleX: 1.1, scale: { keys: [{ f: 0, v: 1, ease: 'bezier', out: { x: 0.3, v: 0.2 } }, { f: 10, v: 2, in: { x: 0.4, v: -0.1 } }] } })
    const n = one(c, WIDE, TALL)
    if (n.type !== 'clip' || typeof n.transform.scale === 'number') throw new Error()
    expect(n.transform.scaleX).toBe(1.1)
    const [a, b] = n.transform.scale.keys
    expect(a!.out!.v / a!.v).toBeCloseTo(0.2, 5)
    expect(b!.in!.v / b!.v).toBeCloseTo(-0.05, 5)
  })

  it('a scene is laid out by itself; what moved it moves along', () => {
    const scene = (t: Partial<Transform>): Item => ({ id: 's', type: 'scene', version: 1, src: 'scenes/a.tsx', start: 0, duration: 50, props: {}, transform: { ...TR, ...t } })
    expect(run(seq([[scene({})]]), WIDE, TALL).size).toBe(0)
    const n = run(seq([[scene({ x: 192, y: 108, scale: 0.5 })]]), WIDE, TALL).get('s')
    expect(n).toMatchObject({ transform: { x: 108, y: 192, scale: 0.5 } })
  })

  it('a blur stays on the face it covered, in every clip beneath it', () => {
    const blur: Item = { id: 'b', type: 'blur', version: 1, start: 0, duration: 200, region: { x: 860, y: 340, w: 200, h: 200 }, kind: 'pixelate', strength: 20 }
    const moved = { ...clip('c2', 'wide', { scale: 0.5, x: -100 }), start: 100 } as Item
    const both = run(seq([[clip('c', 'wide'), moved], [blur]]), WIDE, TALL)
    const alone = run(seq([[clip('c', 'wide')], [blur]]), WIDE, TALL).get('b')
    // The clip is drawn 1920/1080 times as big about the middle.
    const k = 1920 / 1080
    expect(alone).toMatchObject({ region: { x: Math.floor(540 - 100 * k), y: Math.floor(960 - 200 * k) } })
    expect(alone!.type === 'blur' && alone!.strength).toBeCloseTo(20 * k, 2)
    const [n, m] = [both.get('b'), alone]
    if (n?.type !== 'blur' || m?.type !== 'blur') throw new Error()
    expect(n.region.x).toBeLessThanOrEqual(m.region.x)
    expect(n.region.x + n.region.w).toBeGreaterThanOrEqual(m.region.x + m.region.w)
  })

  it('a blur over a nested sequence follows the picture in it', () => {
    const child = seq([[clip('n', 'wide')]], 'child')
    const nest: Item = { id: 'i', type: 'sequence', version: 1, start: 10, sequence: 'child', in: 0, out: 100 }
    const blur: Item = { id: 'b', type: 'blur', version: 1, start: 20, duration: 20, region: { x: 860, y: 440, w: 200, h: 200 }, kind: 'blur', strength: 10 }
    const n = run([seq([[nest], [blur]]), child], WIDE, TALL).get('b')
    expect(n?.type === 'blur' && n.region.w).toBeGreaterThanOrEqual(355)
  })

  it('a shake is as strong beside a bigger frame', () => {
    const shake = { id: 'e', effect: 'shake' as const, on: true, settings: { at: 0, length: 10, strength: 20 }, channels: { x: [{ f: 0, v: 0 }, { f: 5, v: 12 }], y: [{ f: 0, v: 0 }] } }
    const c = { ...clip('c', 'wide'), effects: [shake] } as Item
    expect(run(seq([[c]]), WIDE, TALL).get('c')).toMatchObject({ effects: [{ settings: { strength: 20 }, channels: { x: [{ v: 0 }, { v: 12 }] } }] })
    expect(run(seq([[c]]), WIDE, { width: 3840, height: 2160 }).get('c')).toMatchObject({ effects: [{ settings: { strength: 40 }, channels: { x: [{ v: 0 }, { v: 24 }] } }] })
  })

  it('a clip whose size nobody knows is taken for one of the frame', () => {
    expect(one(clip('c', 'unknown'), WIDE, TALL)).toMatchObject({ transform: { scale: 3.160494 } })
  })
})

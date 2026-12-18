import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { Actor, ClipItem, Item, Track } from '@ovs/project'
import { DARK_PALETTE, draw, itemKeyTimes, paletteFrom, smallPicture, type AssetImages, type DrawOptions } from '../src/timeline/draw'
import { hitTest, visibleRange, TRACK_H, RULER_H, type View } from '../src/timeline/hitTest'
import { DragSession, conflictSummary, deleteOps, planDrag, redoLast, splitOps, undoLast, volumeOps, canDropOn, LOCK_RENEW_MS } from '../src/timeline/interactions'
import { ImageCache, imageKey } from '../src/timeline/imageCache'
import type { Api } from '../src/api'

const SEQ = 's1'
const T = { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 }
const clip = (id: string, start: number, len = 30, version = 1): ClipItem => ({ id, type: 'clip', start, version, asset: 'a', in: 0, out: len, volumeDb: 0, transform: T })
const track = (id: string, items: Item[], kind: Track['kind'] = 'video'): Track => ({ id, kind, name: id, muted: false, items })
const view = (o: Partial<View> = {}): View => ({ startFrame: 0, framesPerPx: 1, scrollY: 0, ...o })
const yOfTrack = (i: number) => RULER_H + i * TRACK_H + TRACK_H / 2

function spyCtx() {
  const calls: Record<string, number> = {}
  const target: Record<string, unknown> = {}
  const ctx = new Proxy(target, {
    get(t, k: string) {
      if (k in t) return t[k]
      return (...a: unknown[]) => {
        calls[k] = (calls[k] ?? 0) + 1
        void a
        return k === 'measureText' ? { width: 10 } : undefined
      }
    },
    set(t, k: string, v) {
      t[k] = v
      return true
    },
  }) as unknown as CanvasRenderingContext2D
  return { ctx, calls }
}

/** A context that records every call with its arguments. */
function recCtx() {
  const log: { k: string; a: unknown[] }[] = []
  const target: Record<string, unknown> = {}
  const ctx = new Proxy(target, {
    get(t, k: string) {
      if (k in t) return t[k]
      return (...a: unknown[]) => {
        log.push({ k, a })
        return k === 'measureText' ? { width: 10 * String(a[0]).length } : undefined
      }
    },
    set(t, k: string, v) {
      t[k] = v
      return true
    },
  }) as unknown as CanvasRenderingContext2D
  return { ctx, log }
}
/** A context that keeps its text state across save/restore as a canvas does, and records it with every call. */
function stateCtx() {
  const log: { k: string; a: unknown[]; baseline: unknown; font: unknown }[] = []
  const state: Record<string, unknown> = { textBaseline: 'alphabetic', font: '10px sans-serif' }
  const stack: Record<string, unknown>[] = []
  const ctx = new Proxy(state, {
    get(t, k: string) {
      if (k === 'save') return () => void stack.push({ ...t })
      if (k === 'restore') return () => void Object.assign(t, stack.pop() ?? {})
      if (k in t) return t[k]
      return (...a: unknown[]) => {
        log.push({ k, a, baseline: t.textBaseline, font: t.font })
        return k === 'measureText' ? { width: 10 * String(a[0]).length } : undefined
      }
    },
    set(t, k: string, v) {
      t[k] = v
      return true
    },
  }) as unknown as CanvasRenderingContext2D
  return { ctx, log }
}
const sheetsOf = () => ({ meta: { count: 3, cols: 3, tileWidth: 160, tileHeight: 90, everySec: 1, tilesPerSheet: 30, sheets: ['a.jpg'] }, sheets: [{} as CanvasImageSource] })

describe('zoom', () => {
  it('zooms in to 8 px a frame, so a short clip has room for its keys; out to an hour on screen', async () => {
    const { zoomView, MIN_FRAMES_PER_PX } = await import('../src/timeline/hitTest')
    expect(MIN_FRAMES_PER_PX).toBe(1 / 8)
    let v = view()
    for (let i = 0; i < 40; i++) v = zoomView(v, -200, 100, 30, 1000)
    expect(v.framesPerPx).toBe(1 / 8)
    for (let i = 0; i < 80; i++) v = zoomView(v, 200, 100, 30, 1000)
    expect(v.framesPerPx).toBe((3600 * 30) / 1000)
  })
  it('keeps the frame under the pointer where it is', async () => {
    const { zoomView } = await import('../src/timeline/hitTest')
    const v = view({ startFrame: 300, framesPerPx: 2 })
    const z = zoomView(v, -300, 250, 30, 1000)
    expect(z.framesPerPx).toBeLessThan(2)
    expect(z.startFrame + 250 * z.framesPerPx).toBeCloseTo(300 + 250 * 2, 6)
  })
})

describe('hitTest', () => {
  const tracks = [track('t1', [clip('c1', 100, 100)])]
  it('returns endEdge 3 px left of a clip right edge', () => {
    const h = hitTest(view(), tracks, 200 - 3, yOfTrack(0))
    expect(h?.item.id).toBe('c1')
    expect(h?.zone).toBe('endEdge')
  })
  it('returns startEdge and body, and null outside any clip', () => {
    expect(hitTest(view(), tracks, 102, yOfTrack(0))?.zone).toBe('startEdge')
    expect(hitTest(view(), tracks, 150, yOfTrack(0))?.zone).toBe('body')
    expect(hitTest(view(), tracks, 250, yOfTrack(0))).toBeNull()
    expect(hitTest(view(), tracks, 150, yOfTrack(3))).toBeNull()
    expect(hitTest(view(), tracks, 150, 5)).toBeNull() // ruler
  })
  it('honours startFrame, zoom and scrollY', () => {
    const v = view({ startFrame: 50, framesPerPx: 2, scrollY: 10 })
    // clip spans frames 100..200 -> x 25..75
    expect(hitTest(v, tracks, 50, yOfTrack(0) - 10)?.zone).toBe('body')
    expect(hitTest(v, tracks, 74, yOfTrack(0) - 10)?.zone).toBe('endEdge')
  })
})

describe('visibleRange', () => {
  it('binary-searches sorted items to those intersecting the window', () => {
    const items = Array.from({ length: 5000 }, (_, i) => clip(`c${i}`, i * 40, 30))
    const [lo, hi] = visibleRange(items, 4000, 4200)
    expect(items.slice(lo, hi).map((i) => i.id)).toEqual(['c100', 'c101', 'c102', 'c103', 'c104'])
    expect(visibleRange(items, 1e9, 2e9)).toEqual([5000, 5000])
    expect(visibleRange([], 0, 10)).toEqual([0, 0])
  })
})

describe('planDrag', () => {
  it('drag +30 px at 1 frame/px produces moveItem start+30 with expect = current version', () => {
    const op = planDrag({ sequence: SEQ, item: clip('c1', 100, 50, 7), zone: 'body', dxPx: 30, framesPerPx: 1 })
    expect(op).toEqual({ op: 'moveItem', sequence: SEQ, item: 'c1', start: 130, expect: 7 })
  })
  it('scales by zoom, clamps at 0, and ignores zero movement', () => {
    expect(planDrag({ sequence: SEQ, item: clip('c1', 100), zone: 'body', dxPx: 10, framesPerPx: 4 })).toMatchObject({ start: 140 })
    expect(planDrag({ sequence: SEQ, item: clip('c1', 10), zone: 'body', dxPx: -50, framesPerPx: 1 })).toMatchObject({ start: 0 })
    expect(planDrag({ sequence: SEQ, item: clip('c1', 10), zone: 'body', dxPx: 0, framesPerPx: 1 })).toBeNull()
  })
  it('moving to another track adds track', () => {
    expect(planDrag({ sequence: SEQ, item: clip('c1', 10), zone: 'body', dxPx: 0, framesPerPx: 1, targetTrack: 't2' })).toMatchObject({ op: 'moveItem', track: 't2', start: 10 })
  })
  it('edge drags produce trimItem to an absolute frame', () => {
    const c = clip('c1', 100, 50, 3)
    expect(planDrag({ sequence: SEQ, item: c, zone: 'endEdge', dxPx: -20, framesPerPx: 1 })).toEqual({ op: 'trimItem', sequence: SEQ, item: 'c1', edge: 'end', to: 130, expect: 3 })
    expect(planDrag({ sequence: SEQ, item: c, zone: 'startEdge', dxPx: 10, framesPerPx: 1 })).toEqual({ op: 'trimItem', sequence: SEQ, item: 'c1', edge: 'start', to: 110, expect: 3 })
  })
  it('clamps trims so a clip is never emptied or extended before its source start', () => {
    const c = { ...clip('c1', 100, 50), in: 20, out: 70 }
    expect(planDrag({ sequence: SEQ, item: c, zone: 'endEdge', dxPx: -500, framesPerPx: 1 })).toMatchObject({ to: 101 })
    expect(planDrag({ sequence: SEQ, item: c, zone: 'startEdge', dxPx: -500, framesPerPx: 1 })).toMatchObject({ to: 80 })
    expect(planDrag({ sequence: SEQ, item: c, zone: 'startEdge', dxPx: 500, framesPerPx: 1 })).toMatchObject({ to: 149 })
  })
  it('a speed clip’s start is held where its map reaches the source’s start (reversed: its end)', () => {
    // 0.5x from source 10 at timeline 100: 20 frames earlier its map is at source 0.
    const slow = { ...clip('c1', 100, 60), in: 10, out: 40, speed: 0.5, speedFrom: 10, duration: 60 } as ClipItem
    expect(planDrag({ sequence: SEQ, item: slow, zone: 'startEdge', dxPx: -500, framesPerPx: 1 })).toMatchObject({ to: 80 })
    expect(planDrag({ sequence: SEQ, item: slow, zone: 'startEdge', dxPx: -15, framesPerPx: 1 })).toMatchObject({ to: 85 })
    // Trimmed in already (speedCut 8): 4 source frames further in, so 8 more timeline frames.
    expect(planDrag({ sequence: SEQ, item: { ...slow, speedCut: 8, in: 14 }, zone: 'startEdge', dxPx: -500, framesPerPx: 1 })).toMatchObject({ to: 72 })
    // Reversed, 2x, its source 0..90 with the map starting at its end 60: 15 frames more reach source 89.
    const rev = { ...clip('c1', 100, 30), in: 0, out: 60, speed: -2, speedFrom: 60, duration: 30 } as ClipItem
    expect(planDrag({ sequence: SEQ, item: rev, zone: 'startEdge', dxPx: -500, framesPerPx: 1, sourceFrames: 90 })).toMatchObject({ to: 85 })
    // Never before the timeline's start.
    expect(planDrag({ sequence: SEQ, item: { ...slow, start: 5 }, zone: 'startEdge', dxPx: -500, framesPerPx: 1 })).toMatchObject({ to: 0 })
  })
  it('an end trimmed outward is held where the source ends (a speed clip: where its map does)', () => {
    // Plain: source 20..70 of 90 frames from timeline 100: 20 more frames to its end.
    const c = { ...clip('c1', 100, 50), in: 20, out: 70 }
    expect(planDrag({ sequence: SEQ, item: c, zone: 'endEdge', dxPx: 500, framesPerPx: 1, sourceFrames: 90 })).toMatchObject({ to: 170 })
    expect(planDrag({ sequence: SEQ, item: c, zone: 'endEdge', dxPx: 10, framesPerPx: 1, sourceFrames: 90 })).toMatchObject({ to: 160 })
    // Without the source's length (a still), not held.
    expect(planDrag({ sequence: SEQ, item: c, zone: 'endEdge', dxPx: 500, framesPerPx: 1 })).toMatchObject({ to: 650 })
    // 0.5x from source 10 of 40: frame t shows 10 + t/2, so frame 59 (source 39) is the last.
    const slow = { ...clip('c1', 100, 60), in: 10, out: 40, speed: 0.5, speedFrom: 10, duration: 60 } as ClipItem
    expect(planDrag({ sequence: SEQ, item: { ...slow, duration: 20, out: 20 }, zone: 'endEdge', dxPx: 500, framesPerPx: 1, sourceFrames: 40 })).toMatchObject({ to: 160 })
    // Reversed 2x from its end 60: frame t shows 59 - 2t, so frame 29 (source 1) is the last, whatever the source's length.
    const rev = { ...clip('c1', 100, 10), in: 40, out: 60, speed: -2, speedFrom: 60, duration: 10 } as ClipItem
    expect(planDrag({ sequence: SEQ, item: rev, zone: 'endEdge', dxPx: 500, framesPerPx: 1 })).toMatchObject({ to: 130 })
    // Already at the edge: an outward drag changes nothing.
    expect(planDrag({ sequence: SEQ, item: { ...c, out: 90 }, zone: 'endEdge', dxPx: 50, framesPerPx: 1, sourceFrames: 90 })).toBeNull()
  })
})

describe('keyboard / popover op builders', () => {
  const tracks = [track('t1', [clip('c1', 0, 100, 2), clip('c2', 200, 50, 4)])]
  it('splits only selected items strictly containing the playhead', () => {
    expect(splitOps(SEQ, tracks, ['c1', 'c2'], 50)).toEqual([{ op: 'splitItem', sequence: SEQ, item: 'c1', at: 50, expect: 2 }])
    expect(splitOps(SEQ, tracks, ['c1'], 0)).toEqual([])
    expect(splitOps(SEQ, tracks, ['c1'], 100)).toEqual([])
  })
  it('leaves out a selected linked copy whose original is split too (the split of the original splits it)', () => {
    const t2 = [track('t1', [clip('c1', 0, 100, 2)]), track('t2', [{ ...clip('k1', 0, 100, 3), linkedTo: 'c1' }])]
    expect(splitOps(SEQ, t2, ['c1', 'k1'], 50)).toEqual([{ op: 'splitItem', sequence: SEQ, item: 'c1', at: 50, expect: 2 }])
    expect(splitOps(SEQ, t2, ['k1'], 50)).toEqual([{ op: 'splitItem', sequence: SEQ, item: 'k1', at: 50, expect: 3 }])
  })
  it('deletes the selection with expect', () => {
    expect(deleteOps(SEQ, tracks, ['c2', 'zzz'])).toEqual([{ op: 'deleteItem', sequence: SEQ, item: 'c2', expect: 4 }])
  })
  it('sets volumeDb on selected clips only', () => {
    const t = [track('t1', [clip('c1', 0, 100, 2), { id: 'cap', type: 'caption', start: 0, version: 1, duration: 10, text: 'x', style: 'default' }])]
    expect(volumeOps(SEQ, t, ['c1', 'cap'], -6, 0)).toEqual([{ op: 'setItem', sequence: SEQ, item: 'c1', patch: { volumeDb: -6 }, expect: 2 }])
  })
  it('a keyed volume gets a key at the playhead (in source frames), never flattened', () => {
    const keyed = { ...clip('k', 100, 100, 3), in: 20, out: 120, volumeDb: { keys: [{ f: 20, v: -6 }, { f: 30, v: 0 }] } } as Item
    const t = [track('t1', [clip('c1', 0, 300, 2), keyed])]
    // Playhead 125 is 25 frames into the clip: source frame 45.
    expect(volumeOps(SEQ, t, ['c1', 'k'], -3, 125)).toEqual([
      { op: 'setItem', sequence: SEQ, item: 'c1', patch: { volumeDb: -3 }, expect: 2 },
      { op: 'setItem', sequence: SEQ, item: 'k', patch: { volumeDb: { keys: [{ f: 20, v: -6 }, { f: 30, v: 0 }, { f: 45, v: -3 }] } }, expect: 3 },
    ])
    // With the playhead off the keyed clip there is no frame to key: it is left alone.
    expect(volumeOps(SEQ, t, ['c1', 'k'], -3, 50).map((o) => (o as { item: string }).item)).toEqual(['c1'])
    expect(volumeOps(SEQ, t, ['k'], -3, 250)).toEqual([])
  })
  it('only allows dropping on a compatible track kind (R16)', () => {
    expect(canDropOn(clip('c', 0), 'audio')).toBe(true)
    expect(canDropOn(clip('c', 0), 'caption')).toBe(false)
    expect(canDropOn({ id: 'k', type: 'caption', start: 0, version: 1, duration: 5, text: '', style: 'd' }, 'video')).toBe(false)
  })
})

describe('draw palette (dark / light mode)', () => {
  it('paints the background, rows, ruler, track names and selection from the palette it is given', () => {
    const fills: string[] = []
    const strokes: string[] = []
    const { ctx } = spyCtx()
    Object.defineProperty(ctx, 'fillStyle', { set: (v: string) => void fills.push(v), get: () => '' })
    Object.defineProperty(ctx, 'strokeStyle', { set: (v: string) => void strokes.push(v), get: () => '' })
    const palette = { ...DARK_PALETTE, bg: '#000001', rowA: '#000002', rowB: '#000003', ruler: '#000004', rulerText: '#000005', labelBg: '#000006', label: '#000007', selection: '#000008' }
    draw(ctx, view(), [track('t1', [clip('c1', 0, 90)]), track('t2', [])], { width: 400, height: 200, fps: 30, selection: ['c1'], palette })
    for (const c of ['#000001', '#000002', '#000003', '#000004', '#000005', '#000006', '#000007']) expect(fills).toContain(c)
    expect(strokes).toContain('#000008')
    // Nothing of the default dark palette leaks into a custom one.
    expect(fills).not.toContain(DARK_PALETTE.bg)
  })

  it('reads the palette from the page tokens', () => {
    const el = document.createElement('div')
    el.style.setProperty('--tl-bg', '#101010')
    el.style.setProperty('--ink', '#202020')
    const p = paletteFrom((name) => el.style.getPropertyValue(name))
    expect(p.bg).toBe('#101010')
    expect(p.selection).toBe('#202020')
    // A missing token falls back to the dark default.
    expect(p.playhead).toBe(DARK_PALETTE.playhead)
  })

  it('takes the items’ own colours from tokens too (no raw colours in the drawing code)', () => {
    const el = document.createElement('div')
    el.style.setProperty('--tl-clip', '#010101')
    el.style.setProperty('--tl-scene', '#020202')
    el.style.setProperty('--tl-caption', '#030303')
    el.style.setProperty('--tl-sequence', '#040404')
    const p = paletteFrom((name) => el.style.getPropertyValue(name))
    expect([p.clip, p.scene, p.caption, p.sequence]).toEqual(['#010101', '#020202', '#030303', '#040404'])
    const fills: string[] = []
    const { ctx } = spyCtx()
    Object.defineProperty(ctx, 'fillStyle', { set: (v: string) => void fills.push(v), get: () => '' })
    draw(ctx, view(), [track('t1', [clip('c1', 0, 90)])], { width: 400, height: 200, fps: 30, palette: p })
    expect(fills).toContain('#010101')
  })
})

describe('draw', () => {
  it('is glass: it clears the canvas (the panel shows through), rounds clips and names, and the playhead has a head', () => {
    const fills: string[] = []
    const { ctx, calls } = spyCtx()
    Object.defineProperty(ctx, 'fillStyle', { set: (v: string) => void fills.push(v), get: () => '' })
    draw(ctx, view(), [track('t1', [clip('c1', 0, 90), clip('c2', 120, 90)]), track('t2', [])], { width: 400, height: 200, fps: 30, playhead: 30 })
    expect(calls.clearRect).toBe(1)
    expect(calls.roundRect ?? 0).toBeGreaterThanOrEqual(2 + 2) // two clips, two track names
    expect(fills.filter((f) => f === DARK_PALETTE.playhead).length).toBeGreaterThanOrEqual(2) // the line and its head
  })

  it('draws only the visible window of 5,000 items, fast', () => {
    const items = Array.from({ length: 5000 }, (_, i) => clip(`c${i}`, i * 40, 30))
    const tracks = [track('t1', items)]
    const opts: DrawOptions = { width: 800, height: 200, fps: 30 }
    const v = view({ startFrame: 100_000 })
    draw(spyCtx().ctx, v, tracks, opts) // warm up
    const { ctx, calls } = spyCtx()
    const t0 = performance.now()
    draw(ctx, v, tracks, opts)
    const ms = performance.now() - t0
    const visible = 800 / 40 + 1
    expect(calls.fillRect).toBeGreaterThan(0)
    expect(calls.fillRect).toBeLessThanOrEqual(visible + 10) // items + background/rows/playhead, never 5,000
    expect(ms).toBeLessThan(16)
  })
  it('draws thumbnails and waveform when asset images are supplied', () => {
    const { ctx, calls } = spyCtx()
    const sheet = {} as CanvasImageSource
    draw(ctx, view(), [track('t1', [clip('c1', 0, 90)])], {
      width: 400, height: 120, fps: 30,
      images: () => ({ thumbs: { meta: { count: 3, cols: 3, tileWidth: 160, tileHeight: 90, everySec: 1, tilesPerSheet: 30, sheets: ['a.jpg'] }, sheets: [sheet] }, peaks: Array.from({ length: 300 }, () => 0.5) }),
    })
    expect(calls.drawImage).toBeGreaterThan(0)
    expect(calls.stroke).toBeGreaterThan(0)
  })
  it('a reversed clip draws its thumbnails through its time map (last second first)', () => {
    const tile = (c: ClipItem) => {
      const { ctx, log } = recCtx()
      draw(ctx, view({ framesPerPx: 0.25 }), [track('t1', [c])], { width: 400, height: 120, fps: 30, images: () => ({ thumbs: sheetsOf() }) })
      // drawImage(sheet, sx, …): the first tile drawn, by its x in the sheet.
      return log.filter((c) => c.k === 'drawImage').map((c) => c.a[1])
    }
    const fwd = clip('c1', 0, 90)
    expect(tile(fwd)[0]).toBe(0)
    expect(tile(fwd).at(-1)).toBe(320)
    // Source 89 at timeline frame 0: the third second's tile.
    const rev = { ...fwd, speed: -1, speedFrom: 90, duration: 90 } as ClipItem
    expect(tile(rev)[0]).toBe(320)
    expect(tile(rev).at(-1)).toBe(0)
  })
  it('a fast clip draws its waveform through its time map', () => {
    // Sound only just after source 0.6 s until just before 0.7 s (peaks 61..68).
    const peaks = Array.from({ length: 300 }, (_, i) => (i > 60 && i < 69 ? 1 : 0))
    const loud = (c: ClipItem) => {
      const { ctx, log } = recCtx()
      draw(ctx, view(), [track('t1', [c])], { width: 400, height: 120, fps: 30, images: () => ({ peaks }) })
      // The wave's strokes, not the ruler's ticks (which stop at the ruler).
      const lines = log.filter((c) => (c.k === 'moveTo' || c.k === 'lineTo') && (c.a[1] as number) > RULER_H)
      // Pixels where the wave's line is taller than nothing.
      const out: number[] = []
      for (let i = 0; i + 1 < lines.length; i += 2) if (lines[i]!.a[0] === lines[i + 1]!.a[0] && lines[i]!.a[1] !== lines[i + 1]!.a[1]) out.push(Math.floor(lines[i]!.a[0] as number))
      return out
    }
    // 1x: source frames 18..20 (0.6 s .. 0.7 s) at pixels 18..20.
    expect(loud(clip('c1', 0, 90))).toEqual([18, 19, 20])
    // 2x: the same sound twice as early.
    expect(loud({ ...clip('c1', 0, 90), speed: 2, speedFrom: 0, duration: 45, out: 89 } as ClipItem)).toEqual([9, 10])
  })
  it('draws a picture clip’s own picture along it (DESIGN.md §1: clips keep their own pictures)', () => {
    const { ctx, calls } = spyCtx()
    const picture = { complete: true, naturalWidth: 160, naturalHeight: 90 } as unknown as CanvasImageSource
    draw(ctx, view(), [track('t1', [clip('c1', 0, 300)])], { width: 400, height: 120, fps: 30, images: () => ({ picture }) })
    // 300 px of clip at the track's height: the picture repeats along it.
    expect(calls.drawImage).toBeGreaterThan(1)
    // One still loading draws nothing and never throws.
    const loading = spyCtx()
    draw(loading.ctx, view(), [track('t1', [clip('c1', 0, 300)])], { width: 400, height: 120, fps: 30, images: () => ({ picture: { complete: false, naturalWidth: 0 } as unknown as CanvasImageSource }) })
    expect(loading.calls.drawImage).toBeUndefined()
    // A picture made small once (an ImageBitmap: width and height, no naturalWidth) draws the same way.
    const small = spyCtx()
    draw(small.ctx, view(), [track('t1', [clip('c1', 0, 300)])], { width: 400, height: 120, fps: 30, images: () => ({ picture: { width: 100, height: 56 } as unknown as CanvasImageSource }) })
    expect(small.calls.drawImage).toBeGreaterThan(1)
  })
  it('decodes a picture clip’s picture once at the track’s height, not at full size on every redraw', async () => {
    const made: unknown[] = []
    vi.stubGlobal('createImageBitmap', async (img: unknown, o: unknown) => {
      made.push(o)
      return { width: 100, height: 56, img }
    })
    const img = { naturalWidth: 4000, naturalHeight: 2240 } as HTMLImageElement
    const out = (await smallPicture(img, 56)) as unknown as { width: number; height: number }
    expect(made).toEqual([{ resizeHeight: 56, resizeQuality: 'medium' }])
    expect(out.height).toBe(56)
    // Without createImageBitmap (or when it fails) the picture itself is drawn.
    vi.stubGlobal('createImageBitmap', undefined)
    expect(await smallPicture(img, 56)).toBe(img)
    vi.unstubAllGlobals()
  })
  // Seen in the app: with the tracks scrolled down, clips and name pills showed over the ruler (it is see-through
  // glass, so drawing it last did not hide what lay under it).
  it('keeps rows, clips and track names below the ruler when the tracks are scrolled', () => {
    const shapes: { kind: string; y: number; clipTop: number | null }[] = []
    let rect: number | null = null
    let clipTop: number | null = null
    const stack: (number | null)[] = []
    const { ctx } = spyCtx()
    const c = ctx as unknown as Record<string, unknown>
    c.save = () => void stack.push(clipTop)
    c.restore = () => void (clipTop = stack.pop() ?? null)
    c.rect = (_x: number, y: number) => void (rect = y)
    c.clip = () => void (clipTop = rect)
    c.roundRect = (_x: number, y: number) => void shapes.push({ kind: 'round', y, clipTop })
    c.fillRect = (_x: number, y: number) => void shapes.push({ kind: 'fill', y, clipTop })
    // Scrolled 20 px: the first row starts 2 px under the window's top, under the ruler.
    draw(ctx, view({ scrollY: 20 }), [track('V1', [clip('c1', 0, 300)]), track('V2', [clip('c2', 0, 300)])], { width: 400, height: 200, fps: 30 })
    const underRuler = shapes.filter((s) => s.y < RULER_H && s.y > 0)
    expect(underRuler.length).toBeGreaterThan(0) // the scrolled first row, its clip and its name
    for (const s of underRuler) expect(s.clipTop).toBe(RULER_H)
    // The ruler itself is drawn unclipped, over the top.
    expect(shapes.filter((s) => s.kind === 'fill' && s.y === 0).at(-1)).toEqual({ kind: 'fill', y: 0, clipTop: null })
    expect(stack).toEqual([])
  })

  it('labels clips by file name and each track by its name (an off track by its switch, not words)', () => {
    const texts: string[] = []
    const { ctx } = spyCtx()
    ;(ctx as unknown as { fillText: (t: string) => void }).fillText = (t: string) => void texts.push(t)
    const muted = { ...track('A1', [], 'audio'), muted: true }
    draw(ctx, view(), [track('V1', [clip('c1', 0, 300)]), muted], { width: 800, height: 200, fps: 30, assetName: (id) => (id === 'a' ? 'beach.mp4' : id) })
    expect(texts).toContain('beach.mp4')
    expect(texts).not.toContain('a')
    expect(texts).toContain('V1')
    expect(texts).toContain('A1')
    expect(texts).not.toContain('A1 (muted)')
  })
})

describe('undo / redo via the human actor history (R31)', () => {
  const human: Actor = { kind: 'human', name: 'user' }
  const agent: Actor = { kind: 'agent', name: 'claude' }
  type E = { id: string; actor: Actor; runId: null; description: string; at: string; undone: boolean; undoOf?: { entryId: string } }
  const e = (id: string, actor: Actor, description: string, extra: Partial<E> = {}): E => ({ id, actor, runId: null, description, at: '', undone: false, ...extra })
  /** A stateful fake core: /api/undo marks the target undone and appends an undo entry. */
  const core = (entries: E[], reply: unknown = null) => {
    const posts: { path: string; body: { entryId: string; force?: boolean } }[] = []
    let n = 0
    const api = {
      get: vi.fn(async () => ({ entries: structuredClone(entries), runs: [] })),
      post: vi.fn(async (path: string, body: { entryId: string }) => {
        posts.push({ path, body })
        if (reply) return reply
        entries.find((x) => x.id === body.entryId)!.undone = true
        entries.push(e(`n${++n}`, human, 'Undo: x', { undoOf: { entryId: body.entryId } }))
        return { undone: 1, conflicts: [] }
      }),
    } as unknown as Api
    return { api, posts, entries }
  }
  it('undo targets the human last normal edit (skips agent, undone, and plain undo entries)', async () => {
    const { api, posts } = core([e('h1', human, 'Move'), e('h2', human, 'Trim', { undone: true }), e('a1', agent, 'Agent edit'), e('u1', human, 'Undo: Trim', { undoOf: { entryId: 'h2' } })])
    await undoLast(api, vi.fn())
    expect(posts).toEqual([{ path: '/api/undo', body: { entryId: 'h1', actor: human } }])
  })
  it('edit -> undo -> redo -> Ctrl+Z undoes the redo; then redo works again', async () => {
    const { api, posts, entries } = core([e('E', human, 'Move')])
    const t = vi.fn()
    await undoLast(api, t) // U1 undoes E
    await redoLast(api, t) // R undoes U1
    await undoLast(api, t) // undoes R, not E (E is undone, R is the latest redo)
    expect(posts.map((p) => p.body.entryId)).toEqual(['E', 'n1', 'n2'])
    await redoLast(api, t) // undoes the Undo of R
    expect(posts.map((p) => p.body.entryId)).toEqual(['E', 'n1', 'n2', 'n3'])
    await undoLast(api, t) // and that redo is undoable again
    expect(posts.at(-1)!.body.entryId).toBe('n4')
    expect(entries.length).toBe(6)
    expect(t).not.toHaveBeenCalled()
  })
  it('edit -> undo -> redo -> undo -> redo works', async () => {
    const { api, posts } = core([e('E', human, 'Move')])
    for (const f of [undoLast, redoLast, undoLast, redoLast]) await f(api, vi.fn())
    expect(posts.map((p) => p.body.entryId)).toEqual(['E', 'n1', 'n2', 'n3'])
  })
  it('rapid presses are serialized (each sees the previous entry)', async () => {
    const { api, posts } = core([e('E', human, 'Move')])
    await Promise.all([undoLast(api, vi.fn()), redoLast(api, vi.fn())])
    expect(posts.map((p) => p.body.entryId)).toEqual(['E', 'n1'])
  })
  it('conflicts produce a toast naming the count and never force', async () => {
    const { api, posts } = core([e('h1', human, 'Move')], { undone: 0, conflicts: ['c1', 'c2'] })
    const toast = vi.fn()
    await undoLast(api, toast)
    expect(toast).toHaveBeenCalledWith(expect.stringContaining('2'))
    expect(JSON.stringify(posts)).not.toContain('force')
  })
  it('the conflict toast counts items, tracks and comments separately', async () => {
    const { api } = core([e('h1', human, 'Move')], { undone: 0, conflicts: ['c1', 'track:tB', 'comment:k1', 'comment:k2'] })
    const toast = vi.fn()
    await undoLast(api, toast)
    expect(toast).toHaveBeenCalledWith('Not undone: 1 item, 1 track and 2 comments were changed since.')
    const one = core([e('h1', human, 'Move')], { undone: 0, conflicts: ['comment:k1'] })
    const toast1 = vi.fn()
    await undoLast(one.api, toast1)
    expect(toast1).toHaveBeenCalledWith('Not undone: 1 comment was changed since.')
    expect(conflictSummary(['a', 'b'])).toBe('2 items')
    expect(conflictSummary(['sequence:q', 'marker:m', 'asset:x'])).toBe('1 marker, 1 sequence and 1 asset')
  })
  it('nothing to undo -> toast, no POST', async () => {
    const { api, posts } = core([e('a1', agent, 'x')])
    const toast = vi.fn()
    await undoLast(api, toast)
    expect(posts).toEqual([])
    expect(toast).toHaveBeenCalled()
  })
})

describe('ImageCache', () => {
  it('reloads when the asset gains thumbs/waveform paths after import jobs finish', async () => {
    const cache = new ImageCache()
    const load = vi.fn(async (into: AssetImages) => void (into.peaks = [1]))
    const done = vi.fn()
    expect(cache.get('a', imageKey({}), load, done)).toBeUndefined()
    expect(load).not.toHaveBeenCalled() // nothing generated yet, and nothing cached either
    const key = imageKey({ waveform: 'cache/waveforms/a.json' })
    expect(cache.get('a', key, load, done)).toBeUndefined()
    await new Promise((r) => setTimeout(r, 0))
    expect(done).toHaveBeenCalledTimes(1)
    expect(cache.get('a', key, load, done)?.peaks).toEqual([1])
    expect(load).toHaveBeenCalledTimes(1)
    cache.get('a', imageKey({ waveform: 'cache/waveforms/a.json', thumbs: 'cache/thumbs/a.jpg' }), load, done) // changed meta -> reload
    expect(load).toHaveBeenCalledTimes(2)
  })
})

describe('broken thumbnails', () => {
  it('skips images that failed to load without throwing', () => {
    const { ctx, calls } = spyCtx()
    const broken = { complete: true, naturalWidth: 0 } as unknown as CanvasImageSource
    expect(() =>
      draw(ctx, view(), [track('t1', [clip('c1', 0, 90)])], {
        width: 400, height: 120, fps: 30,
        images: () => ({ thumbs: { meta: { count: 3, cols: 3, tileWidth: 160, tileHeight: 90, everySec: 1, tilesPerSheet: 30, sheets: ['a.jpg'] }, sheets: [broken] } }),
      }),
    ).not.toThrow()
    expect(calls.drawImage).toBeUndefined()
  })
})

describe('DragSession locking', () => {
  beforeEach(() => vi.useFakeTimers())
  afterEach(() => vi.useRealTimers())
  const human: Actor = { kind: 'human', name: 'user' }
  const mk = (failLock = false) => {
    const log: string[] = []
    const api = {
      post: vi.fn(async (p: string, b: { item: string }) => {
        if (failLock) throw new Error('locked')
        log.push(`POST ${p} ${b.item}`)
        return {}
      }),
      delete: vi.fn(async (p: string, b: { actor: Actor }) => {
        log.push(`DELETE ${p} ${b.actor.name}`)
        return {}
      }),
    } as unknown as Api
    return { api, log }
  }
  it('locks on start, renews every 5 s, unlocks once on finish', async () => {
    const { api, log } = mk()
    const s = new DragSession(api, 'c1', human, vi.fn())
    await s.start()
    expect(LOCK_RENEW_MS).toBe(5000)
    await vi.advanceTimersByTimeAsync(10_000)
    s.end()
    s.end()
    await vi.advanceTimersByTimeAsync(10_000)
    expect(log).toEqual(['POST /api/locks c1', 'POST /api/locks c1', 'POST /api/locks c1', 'DELETE /api/locks/c1 user'])
  })
  it('reports a failed lock and does not hold a timer', async () => {
    const { api } = mk(true)
    const failed = vi.fn()
    const s = new DragSession(api, 'c1', human, failed)
    await s.start()
    expect(failed).toHaveBeenCalled()
    expect(vi.getTimerCount()).toBe(0)
  })
})

describe('clip labels', () => {
  it('marks a masked clip and a linked copy', async () => {
    const { clipLabel } = await import('../src/timeline/draw')
    const c = { id: 'c', type: 'clip', start: 0, version: 1, asset: 'a', in: 0, out: 10, volumeDb: 0, transform: { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 } } as const
    expect(clipLabel(c, () => 'clip.mp4')).toBe('clip.mp4')
    expect(clipLabel({ ...c, mask: { asset: 'k', invert: false, feather: 2, grow: 0 } }, () => 'clip.mp4')).toBe('◐ clip.mp4')
    expect(clipLabel({ ...c, mask: { asset: 'k', invert: false, feather: 2, grow: 0 }, linkedTo: 'x' }, () => 'clip.mp4')).toBe('◐ ⧉ clip.mp4')
  })
  it("a clip's speed: a percentage, ◂ when reversed, the ramp's word for keys; nothing at a plain 100 %", async () => {
    const { speedLabel, speedTag } = await import('../src/timeline/draw')
    const c = clip('c', 0)
    const at = (speed: ClipItem['speed']) => ({ ...c, speed, speedFrom: 0, duration: 30 }) as ClipItem
    expect(speedLabel(c, 'Ramp')).toBeNull()
    expect(speedLabel(at(0.5), 'Ramp')).toBe('50%')
    expect(speedLabel(at(-2), 'Ramp')).toBe('200% ◂')
    expect(speedLabel(at(-1), 'Ramp')).toBe('100% ◂')
    expect(speedLabel(at(1 / 3), 'Ramp')).toBe('33%')
    expect(speedLabel(at({ keys: [{ f: 0, v: 0.5 }, { f: 20, v: 2 }] }), 'Ramp')).toBe('Ramp')
    expect(speedLabel(at({ keys: [{ f: 0, v: -0.5 }, { f: 20, v: -2 }] }), '속도 변화')).toBe('속도 변화 ◂')
    expect(speedTag(at(-2))).toEqual({ pct: '200%', reversed: true })
    expect(speedTag(at({ keys: [{ f: 0, v: 2 }] }))).toEqual({ pct: null, reversed: false })
  })
  it('draws the speed label after the name, in the words it is given', () => {
    const { ctx, log } = recCtx()
    const c = { ...clip('c', 0, 200), speed: { keys: [{ f: 0, v: 0.5 }, { f: 20, v: 2 }] }, speedFrom: 0, duration: 200 } as ClipItem
    draw(ctx, view(), [track('t1', [c])], { width: 400, height: 120, fps: 30, assetName: () => 'a.mp4', speedRamp: '속도 변화' })
    const texts = log.filter((l) => l.k === 'fillText').map((l) => [l.a[0], l.a[1]])
    const name = texts.find((t) => t[0] === 'a.mp4')!
    const tag = texts.find((t) => t[0] === '속도 변화')!
    expect(tag[1] as number).toBeGreaterThan(name[1] as number)
  })
})

describe('key diamonds and fx', () => {
  const keyedClip = (): ClipItem =>
    ({
      ...clip('k', 100, 60),
      in: 20,
      out: 80,
      transform: { ...T, x: { keys: [{ f: 20, v: 0 }, { f: 50, v: 10 }, { f: 500, v: 3 }] }, rotation: { keys: [{ f: 50, v: 0 }, { f: 70, v: 5 }] } },
      volumeDb: { keys: [{ f: 5, v: -6 }, { f: 30, v: 0 }] },
      color: { exposure: { keys: [{ f: 30, v: 0 }, { f: 79, v: 1 }] }, contrast: 0.2 },
    }) as ClipItem

  it('itemKeyTimes merges keys from every property inside the visible range', () => {
    // Clip starts at 100 with in 20: source frame f is timeline frame 80 + f. Visible: 100..160 (f 20..79).
    expect(itemKeyTimes(keyedClip())).toEqual([100, 110, 130, 150, 159])
    expect(itemKeyTimes(clip('p', 0))).toEqual([])
    const scene = { id: 's', type: 'scene', start: 10, version: 1, src: 'x', props: {}, in: 5, duration: 40, transform: { ...T, scale: { keys: [{ f: 5, v: 1 }, { f: 25, v: 2 }] } } } as unknown as Item
    expect(itemKeyTimes(scene)).toEqual([10, 30])
  })

  it('itemKeyTimes of a clip with speed goes through its map and skips keys it never shows', () => {
    // 0.5x from source 20 at timeline 0: source 25 is first reached (rounded) at frame 9; 10 and 40 are never shown.
    const slow = { ...clip('s', 0), in: 20, out: 30, speed: 0.5, speedFrom: 20, duration: 20, transform: { ...T, x: { keys: [{ f: 10, v: 0 }, { f: 20, v: 1 }, { f: 25, v: 2 }, { f: 40, v: 3 }] } } } as ClipItem
    expect(itemKeyTimes(slow)).toEqual([0, 9])
    // Reversed: source 29 down to 20 over frames 0..9.
    const rev = { ...clip('r', 0), in: 20, out: 30, speed: -1, speedFrom: 30, duration: 10, transform: { ...T, x: { keys: [{ f: 5, v: 0 }, { f: 20, v: 1 }, { f: 29, v: 2 }, { f: 31, v: 3 }] } } } as ClipItem
    expect(itemKeyTimes(rev)).toEqual([0, 9])
  })

  it('itemKeyTimes shows speed keys at their timeline frames (speed frames less speedCut)', () => {
    // Speed keys at speed frames 4, 20 and 90; the clip starts at 100, 10 speed frames into its map, 60 frames long.
    const ramp = { ...clip('r', 100, 60), speed: { keys: [{ f: 4, v: 1 }, { f: 20, v: 0.5 }, { f: 90, v: 2 }] }, speedFrom: 0, speedCut: 10, duration: 60 } as ClipItem
    // 4 is before its first frame, 90 is past its end; 20 is frame 110.
    expect(itemKeyTimes(ramp)).toEqual([110])
    // A plain speed has no keys.
    expect(itemKeyTimes({ ...ramp, speed: 0.5 })).toEqual([])
  })

  it('itemKeyTimes shows the keys of page effect settings; preset channels stay out', () => {
    // Clip at 100 with in 20: source frame f is timeline frame 80 + f.
    const paged = {
      ...clip('p', 100, 60),
      in: 20,
      out: 80,
      effects: [
        { id: 'e1', effect: 'effects/glow.html', on: true, settings: { amount: { keys: [{ f: 25, v: 0 }, { f: 40, v: 1 }, { f: 90, v: 1 }] }, tint: '#ffffff', soft: true, size: 3 } },
        // An effect that is off keeps its keys too (they are the user's).
        { id: 'e2', effect: 'effects/x', on: false, settings: { n: { keys: [{ f: 30, v: 0 }] } } },
        { id: 'e3', effect: 'shake', on: true, settings: { at: 20, length: 10, strength: 5 }, channels: { x: [{ f: 20, v: 0 }, { f: 22, v: 5 }] } },
      ],
    } as unknown as ClipItem
    // 90 is past the clip's end.
    expect(itemKeyTimes(paged)).toEqual([105, 110, 120])
  })

  it('a clip with an effect is labelled fx', async () => {
    const { clipLabel } = await import('../src/timeline/draw')
    const fx = (on: boolean) => [{ id: 'e1', effect: 'shake', on, settings: {}, channels: {} }] as unknown as ClipItem['effects']
    expect(clipLabel({ ...clip('c', 0), effects: fx(true) }, () => 'a.mp4')).toBe('fx a.mp4')
    expect(clipLabel({ ...clip('c', 0), effects: fx(false) }, () => 'a.mp4')).toBe('a.mp4')
    expect(clipLabel({ ...clip('c', 0), mask: { asset: 'k', invert: false, feather: 2, grow: 0 }, linkedTo: 'x', effects: fx(true) }, () => 'a.mp4')).toBe('◐ ⧉ fx a.mp4')
  })

  it('the ruler writes its times from the top, in the timeline font, after the rows are clipped and let go', () => {
    const { ctx, log } = stateCtx()
    draw(ctx, view(), [track('t1', [clip('c', 0, 60)])], { width: 400, height: 120, fps: 30 })
    const stamps = log.filter((l) => l.k === 'fillText' && l.a[2] === 4)
    expect(stamps.length).toBeGreaterThan(0)
    for (const s of stamps) {
      expect(s.baseline).toBe('top')
      expect(String(s.font)).toMatch(/^11px /)
    }
  })

  it("the selected item's diamonds draw over the track names, so a key at the clip's start is never hidden", () => {
    const { ctx, log } = stateCtx()
    draw(ctx, view(), [track('t1', [keyedClip()])], { width: 400, height: 200, fps: 30, selection: ['k'] })
    const name = log.findIndex((l) => l.k === 'fillText' && l.a[0] === 't1')
    const firstKey = log.findIndex((l) => l.k === 'closePath')
    expect(name).toBeGreaterThan(-1)
    expect(firstKey).toBeGreaterThan(name)
  })

  it("a key on a clip's first or last frame draws its whole diamond inside the clip", () => {
    const { ctx, log } = stateCtx()
    const c = { ...clip('e', 0, 60), transform: { ...T, x: { keys: [{ f: 0, v: 0 }, { f: 59, v: 1 }] } } } as ClipItem
    draw(ctx, view(), [track('t1', [c])], { width: 400, height: 200, fps: 30, selection: ['e'] })
    const name = log.findIndex((l) => l.k === 'fillText' && l.a[0] === 't1')
    // Each diamond starts at its top point: moveTo(x, cy - r).
    const tops = log.slice(name).filter((l) => l.k === 'moveTo' && (l.a[1] as number) > RULER_H).map((l) => l.a[0] as number)
    expect(tops).toHaveLength(2)
    expect(tops[0]! - 4).toBeGreaterThanOrEqual(1)
    expect(tops[1]! + 4).toBeLessThanOrEqual(60 - 1)
  })

  it('diamonds draw only for the selected item', () => {
    const tracks = [track('t1', [keyedClip()])]
    const count = (selection: string[]) => {
      const { ctx, calls } = spyCtx()
      draw(ctx, view(), tracks, { width: 400, height: 200, fps: 30, selection })
      return calls.closePath ?? 0
    }
    const base = count([])
    expect(count(['k']) - base).toBe(5)
    expect(count(['other'])).toBe(base)
  })
})

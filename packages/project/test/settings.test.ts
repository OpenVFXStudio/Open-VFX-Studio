// Paste settings (settings.ts): what each part takes along, where keys land, and what is left alone. The cases Rust runs
// too are in conformance/plan/plan-cases.json (plan-cases.test.ts).
import { describe, expect, it } from 'vitest'
import { copyItems, hasKeys, pasteSettings, settingsFrom, settingsOf, SETTINGS, valueAt, withSpeed, type ClipItem, type Item, type Keyed, type Sequence, type Setting } from '../src/index.js'
import { itemTimelineFrame } from '../src/resolve.js'
import { ASSETS, TR, applied, clip, find, scene, sequence, track } from './plan-kit.js'

const asset = (id: string) => ASSETS[id]
const V = (id: string, items: Item[], over = {}) => track(id, 'video', items, over)
const A = (id: string, items: Item[]) => track(id, 'audio', items)
const paste = (seq: Sequence, from: string[], to: string[], what: readonly Setting[] = SETTINGS, keys = true, at?: number) => pasteSettings(seq, settingsFrom(copyItems(seq, from), at), to, { what, keys, asset })
const after = (seq: Sequence, id: string, ...rest: [string[], string[], (readonly Setting[])?, boolean?, number?]) => find(applied(seq, paste(seq, ...rest)), id) as ClipItem

const fade: Keyed = { keys: [{ f: 105, v: 0 }, { f: 115, v: 1, ease: 'in' }, { f: 120, v: 0.5 }] }

describe('paste settings', () => {
  it('puts the keys of a ramp at their moments on the timeline; between two of them the curve goes at the pace of the clip it is on now', () => {
    const a0 = withSpeed(clip('a', 0, 80) as ClipItem, { keys: [{ f: 0, v: 1 }, { f: 20, v: 3 }] }, 40)
    const a = { ...a0, transform: { ...a0.transform, x: { keys: [a0.in + 4, a0.in + 40, a0.out - 4].map((f, v) => ({ f, v })) } } }
    const b = after(sequence(V('v1', [a, clip('b', 100, 140)])), 'b', ['a'], ['b'], ['place'])
    const moments = (c: ClipItem) => (c.transform.x as { keys: { f: number }[] }).keys.map((k) => itemTimelineFrame(c, k.f)! - c.start)
    expect(moments(b)).toEqual(moments(a))
  })

  it('puts every part on the others in one op each, and only the parts asked for', () => {
    const a = clip('a', 0, 30, { transform: { ...TR, x: 50, scaleX: 2, opacity: 0.5, blend: 'screen', cropLeft: 0.1 }, color: { exposure: 1, lut: 'luts/a.cube' }, volumeDb: -6, sound: { pan: -1, clean: 1 }, chroma: { color: '#00ff00', range: 0.4, edge: 0.2, spill: 0.5 }, fadeIn: 5 })
    const seq = sequence(V('v1', [a, clip('b', 30, 60, { color: { contrast: 1 }, sound: { clean: 0.5, low: 3 }, fadeOut: 4 }), clip('c', 60, 90)]))
    const p = paste(seq, ['a'], ['b', 'c'], SETTINGS.filter((s) => s !== 'effects' && s !== 'speed'))
    expect(p.ops).toHaveLength(2)
    const b = find(applied(seq, p), 'b') as ClipItem
    expect(b.transform).toEqual((a as ClipItem).transform)
    expect(b.color).toEqual({ exposure: 1, lut: 'luts/a.cube' })
    expect(b.volumeDb).toBe(-6)
    // A cleaned sound was made of its own file: it stays, and is not taken over.
    expect(b.sound).toEqual({ pan: -1, clean: 0.5 })
    expect(b.fadeIn).toBe(5)
    expect(b.fadeOut).toBeUndefined()
    expect(b.chroma).toEqual((a as ClipItem).chroma)
    expect((b.in, b.start)).toBe(30)
    const only = after(seq, 'c', ['a'], ['c'], ['crop'])
    expect(only.transform).toEqual({ ...TR, cropLeft: 0.1 })
    expect(only.color).toBeUndefined()
  })

  it('names the parts the copied clip has, each from the first clip that has it', () => {
    const pic = clip('p', 0, 30, { audio: false, color: { exposure: 1 } })
    const snd = clip('s', 0, 30, { volumeDb: -3 })
    const seq = sequence(V('v1', [pic, clip('q', 30, 60, { audio: false })]), A('a1', [snd, clip('t', 30, 60)]))
    const from = settingsFrom(copyItems(seq, ['p', 's']))
    const has = settingsOf(from, asset)
    expect(Object.keys(has).sort()).toEqual(['color', 'sound'])
    expect([has.color!.item.id, has.sound!.item.id]).toEqual(['p', 's'])
    const done = applied(seq, paste(seq, ['p', 's'], ['q', 't'], ['color', 'sound']))
    expect(find(done, 'q')).toMatchObject({ color: { exposure: 1 }, volumeDb: 0 })
    expect(find(done, 't')).toMatchObject({ volumeDb: -3 })
    expect(find(done, 't')).not.toHaveProperty('color')
  })

  it('keeps keys as far after the start as they were', () => {
    const seq = sequence(V('v1', [clip('a', 0, 30, { transform: { ...TR, opacity: fade } }), clip('b', 40, 70, { in: 500 })]))
    expect(after(seq, 'b', ['a'], ['b'], ['opacity']).transform.opacity).toEqual({ keys: [{ f: 505, v: 0 }, { f: 515, v: 1, ease: 'in' }, { f: 520, v: 0.5 }] })
    expect(hasKeys(find(seq, 'a'), ['opacity'])).toBe(true)
    expect(hasKeys(find(seq, 'a'), ['place', 'color'])).toBe(false)
  })

  it('without keys takes the value under the playhead, else the middle one', () => {
    const seq = sequence(V('v1', [clip('a', 0, 30, { transform: { ...TR, opacity: fade } }), clip('b', 40, 70)]))
    expect(after(seq, 'b', ['a'], ['b'], ['opacity'], false, 10).transform.opacity).toBe(0.5)
    expect(after(seq, 'b', ['a'], ['b'], ['opacity'], false, 99).transform.opacity).toBe(1)
    expect(after(seq, 'b', ['a'], ['b'], ['opacity'], false).transform.opacity).toBe(1)
  })

  for (const [name, own, theirs] of [
    ['a fast clip onto a plain one', 2, 1],
    ['a plain clip onto a slow one', 1, 0.5],
    ['a plain clip onto one that plays backwards', 1, -1],
    ['backwards onto forwards', -2, 1],
    ['backwards onto backwards', -1, -1],
  ] as [string, Keyed, Keyed][])
    it(`keeps the motion on the timeline whatever the speeds: ${name}`, () => {
      const at = (id: string, start: number, speed: Keyed) => (speed === 1 ? clip(id, start, start + 40) : withSpeed(clip(id, start, start + 80) as ClipItem, speed, 40)) as ClipItem
      const mid = (c: ClipItem) => Math.round((c.in + c.out) / 2)
      const a0 = at('a', 0, own)
      const list = [{ f: a0.in + 4, v: 0, ease: 'in' as const }, { f: mid(a0), v: 100, ease: 'hold' as const }, { f: a0.out - 4, v: 20 }]
      const a = { ...a0, transform: { ...a0.transform, x: { keys: list } } }
      const seq = sequence(V('v1', [a, at('b', 100, theirs)]))
      const b = after(seq, 'b', ['a'], ['b'], ['place'])
      const frameOf = (c: ClipItem, t: number) => {
        // The key time at timeline frame t of the clip, by its inverse.
        const m = c.speed === undefined ? c.in + t : undefined
        if (m !== undefined) return m
        for (let f = c.in - 1; f <= c.out + 1; f++) if (itemTimelineFrame(c, f) === c.start + t) return f
        return null
      }
      let checked = 0
      for (const t of [0, 8, 12, 25, 39]) {
        const [fa, fb] = [frameOf(a, t), frameOf(b, t)]
        if (fa === null || fb === null) continue
        checked++
        // Keys lie on whole source frames: up to one frame of motion apart.
        const near = [-2, -1, 0, 1, 2].map((d) => valueAt(a.transform.x, fa + d))
        expect(valueAt(b.transform.x, fb)).toBeGreaterThanOrEqual(Math.min(...near) - 0.5)
        expect(valueAt(b.transform.x, fb)).toBeLessThanOrEqual(Math.max(...near) + 0.5)
      }
      expect(checked).toBeGreaterThan(1)
    })

  it('speed changes the length, up to the next clip, and the keys go onto the new one', () => {
    const a = withSpeed(clip('a', 0, 60) as ClipItem, 2, null)
    const seq = sequence(V('v1', [{ ...a, transform: { ...a.transform, x: { keys: [{ f: 100, v: 0 }, { f: 140, v: 9 }] } } }, clip('b', 40, 100), clip('c', 100, 130)]))
    const b = after(seq, 'b', ['a'], ['b'], ['place', 'speed'])
    expect([b.speed, b.duration]).toEqual([2, 30])
    expect((b.transform.x as { keys: { f: number; v: number }[] }).keys.map((k) => [k.f, k.v])).toEqual([[100, 0], [140, 9]])
    const slow = sequence(V('v1', [withSpeed(clip('a', 0, 10) as ClipItem, 0.5, null), clip('b', 40, 100), clip('c', 100, 130)]))
    expect(after(slow, 'b', ['a'], ['b'], ['speed'])).toMatchObject({ speed: 0.5, duration: 60, in: 100, out: 130 })
    // And back to plain, when it is asked for and the copied clip has none.
    expect(after(slow, 'a', ['c'], ['a'], ['speed'])).not.toHaveProperty('speed')
  })

  it('a built-in look keeps its place in the clip, with and without keys', () => {
    const shake = { id: 'e1', effect: 'shake', on: true, settings: { at: 110, length: 5, strength: 20 }, channels: { x: [{ f: 110, v: 1 }, { f: 115, v: 0 }] } }
    const page = { id: 'e2', effect: 'effects/glow.html', on: true, settings: { amount: { keys: [{ f: 100, v: 0 }, { f: 129, v: 1 }] }, tint: '#ffffff' } }
    const adj = { id: 'j', type: 'adjustment', version: 1, start: 0, duration: 30 } as Item
    const seq = sequence(V('v1', [clip('a', 0, 30, { effects: [shake, page] }), clip('b', 30, 60, { in: 200 })]), V('v2', [adj]))
    for (const keys of [true, false]) {
      const [s, p] = after(seq, 'b', ['a'], ['b'], ['effects'], keys).effects!
      expect(s).toMatchObject({ settings: { at: 210, length: 5 }, channels: { x: [{ f: 210, v: 1 }, { f: 215, v: 0 }] } })
      expect(p!.settings).toEqual({ amount: keys ? { keys: [{ f: 200, v: 0 }, { f: 229, v: 1 }] } : 0.5172, tint: '#ffffff' })
    }
    // An adjustment clip takes the built-in ones only.
    expect((find(applied(seq, paste(seq, ['a'], ['j'], ['effects'])), 'j') as { effects: unknown[] }).effects).toEqual([{ ...shake, settings: { ...shake.settings, at: 10 }, channels: { x: [{ f: 10, v: 1 }, { f: 15, v: 0 }] } }])
  })

  it('leaves out locked tracks, what cannot have the part, a copy that follows, and the copied clip among others', () => {
    const seq = sequence(
      V('v1', [clip('a', 0, 10, { color: { exposure: 1 }, volumeDb: -5 }), clip('b', 10, 20), clip('i', 20, 30, { asset: 'still' }), scene('s', 30, 40)]),
      V('v2', [clip('b2', 10, 20, { linkedTo: 'b' })]),
      V('v3', [clip('l', 0, 10)], { locked: true }),
    )
    const p = paste(seq, ['a'], ['a', 'b', 'b2', 'i', 's', 'l'], ['color', 'sound'])
    expect(p.changed).toEqual(['b', 'i'])
    expect(p.stopped).toEqual({ why: 'locked', track: 'v3' })
    expect(p.ops[1]).toMatchObject({ item: 'i', patch: { color: { exposure: 1 } } })
    expect((p.ops[1] as { patch: object }).patch).not.toHaveProperty('volumeDb')
    expect(find(applied(seq, p), 'b2')).toMatchObject({ color: { exposure: 1 } })
    expect(paste(seq, ['a'], ['a'], ['color']).changed).toEqual(['a'])
  })

  it('takes a part off when it is asked for and the copied clip has none', () => {
    const seq = sequence(V('v1', [clip('a', 0, 10), clip('b', 10, 20, { color: { exposure: 1 }, effects: [], sound: { low: 2 }, volumeDb: -4, transform: { ...TR, x: 5, flipX: true } })]))
    const b = after(seq, 'b', ['a'], ['b'], SETTINGS)
    expect(b).not.toHaveProperty('color')
    expect(b).not.toHaveProperty('sound')
    expect(b.volumeDb).toBe(0)
    expect(b.transform).toEqual({ ...TR, flipX: false })
  })
})

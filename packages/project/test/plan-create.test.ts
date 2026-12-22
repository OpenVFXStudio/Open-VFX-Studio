// The plans that make or tie things: copy, paste, duplicate, reorder, detach sound, link.
import { describe, expect, it } from 'vitest'
import { copyItems, detachAudio, drift, duplicateItems, linkItems, moveItems, pasteItems, reorderItem, trackHeard, unlinkItems, withSpeed, type ClipItem, type Item } from '../src/index.js'
import { applied, cap, clip, find, hasSound, idMaker, scene, sequence, track, view } from './plan-kit.js'

const sped = (c: Item, speed: Parameters<typeof withSpeed>[1]): Item => withSpeed(c as ClipItem, speed, null)
const pair = (n: string, start: number, end: number) => ({ v: clip(`v${n}`, start, end, { audio: false, link: `l${n}` }), a: clip(`a${n}`, start, end, { link: `l${n}` }) })

describe('copy, paste, duplicate', () => {
  const p = pair('1', 10, 20)
  const seq = sequence(track('V1', 'video', [p.v, clip('b', 25, 35)]), track('V2', 'video', [clip('top', 10, 20, { linkedTo: 'v1' })]), track('A1', 'audio', [p.a]))
  it('is plain data that outlives what it was copied from', () => {
    const c = copyItems(seq, ['v1', 'a1'])
    expect(JSON.parse(JSON.stringify(c))).toEqual(c)
    expect(c.length).toBe(10)
    expect(c.items.map((i) => [i.id, i.kind, i.row, i.at])).toEqual([['v1', 'video', 0, 0], ['top', 'video', 1, 0], ['a1', 'audio', 0, 0]])
  })
  it('pastes where it was copied from when there is room, with links of its own', () => {
    const r = pasteItems(seq, copyItems(seq, ['v1', 'a1']), 40, { newId: idMaker() })
    const after = applied(seq, r)
    expect(r.created).toEqual(['i-1', 'i-2', 'i-3'])
    expect(view(after)).toEqual({ V1: 'v1 10-20, b 25-35, i-1 40-50', V2: 'top 10-20, i-2 40-50', A1: 'a1 10-20, i-3 40-50' })
    expect(find(after, 'i-1')).toMatchObject({ link: 'l-4', version: 1, audio: false })
    expect(find(after, 'i-3')).toMatchObject({ link: 'l-4' })
    expect(find(after, 'i-2')).toMatchObject({ linkedTo: 'i-1' })
  })
  it('drops a link whose other half was not copied', () => {
    expect(find(applied(seq, pasteItems(seq, copyItems(seq, ['a1']), 40, { newId: idMaker() })), 'i-1')).not.toHaveProperty('link')
    expect(find(applied(seq, pasteItems(seq, copyItems(seq, ['top']), 40, { newId: idMaker() })), 'i-1')).not.toHaveProperty('linkedTo')
  })
  it('never lands on others: a free track, or a new one', () => {
    const after = applied(seq, pasteItems(seq, copyItems(seq, ['b']), 12, { newId: idMaker() }))
    expect(after.tracks.map((t) => t.id)).toEqual(['V1', 'V2', 't-2', 'A1'])
    expect(view(after)['t-2']).toBe('i-1 12-22')
  })
  it('makes the tracks a sequence lacks', () => {
    const empty = sequence()
    const after = applied(empty, pasteItems(empty, copyItems(seq, ['v1', 'a1']), 0, { newId: idMaker() }))
    expect(after.tracks.map((t) => `${t.kind} ${t.name}`)).toEqual(['video V1', 'video V2', 'audio A1'])
  })
  it('duplicates right after the selection', () => {
    expect(view(applied(seq, duplicateItems(seq, ['b'], { newId: idMaker() }))).V1).toBe('v1 10-20, b 25-35, i-1 35-45')
    expect(duplicateItems(seq, ['gone'])).toEqual({ ops: [], created: [] })
  })
})

describe('reorderItem', () => {
  const p = [pair('1', 0, 10), pair('2', 10, 30), pair('3', 30, 35)] as const
  const seq = sequence(track('V1', 'video', p.map((x) => x.v)), track('A1', 'audio', p.map((x) => x.a)), track('M', 'audio', [clip('song', 0, 100, { asset: 'song' })]))
  it('puts the clip in at the nearest cut; the ones between close up, with their sound', () => {
    expect(view(applied(seq, reorderItem(seq, 'v1', 28)))).toEqual({ V1: 'v2 0-20, v1 20-30, v3 30-35', A1: 'a2 0-20, a1 20-30, a3 30-35', M: 'song 0-100' })
    expect(view(applied(seq, reorderItem(seq, 'v3', 2)))).toEqual({ V1: 'v3 0-5, v1 5-15, v2 15-35', A1: 'a3 0-5, a1 5-15, a2 15-35', M: 'song 0-100' })
    expect(view(applied(seq, reorderItem(seq, 'v1', 99))).V1).toBe('v2 0-20, v3 20-25, v1 25-35')
  })
  it('stays when the nearest cut is its own', () => {
    expect(reorderItem(seq, 'v2', 12)).toEqual({ ops: [] })
    expect(reorderItem(seq, 'v1', 6)).toEqual({ ops: [] })
    expect(reorderItem(seq, 'gone', 6)).toEqual({ ops: [] })
  })
  it('linked: false leaves the sound where it is', () => {
    expect(view(applied(seq, reorderItem(seq, 'v1', 28, { linked: false })))).toMatchObject({ V1: 'v2 0-20, v1 20-30, v3 30-35', A1: 'a1 0-10, a2 10-30, a3 30-35' })
  })
  it('puts a sound that would run into another on a free track', () => {
    const s = sequence(track('V1', 'video', [p[0].v, clip('v2', 10, 30)]), track('A1', 'audio', [p[0].a, clip('fx', 15, 35)]), track('A2', 'audio'))
    expect(view(applied(s, reorderItem(s, 'v1', 30)))).toEqual({ V1: 'v2 0-20, v1 20-30', A1: 'fx 15-35', A2: 'a1 20-30' })
  })
  it('refuses on a locked track, and leaves a locked partner', () => {
    const s = sequence(track('V1', 'video', [clip('a', 0, 10), clip('b', 10, 20)], { locked: true }))
    expect(reorderItem(s, 'a', 20)).toEqual({ ops: [], stopped: { why: 'locked', track: 'V1' } })
    const half = sequence(track('V1', 'video', p.map((x) => x.v)), track('A1', 'audio', p.map((x) => x.a), { locked: true }))
    const q = reorderItem(half, 'v1', 28)
    expect(q.stopped).toEqual({ why: 'locked', track: 'A1' })
    expect(view(applied(half, q))).toEqual({ V1: 'v2 0-20, v1 20-30, v3 30-35', A1: 'a1 0-10, a2 10-30, a3 30-35' })
  })
})

describe('detachAudio', () => {
  it('puts the sound on the first free sound track, linked, and silences the picture', () => {
    const seq = sequence(track('V1', 'video', [clip('a', 0, 10, { volumeDb: -6 }), sped(clip('b', 10, 30), 2)]), track('A1', 'audio', [clip('s', 5, 8)]), track('A2', 'audio'))
    const r = detachAudio(seq, ['a', 'b'], hasSound, { newId: idMaker() })
    const after = applied(seq, r)
    expect(r.created).toEqual(['i-2', 'i-4'])
    expect(view(after)).toEqual({ V1: 'a 0-10, b 10-20', A1: 's 5-8, i-4 10-20', A2: 'i-2 0-10' })
    expect(find(after, 'a')).toMatchObject({ audio: false, link: 'l-1' })
    expect(find(after, 'i-2')).toMatchObject({ link: 'l-1', volumeDb: -6, in: 100, out: 110 })
    expect(find(after, 'i-2')).not.toHaveProperty('audio')
    expect(find(after, 'i-4')).toMatchObject({ speed: 2, speedFrom: 100, duration: 10, link: 'l-3' })
    expect(drift(after, 'a')).toBe(0)
  })
  it('makes a track when none is free, passing over locked and muted ones', () => {
    const seq = sequence(track('V1', 'video', [clip('a', 0, 10)]), track('A1', 'audio', [], { locked: true }), track('A2', 'audio', [], { muted: true }))
    const after = applied(seq, detachAudio(seq, ['a'], hasSound, { newId: idMaker() }))
    expect(after.tracks.map((t) => `${t.id} ${t.name}`)).toEqual(['V1 V1', 'A1 A1', 'A2 A2', 't-3 A3'])
  })
  it('is heard as the picture was: with a solo on it goes on a track that is on solo as the picture is, or a new one', () => {
    const solo = { solo: true }
    const at = (v: object, a1: object, a2: object) => {
      const seq = sequence(track('V1', 'video', [clip('a', 0, 10)], v), track('A1', 'audio', [], a1), track('A2', 'audio', [], a2))
      const after = applied(seq, detachAudio(seq, ['a'], hasSound, { newId: idMaker() }))
      const to = after.tracks.find((t) => t.items.some((i) => i.id === 'i-2'))!
      expect(trackHeard(after.tracks, to)).toBe(trackHeard(seq.tracks, seq.tracks[0]!))
      return to.name
    }
    expect(at(solo, {}, solo)).toBe('A2')
    expect(at(solo, {}, {})).toBe('A3')
    expect(at({}, solo, {})).toBe('A2')
    expect(at({}, {}, {})).toBe('A1')
  })
  it('passes over what has no sound of its own to give', () => {
    const seq = sequence(track('V1', 'video', [clip('a', 0, 10, { asset: 'silent' }), clip('b', 10, 20, { audio: false }), scene('s', 20, 30)]), track('A1', 'audio', [clip('x', 0, 10)]))
    expect(detachAudio(seq, ['a', 'b', 's', 'x', 'gone'], hasSound)).toEqual({ ops: [], created: [] })
  })
  it('says a locked picture is locked', () => {
    const seq = sequence(track('V1', 'video', [clip('a', 0, 10)], { locked: true }))
    expect(detachAudio(seq, ['a'], hasSound)).toEqual({ ops: [], created: [], stopped: { why: 'locked', track: 'V1' } })
  })
})

describe('linkItems, unlinkItems, drift', () => {
  const seq = sequence(track('V1', 'video', [clip('a', 0, 10), clip('b', 10, 20)]), track('A1', 'audio', [clip('s', 0, 10)]), track('C1', 'caption', [cap('c', 0, 5)]))
  it('links clips under one new id and unlinks them', () => {
    const linked = applied(seq, linkItems(seq, ['a', 's', 'c'], { newId: idMaker() }))
    expect(find(linked, 'a')).toMatchObject({ link: 'l-1' })
    expect(find(linked, 's')).toMatchObject({ link: 'l-1' })
    expect(linkItems(linked, ['a', 's'])).toEqual({ ops: [] })
    const off = applied(linked, unlinkItems(linked, ['a']))
    for (const id of ['a', 's']) expect(find(off, id)).not.toHaveProperty('link')
    expect(linkItems(seq, ['a', 'c'])).toEqual({ ops: [] })
  })
  it('the others keep their link when one of three leaves', () => {
    const three = applied(seq, linkItems(seq, ['a', 's', 'b'], { newId: idMaker() }))
    const off = applied(three, unlinkItems(three, ['b']))
    expect(find(off, 'a')).toMatchObject({ link: 'l-1' })
    expect(find(off, 'b')).not.toHaveProperty('link')
  })
  it('counts the frames a pair is apart, positive for the later one', () => {
    const p = pair('1', 10, 20)
    const at = (v: Item, a: Item) => {
      const s = sequence(track('V1', 'video', [v]), track('A1', 'audio', [a]))
      return [drift(s, v.id), drift(s, a.id)]
    }
    expect(at(p.v, p.a)).toEqual([0, 0])
    expect(at({ ...p.v, start: 13 }, p.a)).toEqual([3, -3])
    // A trimmed start is not a drift.
    expect(at(p.v, { ...p.a, start: 14, in: 104 } as Item)).toEqual([0, 0])
    for (const speed of [2, -1.5, { keys: [{ f: 0, v: 1 }, { f: 8, v: 3 }] }]) {
      expect(at({ ...sped(p.v, speed), start: 13 }, sped(p.a, speed))).toEqual([3, -3])
    }
    expect(drift(seq, 'a')).toBe(0)
    expect(drift(seq, 'gone')).toBe(0)
  })
  it('putting a pair back is a move by minus its drift', () => {
    const p = pair('1', 10, 20)
    const s = sequence(track('V1', 'video', [p.v]), track('A1', 'audio', [{ ...p.a, start: 14 }]))
    expect(drift(applied(s, moveItems(s, ['a1'], { delta: -drift(s, 'a1'), trackDelta: 0 })), 'a1')).toBe(0)
  })
})

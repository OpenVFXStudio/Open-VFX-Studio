// The box and the handles on the preview's picture as plain numbers (preview/hands.ts): a table of clips that are
// cropped, turned, letterboxed or moved by something else, each dragged, scaled and turned.
import { describe, expect, it } from 'vitest'
import type { Keyed } from '@ovs/project/keys'
import { aboutOf, carriedBy, carriedTo, cornersOf, cornersOfAll, extentOf, goneWith, guidesOf, guidesOfAll, isIn, moveAll, moveTo, nudged, placePatch, roundAll, scaleAll, scaleTo, seenBox, stagePlace, turnAll, turnTo, type Grab, type Lie, type Place, type Pt } from '../src/preview/hands'

const W = 1920
const H = 1080
const P: Place = { x: 0, y: 0, scale: 1, scaleX: 1, scaleY: 1, rotation: 0, anchorX: 0, anchorY: 0 }
const NO_CROP = { cropLeft: 0, cropRight: 0, cropTop: 0, cropBottom: 0 }
type Row = [name: string, place: Partial<Place>, size: { w: number; h: number }, crop: Partial<typeof NO_CROP>]
const near = (got: Pt[], want: [number, number][], digits = 3) =>
  want.forEach(([x, y], i) => {
    expect(got[i]!.x).toBeCloseTo(x, digits)
    expect(got[i]!.y).toBeCloseTo(y, digits)
  })
const mid = (p: Pt[]): Pt => ({ x: (p[0]!.x + p[2]!.x) / 2, y: (p[0]!.y + p[2]!.y) / 2 })

/** A clip in hand: `place` is what is seen, `c` how far the picture goes for one of its own pixels. */
const grab = (place: Partial<Place>, size = { w: W, h: H }, crop: Partial<typeof NO_CROP> = {}, more: Partial<Grab> = {}): Grab => {
  const p = { ...P, ...place }
  const c = more.c ?? 1
  return { place: p, box: seenBox(size, { ...NO_CROP, ...crop }), base: { x: p.x / c, y: p.y / c, scale: p.scale / c, rotation: p.rotation }, c, about: 'middle', W, H, ...more }
}
const shownAt = (g: Grab, to: Lie) => cornersOf(carriedTo(g.place, g.base, to, g.c), g.box)

describe('the box of what is seen', () => {
  it.each<[...Row, [number, number][]]>([
    ['a clip that fills the frame', {}, { w: 1920, h: 1080 }, {}, [[-960, -540], [960, -540], [960, 540], [-960, 540]]],
    // 1080 x 1920 upright in a 16:9 frame: 607.5 wide, bars at both sides.
    ['an upright clip between bars', {}, { w: 607.5, h: 1080 }, {}, [[-303.75, -540], [303.75, -540], [303.75, 540], [-303.75, 540]]],
    ['a crop is not part of it', {}, { w: 1920, h: 1080 }, { cropLeft: 0.25, cropBottom: 0.5 }, [[-480, -540], [960, -540], [960, 0], [-480, 0]]],
    ['a crop of a turned clip turns with it', { rotation: 90 }, { w: 1000, h: 500 }, { cropLeft: 0.5 }, [[250, 0], [250, 500], [-250, 500], [-250, 0]]],
    ['a scaled and moved one', { x: 100, y: -50, scale: 0.5 }, { w: 1920, h: 1080 }, {}, [[-380, -320], [580, -320], [580, 220], [-380, 220]]],
    ['about an anchor', { anchorX: 100, scale: 2 }, { w: 200, h: 100 }, {}, [[-300, -100], [100, -100], [100, 100], [-300, 100]]],
    ['a crop with nothing left shows the whole picture', {}, { w: 200, h: 100 }, { cropLeft: 0.6, cropRight: 0.6 }, [[-100, -50], [100, -50], [100, 50], [-100, 50]]],
  ])('%s', (_name, place, size, crop, want) => {
    const g = grab(place, size, crop)
    near(cornersOf(g.place, g.box), want)
  })

  it('a title is as large as its words, less what is cropped off', () => {
    const words = [{ x: 200, y: 800, w: 600, h: 100 }, { x: 200, y: 910, w: 300, h: 40 }]
    near(cornersOf(P, seenBox({ w: W, h: H }, NO_CROP, words)), [[-760, 260], [-160, 260], [-160, 410], [-760, 410]])
    expect(seenBox({ w: W, h: H }, { ...NO_CROP, cropLeft: 0.25 }, words).l).toBe(-480)
    // Nothing of it on the frame yet: the whole page.
    expect(seenBox({ w: W, h: H }, NO_CROP, [])).toEqual({ l: -960, t: -540, r: 960, b: 540 })
  })

  it('a place is in it or not, turned or not', () => {
    const g = grab({ rotation: 45 }, { w: 200, h: 200 })
    expect(isIn(g.place, g.box, { x: 0, y: 130 })).toBe(true)
    expect(isIn(g.place, g.box, { x: 95, y: 95 })).toBe(false)
  })

  it('a transition that slides the picture takes the box along', () => {
    // The anchor's place, 110, goes to 2 x 110 + 960.
    expect(stagePlace({ ...P, x: 10, anchorX: 100, scale: 0.5 }, { x: 960, y: 0, s: 2 })).toMatchObject({ x: 1080, y: 0, scale: 1 })
  })
})

const AT = { x: 0, y: 0 }

describe('moving', () => {
  it('goes with the pointer, in whole pixels', () => {
    expect(moveTo(grab({ scale: 0.4 }), AT, { x: 40.3, y: -70.6 }, { within: 0 })).toEqual({ x: 40, y: -71, scale: 0.4, rotation: 0 })
  })
  it('Shift keeps it on the axis it goes along most, the other one as it was', () => {
    const g = grab({ x: 3.25, y: 7.5, scale: 0.4 })
    expect(moveTo(g, AT, { x: 40, y: 15 }, { within: 0, axis: true })).toMatchObject({ x: 43, y: 7.5 })
    expect(moveTo(g, AT, { x: 14, y: 15 }, { within: 0, axis: true })).toMatchObject({ x: 3.25, y: 23 })
  })
  it('an effect or an adjustment clip that enlarges the picture: the clip goes less far than the pointer', () => {
    expect(moveTo(grab({ scale: 0.4 }, undefined, {}, { c: 2 }), AT, { x: 40, y: 0 }, { within: 0 })).toMatchObject({ x: 20, y: 0 })
  })
  it.each<[string, Partial<Place>, Partial<typeof NO_CROP>, Pt, Pt]>([
    ['its middle to the middle', { scale: 0.4 }, {}, { x: 6, y: 200 }, { x: 0, y: 200 }],
    // 768 x 432 on the frame: its left edge to the frame's.
    ['an edge to the edge of the frame', { scale: 0.4 }, {}, { x: -572, y: 100 }, { x: -576, y: 100 }],
    ['an edge to the title-safe area', { scale: 0.4 }, {}, { x: 100, y: 275 }, { x: 100, y: 270 }],
    ['the edge that shows, not the one cropped off', { scale: 0.4 }, { cropLeft: 0.5 }, { x: -965, y: 100 }, { x: -960, y: 100 }],
    // Turned by 90° it is 432 wide and 768 high.
    ['the edges of a turned one', { scale: 0.4, rotation: 90 }, {}, { x: -740, y: 60 }, { x: -744, y: 60 }],
  ])('catches %s', (_n, place, crop, to, want) => {
    const got = moveTo(grab(place, undefined, crop), AT, to, { within: 8 })
    near([got], [[want.x, want.y]], 2)
  })
  it('says what it caught, for the guides; nothing is caught with snapping off', () => {
    const g = grab({ scale: 0.4 })
    expect(guidesOf(g, moveTo(g, AT, { x: -572, y: 3 }, { within: 8 }))).toEqual({ x: [-960], y: [0] })
    expect(moveTo(g, AT, { x: -572, y: 3 }, { within: 0 })).toMatchObject({ x: -572, y: 3 })
  })
})

describe('scaling', () => {
  it.each<Row>([
    ['a plain clip', { scale: 0.5 }, { w: 1920, h: 1080 }, {}],
    ['a cropped one', { scale: 0.5, x: 200 }, { w: 1920, h: 1080 }, { cropLeft: 0.4, cropTop: 0.2 }],
    ['a turned one', { scale: 0.5, rotation: 30, y: 60 }, { w: 1920, h: 1080 }, { cropRight: 0.3 }],
    ['an upright one between bars', { scale: 0.8, rotation: -100 }, { w: 607.5, h: 1080 }, {}],
    ['one that is wider than it was filmed', { scale: 0.5, scaleX: 1.5, rotation: 20 }, { w: 1920, h: 1080 }, {}],
  ])('%s: the corner stays under the pointer and the middle where it is', (_n, place, size, crop) => {
    const g = grab(place, size, crop)
    const before = cornersOf(g.place, g.box)
    const m = mid(before)
    const pointer = { x: m.x + 1.4 * (before[2]!.x - m.x), y: m.y + 1.4 * (before[2]!.y - m.y) }
    const to = scaleTo(g, before[2]!, pointer, { within: 0 })
    expect(to.scale).toBeCloseTo(g.base.scale * 1.4, 3)
    const after = shownAt(g, to)
    near([after[2]!], [[pointer.x, pointer.y]], 0)
    near([mid(after)], [[m.x, m.y]], 1)
  })
  it('a plain clip changes nothing but its scale', () => {
    expect(scaleTo(grab({ scale: 0.5, x: 12.34 }), { x: 492.34, y: 270 }, { x: 700, y: 400 }, { within: 0 })).toMatchObject({ x: 12.34, y: 0, rotation: 0 })
  })
  it('about the anchor, when that is what stays', () => {
    const g = grab({ scale: 0.5, anchorX: 200 }, undefined, {}, { about: 'anchor' })
    expect(scaleTo(g, { x: 580, y: 270 }, { x: 780, y: 270 }, { within: 0 })).toMatchObject({ x: 0, y: 0 })
  })
  it('never goes through itself to the other side', () => {
    expect(scaleTo(grab({ scale: 0.5 }), { x: 480, y: 270 }, { x: -900, y: -500 }, { within: 0 }).scale).toBe(0.01)
  })
  it('its edges catch the frame', () => {
    const g = grab({ scale: 0.5 })
    const to = scaleTo(g, { x: 480, y: 270 }, { x: 955, y: 537 }, { within: 8 })
    expect(to.scale).toBe(1)
    expect(guidesOf(g, to, false)).toEqual({ x: [-960, 960], y: [-540, 540] })
  })
})

describe('turning', () => {
  const g = grab({ scale: 0.5, x: 100 })
  const at = (deg: number) => ({ x: 100 + 400 * Math.cos((deg * Math.PI) / 180), y: 400 * Math.sin((deg * Math.PI) / 180) })
  it('goes with the pointer around the middle, and on past half a turn', () => {
    expect(turnTo(g, at(-90), at(-50), 0, { within: 0 }).rotation).toBeCloseTo(40, 3)
    expect(turnTo(g, at(-90), at(100), 170, { within: 0 }).rotation).toBeCloseTo(190, 3)
    expect(turnTo(g, at(-90), at(-50), 380, { within: 0 }).rotation).toBeCloseTo(400, 3)
  })
  it('Shift: steps of 15°; else upright and lying catch by themselves', () => {
    expect(turnTo(g, at(-90), at(-50), 0, { within: 0, steps: true }).rotation).toBe(45)
    expect(turnTo(g, at(-90), at(1.5), 80, { within: 8 }).rotation).toBe(90)
    expect(turnTo(g, at(-90), at(1.5), 80, { within: 0 }).rotation).toBeCloseTo(91.5, 3)
  })
  it('a cropped clip turns about the middle of what is seen', () => {
    const c = grab({ scale: 0.5 }, undefined, { cropLeft: 0.5 })
    const m = mid(cornersOf(c.place, c.box))
    const to = turnTo(c, { x: m.x, y: -400 }, { x: m.x + 400, y: 0 }, 0, { within: 0 })
    expect(to.rotation).toBeCloseTo(90, 3)
    near([mid(shownAt(c, to))], [[m.x, m.y]], 1)
  })
})

describe('several at once', () => {
  // One at the upper left, one turned and cropped at the right, and one that an adjustment clip shows twice as large.
  const three = [
    grab({ x: -500, y: -200, scale: 0.4 }),
    grab({ x: 400, y: 100, scale: 0.3, rotation: 30 }, { w: 607.5, h: 1080 }, { cropLeft: 0.2 }),
    grab({ x: -100, y: 220, scale: 0.4 }, { w: 1080, h: 1080 }, {}, { c: 2 }),
  ]
  const all = three.flatMap((g) => cornersOf(g.place, g.box))
  it('one upright box lies round what is seen of all of them', () => {
    expect(roundAll(three)).toEqual(extentOf(all))
    near(cornersOfAll(three), [[roundAll(three).l, roundAll(three).t]])
  })
  it('moved, each goes as far on the frame as the pointer, the one that is shown larger by half as many of its pixels', () => {
    const c = moveAll(three, { x: 0, y: 0 }, { x: 60.3, y: -40 }, { within: 0 })
    expect(three.map((g) => goneWith(g, c)).map((to, i) => [to.x - three[i]!.base.x, to.y - three[i]!.base.y])).toEqual([[60, -40], [60, -40], [30, -20]])
    expect(moveAll(three, { x: 0, y: 0 }, { x: 60, y: -40 }, { within: 0, axis: true }).by).toEqual({ x: 60, y: 0 })
  })
  it('a move changes nothing but the place', () => {
    const c = moveAll(three, { x: 0, y: 0 }, { x: 7, y: 0 }, { within: 0 })
    for (const g of three) expect(goneWith(g, c)).toMatchObject({ y: g.base.y, scale: g.base.scale, rotation: g.base.rotation })
  })
  it('scaled and turned, every corner goes where the whole takes it', () => {
    const e = roundAll(three)
    const m = { x: (e.l + e.r) / 2, y: (e.t + e.b) / 2 }
    const far = (k: number) => ({ x: m.x + k * (e.r - m.x), y: m.y + k * (e.b - m.y) })
    const grown = scaleAll(three, far(1), far(1.3), { within: 0 })
    expect(grown.k).toBeCloseTo(1.3, 6)
    const round = turnAll(three, { x: m.x, y: m.y - 100 }, { x: m.x + 100, y: m.y }, 0, { within: 0 })
    expect(round.deg).toBe(90)
    for (const c of [grown, round, turnAll(three, far(1), { x: m.x + 13, y: m.y + 300 }, 0, { within: 0 })])
      for (const g of three) near(shownAt(g, goneWith(g, c)), cornersOf(g.place, g.box).map((p) => [carriedBy(c, p).x, carriedBy(c, p).y] as [number, number]), 0)
  })
  it('the box catches the frame as one', () => {
    const e = roundAll(three)
    const c = moveAll(three, { x: 0, y: 0 }, { x: -960 - e.l + 5, y: 0 }, { within: 8 })
    expect(e.l + c.by.x).toBeCloseTo(-960, 1)
    expect(guidesOfAll(three, c).x).toEqual([-960])
  })
  it('turns past half a turn, in steps with Shift, and quarter turns catch', () => {
    const e = roundAll(three)
    const m = { x: (e.l + e.r) / 2, y: (e.t + e.b) / 2 }
    const to = (deg: number): Pt => ({ x: m.x + 200 * Math.cos((deg * Math.PI) / 180), y: m.y + 200 * Math.sin((deg * Math.PI) / 180) })
    expect(turnAll(three, to(0), to(-170), 175, { within: 0 }).deg).toBe(190)
    expect(turnAll(three, to(0), to(50), 0, { within: 0, steps: true }).deg).toBe(45)
    expect(turnAll(three, to(0), to(91.5), 0, { within: 8 }).deg).toBe(90)
  })
  it('never smaller than the smallest of them can be: the picture stays one', () => {
    // The third says 0.2 itself; the adjustment clip shows it twice as large.
    const e = roundAll(three)
    const c = scaleAll(three, { x: e.r, y: e.b }, { x: -5000, y: -5000 }, { within: 0 })
    expect(c.k).toBeCloseTo(0.01 / 0.2, 6)
  })
})

describe('what is written', () => {
  const keyed = (...v: [number, number][]): Keyed => ({ keys: v.map(([f, v]) => ({ f, v })) }) as Keyed
  const keysOf = (v: Keyed | undefined) => (v as { keys: { f: number; v: number }[] }).keys.map((k) => [k.f, k.v])
  const lie = (o: Partial<Lie>): Lie => ({ x: 0, y: 0, scale: 1, rotation: 0, ...o })
  it('plain numbers stay plain, and only what changed is written', () => {
    expect(placePatch({ x: 0, y: 0, scale: 1, rotation: 0 }, 10, lie({}), lie({ x: 20 }))).toEqual({ x: 20 })
    expect(placePatch({ x: 0, y: 0, scale: 1, rotation: 0 }, 10, lie({}), lie({}))).toBeNull()
  })
  it('with animation on it sets a key at the playhead; a move keys both sides of the place', () => {
    const patch = placePatch({ x: keyed([0, 0], [100, 50]), y: keyed([0, 0], [100, 0]), scale: 1, rotation: 0 }, 50, lie({ x: 25 }), lie({ x: 80 }))!
    expect(keysOf(patch.x)).toEqual([[0, 0], [50, 80], [100, 50]])
    expect(keysOf(patch.y).map((k) => k[0])).toEqual([0, 50, 100])
  })
  it('scales about the middle unless an anchor is set, or keys on only some numbers would move other moments', () => {
    expect(aboutOf({ x: 0, y: 0, scale: 1 }, 'scale')).toBe('middle')
    expect(aboutOf({ x: 0, y: 0, scale: 1, anchorX: 40 }, 'scale')).toBe('anchor')
    expect(aboutOf({ x: 0, y: 0, scale: keyed([0, 1]) }, 'scale')).toBe('anchor')
    expect(aboutOf({ x: keyed([0, 0]), y: keyed([0, 0]), scale: keyed([0, 1]) }, 'scale')).toBe('middle')
  })
  it('an arrow key goes a pixel, ten with Shift', () => {
    expect(nudged(lie({ x: 4.5 }), 'ArrowRight', false)).toMatchObject({ x: 5.5, y: 0 })
    expect(nudged(lie({}), 'ArrowUp', true)).toMatchObject({ x: 0, y: -10 })
    expect(nudged(lie({}), 'Enter', true)).toBeNull()
  })
})

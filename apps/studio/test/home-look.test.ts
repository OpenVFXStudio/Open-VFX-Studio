// The numbers of the home screen: how a name fills its room, how a picture hangs behind it, how many cards fit.
import { existsSync, readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { describe, expect, it, vi } from 'vitest'
import { GLYPHS, inBlocks, layout, reach } from '../src/home/glyphs'
import { MESSAGES } from '../src/i18n/prefs'
import { hang } from '../src/home/hang'
import { lightOf, mood } from '../src/home/mood'
import { beatOf, Pace, untilCover } from '../src/home/pace'
import { letters } from '../src/i18n/format'
import { nameFont, setName, TALL } from '../src/home/name'
import { awaitOpening, begin, firstPose, held, hold, nextPicture, onBegin, stands } from '../src/home/opening'
import { nameAt, placesIn } from '../src/home/place'
import { cardsThatFit } from '../src/home/shelf'
import { Swing, weigh } from '../src/home/stage/swing'

const measure = (t: string) => letters(t).reduce((n, l) => n + (/[ -~]/.test(l) ? 0.55 : 0.95), 0)
const room = { width: 800, height: 300 }

describe('a name on the wall', () => {
  it('stands on one line where its letters are large', () => {
    const n = setName('밤의 항해', room, 90, measure)
    expect(n.lines.map((l) => l.text)).toEqual(['밤의 항해'])
    expect(n.width).toBeCloseTo(800, 0)
  })
  it('takes two or three lines of one width when one would be small, inside its room', () => {
    const n = setName('우리 가족 제주도 여름 휴가 브이로그 최종 수정본', room, 90, measure)
    expect(n.lines.length).toBeGreaterThan(1)
    expect(new Set(n.lines.map((l) => Math.round(l.width))).size).toBe(1)
    expect(n.width).toBeLessThanOrEqual(800.5)
    expect(n.height).toBeLessThanOrEqual(300.5)
    // From the top down, none over another.
    n.lines.slice(1).forEach((l, i) => expect(n.lines[i]!.y - l.y).toBeGreaterThan(((n.lines[i]!.size + l.size) * TALL) / 2))
  })
  it('breaks what is written without spaces between its letters, never before a small kana', () => {
    const n = setName('ずっと夢を見て安心してた夏のちょっとした記録', { width: 500, height: 300 }, 90, measure)
    expect(n.lines.length).toBeGreaterThan(1)
    for (const l of n.lines) expect(l.text).not.toMatch(/^[っゃゅょー]/)
    expect(n.lines.map((l) => l.text).join('')).toBe('ずっと夢を見て安心してた夏のちょっとした記録')
  })
  it('cuts a word no line can bear, and ends a name without end with “…”', () => {
    expect(setName('Donaudampfschifffahrtsgesellschaft', room, 90, measure).lines.length).toBeGreaterThan(1)
    const long = setName('x '.repeat(200), room, 90, measure)
    expect(long.lines.at(-1)!.text.endsWith('…')).toBe(true)
  })
  it('is set in our own capitals only when all of it is in them', () => {
    expect(inBlocks('Night voyage 2')).toBe(true)
    for (const name of ['밤의 항해', 'Привет', 'Łódź', 'a/b', '']) expect(inBlocks(name), name).toBe(false)
    // Capitals are as high as their size: two lines may stand closer.
    const n = setName('CHANNEL INTRO', { width: 300, height: 300 }, 900, (x) => layout(x).width, 1)
    expect(n.lines).toHaveLength(2)
    expect(n.height).toBeLessThanOrEqual(300.5)
  })
  it('has the letters with marks of the languages OVS speaks, its own words first', () => {
    for (const l of ['en', 'de', 'fr', 'es', 'pt-BR'] as const) expect(inBlocks(MESSAGES[l].home.next), l).toBe(true)
    for (const name of ['Straßenfest in Köln', 'L’été à Saint-Malo', 'Cœur, où ça?', '¿Qué hacemos, señor?', '¡Olé!', 'São João, avô e avó', 'E\u0301te\u0301']) expect(inBlocks(name), name).toBe(true)
  })
  it('a capital with a mark is as high as every other, and its mark stands over it', () => {
    const ys = (c: string, from: number, to?: number) => GLYPHS[c]!.parts.slice(from, to).flatMap((p) => p.outer.map((q) => q[1]))
    for (const c of 'ÄÖÜÀÂÁÃÅÉÈÊËÍÌÎÏÓÒÔÕÚÙÛÑŸÝ') {
      const plain = GLYPHS[c.normalize('NFD')[0]!]!
      expect(GLYPHS[c]!.parts.slice(0, plain.parts.length), c).toEqual(plain.parts)
      expect(GLYPHS[c]!.width, c).toBe(plain.width)
      expect(Math.min(...ys(c, plain.parts.length)), c).toBeGreaterThan(1.02)
      expect(Math.max(...ys(c, plain.parts.length)), c).toBeLessThan(1.24)
    }
    expect(layout('VIDÉO').width).toBeCloseTo(layout('VIDEO').width)
  })
  it('makes room for marks: over the first line inside the room, and between two lines', () => {
    const wide = (x: string) => layout(x).width
    const set = (t: string) => setName(t, { width: 300, height: 220 }, 900, wide, 1, reach)
    for (const t of ['Expedição à Amazônia', 'Été à Paris', 'Notre été']) {
      const n = set(t)
      expect(n.lines.length, t).toBeGreaterThan(1)
      expect(n.height, t).toBeLessThanOrEqual(220.5)
      const ends = n.lines.map((l) => ({ up: l.y + l.size * (0.5 + reach(l.text).up), down: l.y - l.size * (0.5 + reach(l.text).down) }))
      expect(ends[0]!.up, t).toBeLessThanOrEqual(n.height / 2 + 0.01)
      ends.slice(1).forEach((l, i) => expect(l.up, t).toBeLessThan(ends[i]!.down))
    }
    // A name without marks stands as it always did.
    expect(set('Channel intro')).toEqual(setName('Channel intro', { width: 300, height: 220 }, 900, wide, 1))
  })
  it('is there for no name too', () => {
    expect(setName('  ', room, 90, measure).lines).toHaveLength(1)
  })
  it('asks for the letters of its language first', () => {
    expect(nameFont('ja').indexOf('Yu Gothic UI')).toBeLessThan(nameFont('ja').indexOf('Malgun Gothic'))
    expect(nameFont('de')).toContain('Segoe UI')
  })
})

const picture = (f: (x: number, y: number) => number) => {
  const px = new Uint8ClampedArray(128 * 72 * 4)
  for (let y = 0; y < 72; y++) for (let x = 0; x < 128; x++) px.fill(f(x, y), (y * 128 + x) * 4, (y * 128 + x) * 4 + 3)
  return hang(px, 128, 72)
}
describe('a picture behind the name', () => {
  it('a dark one hangs as it is, a white one is dimmed so far that cream letters read', () => {
    expect(picture(() => 40)).toMatchObject({ dim: 1, soft: 0 })
    const white = picture(() => 255)
    expect(white.dim).toBeLessThan(0.6)
    // Cream (about 0.8 linear) over what is left of it: at least 3:1.
    expect((0.8 + 0.05) / (white.dim ** 2.2 + 0.05)).toBeGreaterThan(2.9)
  })
  it('one full of writing goes a little out of focus', () => {
    expect(picture((x, y) => ((x >> 1) + y) % 2 ? 230 : 40).soft).toBeGreaterThan(0.004)
  })
})

describe('the row of projects', () => {
  it('takes as many as fit whole, with room for “Show all” when there are more', () => {
    const wide = Array(8).fill(16 / 9)
    const one = 85 * (16 / 9)
    expect(cardsThatFit(wide.slice(0, 3), 3 * one + 2 * 16, 85, 16, 120)).toBe(3)
    expect(cardsThatFit(wide, 4 * one + 3 * 16, 85, 16, 120)).toBe(3)
    expect(cardsThatFit(wide, 0, 85, 16, 120)).toBe(1)
    expect(cardsThatFit([], 500, 85, 16, 120)).toBe(0)
  })
})

describe('the light of a picture', () => {
  const flat = (r: number, g: number, b: number) => mood(Array.from({ length: 64 }, () => [r, g, b, 255]).flat())
  it('takes the picture’s strongest colour', () => {
    expect(flat(220, 60, 30).h).toBeLessThan(60)
    const sea = flat(20, 60, 200)
    expect(sea.h).toBeGreaterThan(230)
    expect(sea.h).toBeLessThan(290)
    // A blue room is lit blue, a dark one less than a light one.
    const [r, , b] = lightOf(sea, 0.05).key
    expect(b).toBeGreaterThan(r)
    expect(lightOf(flat(20, 20, 20), 0.01).key[1]).toBeLessThan(lightOf(flat(230, 230, 230), 0.8).key[1])
  })
  it('a grey one stays grey, and the film behind the name is fainter on a bright one', () => {
    const [r, g, b] = lightOf(flat(128, 128, 128), 0.2).key
    expect(Math.abs(r - g) + Math.abs(g - b)).toBeLessThan(0.05)
    expect(lightOf(flat(240, 240, 240), 0.8).faint).toBeLessThan(lightOf(flat(20, 20, 20), 0.01).faint)
  })
})

describe('whether it draws fast enough', () => {
  const told = (p: Pace, ms: number, n = 40) => Array.from({ length: n }, () => p.frame(ms)).filter(Boolean)
  it('plainer pixels first, then the still page', () => {
    const p = new Pace(1000 / 60)
    expect(told(p, 17, 400)).toEqual([])
    expect(told(p, 40)).toEqual(['calm'])
    expect(told(p, 17)).toEqual([])
    expect(told(p, 40)).toEqual(['stop'])
  })
  it('a screen of 30 pictures a second is not slow, and neither is a pause', () => {
    const beat = beatOf([33.3, 33.4, 50, 33.3, 33.2, 80, 33.3, 33.3])
    expect(beat).toBeCloseTo(33.3, 0)
    expect(told(new Pace(beat), 33.4, 200)).toEqual([])
    expect(told(new Pace(beat), 60)).toEqual(['calm'])
    expect(told(new Pace(1000 / 60), 900, 200)).toEqual([])
    expect(beatOf([16.7, 16.6, 34, 16.7, 16.7])).toBeCloseTo(16.7, 0)
    expect(beatOf([33])).toBeCloseTo(16.7, 0)
  })
})

describe('where things stand on the wall', () => {
  it('the film never reaches the title bar, Continue or the page’s sides, in any window', () => {
    for (const first of [false, true])
      for (const [width, height, foot] of [[1024, 640, 440], [1600, 1000, 710], [2560, 1440, 1050], [1100, 1400, 1100], [2400, 700, 470]] as const) {
        const { loop, middle, name } = placesIn({ width, height, top: 38, foot }, first)
        const half = loop.B + loop.W / 2
        const at = `${width}x${height} ${first}`
        expect(middle - half, at).toBeGreaterThanOrEqual(38 - 1)
        expect(middle + half, at).toBeLessThanOrEqual(foot + 1)
        expect(loop.A + loop.W / 2, at).toBeLessThanOrEqual(width / 2)
        const high = name.height
        expect(nameAt({ width, height, top: 38, foot }, first, high) - high / 2, at).toBeGreaterThanOrEqual(38 - 1)
      }
  })
})

describe('the block the name hangs over', () => {
  it('never moves in a transition: the name’s room is measured from it at once (reduced motion gives everything else 1 ms)', () => {
    let dir = process.cwd()
    while (!existsSync(join(dir, 'apps/studio/src/styles.css')) && dirname(dir) !== dir) dir = dirname(dir)
    const css = readFileSync(join(dir, 'apps/studio/src/styles/home.css'), 'utf8')
    expect(/\n\.home-star \{([^}]*)\}/.exec(css.replaceAll('\r', ''))![1]).toMatch(/transition-property: none/)
  })
})

describe('the first picture, for the opening of the program', () => {
  const at = { width: 1600, height: 1000, top: 38, foot: 710 }
  it('is the green, the closed loop round the name, and the letters, in px from the page’s middle', () => {
    for (const first of [true, false]) {
      const { wall, film, letters } = firstPose(at, first, 'ko', first ? 'OPEN VFX STUDIO' : '밤의 항해')
      expect(wall.green.map((v) => Math.round(v * 255))).toEqual([11, 207, 125])
      const here = (k: number) => film.at((k / 12) * Math.PI * 2)
      here(0).at.forEach((v, i) => expect(v).toBeCloseTo(here(12).at[i]!, 3))
      for (let k = 0; k < 12; k++) {
        expect(Math.abs(here(k).at[0]) + film.width / 2).toBeLessThanOrEqual(800)
        expect(Math.abs(here(k).at[1]) + film.width / 2).toBeLessThanOrEqual(500)
        expect(Math.hypot(...here(k).across)).toBeCloseTo(1, 3)
        // All of it hangs before the wall.
        expect(here(k).at[2]).toBeGreaterThan(wall.z)
      }
      expect(letters.block).toBe(first)
      expect(letters.y).toBeCloseTo(500 - letters.middle)
    }
  })
  it('stands still until the opening says so', () => {
    let began = 0
    onBegin(() => began++)
    hold()
    expect(held()).toBe(true)
    begin()
    begin()
    expect([held(), began]).toEqual([false, 1])
  })
  it('draws while nobody sees the window: Windows gives a hidden one no pictures', async () => {
    vi.stubGlobal('requestAnimationFrame', () => 1)
    vi.stubGlobal('cancelAnimationFrame', () => undefined)
    const drawn = vi.fn()
    nextPicture(drawn)
    await new Promise((r) => setTimeout(r, 60))
    expect(drawn, 'seen: only with the screen').not.toHaveBeenCalled()
    hold()
    nextPicture(drawn)
    nextPicture(drawn)()
    await new Promise((r) => setTimeout(r, 60))
    expect(drawn, 'once, and not when called off').toHaveBeenCalledTimes(1)
    begin()
    vi.unstubAllGlobals()
  })
  it('waits for the program’s opening and says once that its first picture stands; not of a home screen a project replaces', async () => {
    const said = vi.fn()
    let seen = () => {}
    const shell = { project: true, stands: said, onSeen: (then: () => void) => void (seen = then) }
    vi.stubGlobal('ovsDesktop', { opening: null })
    awaitOpening()
    expect(held()).toBe(false)
    vi.stubGlobal('ovsDesktop', { opening: shell })
    vi.stubGlobal('requestAnimationFrame', (then: () => void) => setTimeout(then))
    awaitOpening()
    expect(held()).toBe(true)
    stands('home')
    await new Promise((r) => setTimeout(r, 20))
    expect(said).not.toHaveBeenCalled()
    stands('editor')
    stands('editor')
    await vi.waitFor(() => expect(said).toHaveBeenCalled())
    await new Promise((r) => setTimeout(r, 20))
    expect(said).toHaveBeenCalledTimes(1)
    seen()
    expect(held()).toBe(false)
    vi.unstubAllGlobals()
  })
})

describe('the letters’ springs', () => {
  const word = () => {
    const s = new Swing()
    s.all = [...'STUDIO'].map((c, i) => ({ x: i * 1.6 - 4, y: 0, w: 1.4, h: 2.4, row: 0, order: i, heavy: weigh(c), q: [0, 0, 0, 0, 0, 0], v: [0, 0, 0, 0, 0, 0], quiet: 0 }))
    return s
  }
  const run = (s: Swing, seconds: number, hand: Parameters<Swing['step']>[1]) => {
    for (let i = 0; i < seconds * 60; i++) s.step(1 / 60, hand)
  }
  it('lean away from a hand that rests on them, and then stand still', () => {
    const s = word()
    const hand = { x: 0.4, y: 0.3, vx: 0, vy: 0 }
    s.step(1 / 60, { ...hand, x: -3, vx: 8 })
    s.step(1 / 60, { ...hand, vx: 8 })
    expect(s.still).toBe(false)
    run(s, 6, hand)
    expect(s.still).toBe(true)
    expect(Math.max(...s.all.map((l) => Math.abs(l.q[1]!)))).toBeGreaterThan(0.1)
    run(s, 6, null)
    expect(s.asleep).toBe(true)
  })
})

describe('where the moving picture comes to rest', () => {
  it('is the cover, which was chosen for being a good one, not wherever the time was up', () => {
    expect(untilCover(1, 1.5, 4)).toBeCloseTo(500)
    expect(untilCover(3.5, 1, 4)).toBeCloseTo(1500)
    expect(untilCover(1.5, 1.5, 4)).toBe(0)
    // The file says nothing of its length yet: at once.
    expect(untilCover(1, 0, NaN)).toBe(0)
  })
})

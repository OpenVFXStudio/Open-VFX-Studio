// Writes conformance/plan/plan-cases.json: timeline edits planned by packages/project/src/plan.ts and applied by applyOps.
// See conformance/README.md for the format.
//
//   pnpm exec tsx scripts/gen-plan-cases.ts          (re-running must leave `git diff` empty)
//
// Determinism: ids of new things come from a counter, and Math.random throws while the cases are built.
import { mkdirSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { itemEnd, withShownRange, withSpeed, type ClipItem, type Item, type Keyed, type NewClip, type PlaceMode, type Setting, type Track } from '../packages/project/src/index.js'
import { ASSETS, TR, asset, cap, capWords, clip, commented, marked, projectOf, runPlanCase, scene, sequence, track, type PlanCall, type PlanCase } from '../packages/project/test/plan-kit.js'

const OUT = join(dirname(fileURLToPath(import.meta.url)), '..', 'conformance', 'plan')

const cases: PlanCase[] = []
/** `markers`, `comments`: the frames of the sequence's markers and review comments. */
function add(name: string, tracks: Track[], call: PlanCall, markers: number[] = [], comments: number[] = [], assets = ASSETS) {
  const input = { name, state: { project: projectOf(assets), sequences: [commented(marked(sequence(...tracks), ...markers), ...comments)] }, sequence: 'q1', call }
  cases.push({ ...input, expect: runPlanCase(structuredClone(input)) })
}
const V = (id: string, items: Item[] = [], over: Partial<Track> = {}) => track(id, 'video', items, over)
const A = (id: string, items: Item[] = [], over: Partial<Track> = {}) => track(id, 'audio', items, over)
const C = (id: string, items: Item[] = [], over: Partial<Track> = {}) => track(id, 'caption', items, over)
const LOCKED = { locked: true } as const
/** "Follow cuts" off. */
const STAYS = { ripple: false } as const
const sped = (c: Item, speed: Keyed): Item => withSpeed(c as ClipItem, speed, null)
/** A picture and its detached sound, `off` frames later. */
const pair = (n: string, start: number, end: number, off = 0) => ({
  v: clip(`v${n}`, start, end, { audio: false, link: `l${n}` }),
  a: clip(`a${n}`, start + off, end + off, { link: `l${n}` }),
})

function rippleDeletes() {
  const abc = [clip('a', 0, 10), clip('b', 10, 20), clip('c', 20, 30)]
  add('ripple delete closes the gap on every track by one amount', [V('V1', abc), V('V2', [scene('s', 25, 28, 4)]), A('A1', [clip('song', 0, 100, { asset: 'song' })]), C('C1', [cap('x', 2, 5), cap('y', 22, 24)])], { fn: 'rippleDelete', items: ['b'] })
  add('ripple delete: a locked track stays and is no obstacle', [V('V1', abc), A('A1', [clip('k', 12, 25), clip('m', 25, 30)], LOCKED), C('C1', [cap('y', 22, 24)])], { fn: 'rippleDelete', items: ['b'] })
  add('ripple delete: a named item on a locked track stays', [V('V1', abc), A('A1', [clip('k', 10, 20)], LOCKED)], { fn: 'rippleDelete', items: ['b', 'k'] })
  add('ripple delete: only locked items named', [V('V1', abc, LOCKED), C('C1', [cap('y', 22, 24)])], { fn: 'rippleDelete', items: ['b'] })
  add('ripple delete stops at an item that spans the gap', [V('V1', abc), V('V2', [clip('t', 8, 16), clip('u', 20, 25)])], { fn: 'rippleDelete', items: ['b'] })
  add('ripple delete stops at an item inside the gap', [V('V1', abc), V('V2', [clip('x', 12, 15), clip('y', 21, 24)])], { fn: 'rippleDelete', items: ['b'] })
  add('ripple delete cannot close at all', [V('V1', abc), V('V2', [clip('x', 12, 20), clip('y', 20, 24)])], { fn: 'rippleDelete', items: ['b'] })
  add('ripple delete: a gap before the item stays', [V('V1', [clip('a', 5, 10), clip('b', 15, 20), clip('c', 26, 30)])], { fn: 'rippleDelete', items: ['b'] })
  add('ripple delete: neighbours leave one gap', [V('V1', [...abc, clip('d', 30, 40)]), V('V2', [clip('t', 32, 36)])], { fn: 'rippleDelete', items: ['c', 'b'] })
  add('ripple delete: apart, each gap closes', [V('V1', [...abc, clip('d', 30, 35), clip('e', 35, 40)]), C('C1', [cap('x', 21, 25), cap('y', 36, 39)])], { fn: 'rippleDelete', items: ['b', 'd'] })
  const p = [pair('1', 0, 10, 3), pair('2', 10, 20, 3), pair('3', 20, 30, 3)]
  add('ripple delete: a drifted pair closes by the length of one half', [V('V1', p.map((x) => x.v)), A('A1', p.map((x) => x.a))], { fn: 'rippleDelete', items: ['v2', 'a2'] })
  add('ripple delete: a title over a deleted clip does not shorten the gap', [V('V1', abc), V('V2', [clip('t', 13, 17)])], { fn: 'rippleDelete', items: ['t', 'b'] })
  add('ripple delete: of two ends that close as much the earlier counts', [V('V1', [clip('a', 0, 10), clip('b', 20, 30)]), V('V2', [clip('t', 0, 8), clip('u', 9, 12)]), A('A1', [clip('s', 0, 5, { asset: 'song' }), clip('m', 13, 40, { asset: 'song' })])], { fn: 'rippleDelete', items: ['a', 't'] })
  add('ripple delete takes a Subject-on-top copy along, not a linked sound', [V('V1', [clip('a', 0, 10, { link: 'l1' }), clip('b', 10, 20)]), V('V2', [clip('top', 0, 10, { linkedTo: 'a' })]), A('A1', [clip('s', 20, 30, { link: 'l1' })])], { fn: 'rippleDelete', items: ['a'] })
  add('ripple delete with speed, reversed and a ramp', [V('V1', [sped(clip('a', 0, 40), 2), sped(clip('b', 20, 30), -0.5), sped(clip('c', 40, 80), { keys: [{ f: 0, v: 1 }, { f: 12, v: 4 }] })])], { fn: 'rippleDelete', items: ['a'] })
  add('ripple delete of nothing', [V('V1', abc)], { fn: 'rippleDelete', items: ['gone'] })
  add('ripple delete: markers after the gap follow, those inside go to its start', [V('V1', abc)], { fn: 'rippleDelete', items: ['b'] }, [0, 9, 10, 13, 19, 20, 25, 500])
  add('ripple delete: markers follow as far as the items do', [V('V1', abc), V('V2', [clip('t', 8, 16), clip('u', 20, 25)])], { fn: 'rippleDelete', items: ['b'] }, [12, 16, 18, 20, 25])
  add('ripple delete: markers stay when nothing can close', [V('V1', abc), V('V2', [clip('x', 12, 20), clip('y', 20, 24)])], { fn: 'rippleDelete', items: ['b'] }, [12, 20, 25])
  add('ripple delete: markers over several gaps', [V('V1', [...abc, clip('d', 30, 35), clip('e', 35, 40)])], { fn: 'rippleDelete', items: ['b', 'd'] }, [5, 15, 25, 32, 35, 38])
  add('ripple delete: markers follow past a locked track and after the last item', [V('V1', abc), A('A1', [clip('k', 30, 40)], LOCKED)], { fn: 'rippleDelete', items: ['c'] }, [25, 30, 40])
  add('ripple delete: markers stay when only locked items are named', [V('V1', abc, LOCKED)], { fn: 'rippleDelete', items: ['b'] }, [15, 25])
  add('ripple delete: comments follow as markers do, resolved or not', [V('V1', abc)], { fn: 'rippleDelete', items: ['b'] }, [13, 20], [0, 10, 13, 19, 20, 25, 500])
  add('ripple delete: comments follow as far as the items do', [V('V1', abc), V('V2', [clip('t', 8, 16), clip('u', 20, 25)])], { fn: 'rippleDelete', items: ['b'] }, [], [12, 16, 18, 20, 25])
  add('ripple delete: comments over several gaps', [V('V1', [...abc, clip('d', 30, 35), clip('e', 35, 40)])], { fn: 'rippleDelete', items: ['b', 'd'] }, [], [5, 15, 25, 32, 35, 38])
}

function closeGaps() {
  const tracks = () => [V('V1', [clip('a', 5, 10), clip('b', 20, 30)]), V('V2', [scene('s', 25, 28, 4)]), A('A1', [clip('k', 22, 40)], LOCKED), C('C1', [cap('x', 6, 9), cap('y', 20, 24)])]
  const close = (track: string, at: number): PlanCall => ({ fn: 'closeGap', track, at })
  add('close gap: what follows moves on every track by one amount', tracks(), close('V1', 15), [4, 12, 20, 500], [15, 25])
  add('close gap: its first frame counts', tracks(), close('V1', 10))
  add('close gap: its last frame counts', tracks(), close('V1', 19))
  add('close gap at the start of a track, as far as the others have room', tracks(), close('V1', 0), [2, 5], [2, 5])
  add('close gap at the start of the timeline', [V('V1', [clip('a', 5, 10)]), C('C1', [cap('x', 6, 12)])], close('V1', 3), [2, 5])
  add('close gap: no gap where an item is', tracks(), close('V1', 7), [12])
  add('close gap: no gap after the last item', tracks(), close('V1', 30), [40])
  add('close gap: neighbours have none between them', [V('V1', [clip('a', 0, 10), clip('b', 10, 20)])], close('V1', 10))
  add('close gap stops at an item on another track', [V('V1', [clip('a', 0, 10), clip('b', 20, 30)]), V('V2', [clip('t', 5, 17), clip('u', 20, 25)])], close('V1', 12), [11, 18, 20], [18, 25])
  add('close gap cannot close at all', [V('V1', [clip('a', 0, 10), clip('b', 20, 30)]), V('V2', [clip('x', 5, 20), clip('y', 20, 24)])], close('V1', 12), [15, 25])
  add('close gap of a locked track', tracks(), close('A1', 3))
  add('close gap of a track that is not there', tracks(), close('V9', 3))
}

function insertGaps() {
  const tracks = () => [V('V1', [clip('a', 0, 10), sped(clip('b', 10, 30), 2)]), V('V2', [scene('s', 5, 15, 3), clip('t', 15, 18)]), A('A1', [clip('k', 12, 20)], LOCKED), C('C1', [cap('x', 9, 10), cap('y', 10, 12)])]
  add('insert gap: what starts there or later moves, what spans it stays', tracks(), { fn: 'insertGap', at: 10, length: 7 })
  add('insert gap at frame 0', tracks(), { fn: 'insertGap', at: 0, length: 3 })
  add('insert gap on named tracks', tracks(), { fn: 'insertGap', at: 10, length: 7, tracks: ['V1', 'C1'] })
  add('insert gap on a named locked track', tracks(), { fn: 'insertGap', at: 10, length: 7, tracks: ['A1', 'V1'] })
  add('insert gap after everything', tracks(), { fn: 'insertGap', at: 500, length: 7 })
  add('insert gap of no length', tracks(), { fn: 'insertGap', at: 0, length: 0 })
  add('insert gap: markers there or later follow', tracks(), { fn: 'insertGap', at: 10, length: 7 }, [0, 9, 10, 14, 500])
  add('insert gap: markers follow where no item does', tracks(), { fn: 'insertGap', at: 100, length: 7 }, [99, 100])
  add('insert gap on named tracks: markers stay', tracks(), { fn: 'insertGap', at: 10, length: 7, tracks: ['V1', 'C1'] }, [9, 10, 14])
  add('insert gap: comments there or later follow', tracks(), { fn: 'insertGap', at: 10, length: 7 }, [10], [9, 10, 500])
  add('insert gap on named tracks: comments stay', tracks(), { fn: 'insertGap', at: 10, length: 7, tracks: ['V1', 'C1'] }, [], [9, 10, 14])
}

/** Captions never hold a ripple up: the frames that close are cut out of them. */
function captions() {
  const abc = [clip('a', 0, 40), clip('b', 40, 80), clip('c', 80, 120)]
  const cut = (...items: string[]): PlanCall => ({ fn: 'rippleDelete', items })
  add('captions: across the start, inside, across the end and after a cut', [V('V1', abc), C('C1', [cap('u', 5, 25), cap('v', 25, 50), cap('w', 50, 60), cap('x', 60, 80), cap('y', 80, 90), cap('z', 95, 110)])], cut('b'), [25, 50, 95], [60, 80])
  add('captions: one across the whole cut, one that begins in it', [V('V1', abc), C('C1', [cap('x', 30, 100)]), C('C2', [cap('y', 60, 100), cap('z', 100, 110)])], cut('b'))
  add('captions: one that begins or ends with the cut', [V('V1', abc), C('C1', [cap('x', 10, 40), cap('y', 40, 100)]), C('C2', [cap('v', 20, 80), cap('w', 80, 90)])], cut('b'))
  add('captions: what would only flash goes, the shortest that stays, and a short one that is not cut', [V('V1', abc), C('C1', [cap('v', 30, 35), cap('w', 35, 60), cap('x', 75, 85), cap('y', 85, 88)]), C('C2', [cap('z', 34, 60)])], cut('b'))
  add('captions: cut by several gaps', [V('V1', [...abc, clip('d', 120, 130), clip('e', 130, 160)]), C('C1', [cap('x', 20, 50), cap('y', 50, 140), cap('z', 140, 150)]), C('C2', [cap('w', 60, 126)])], cut('b', 'd'), [50, 125])
  add('captions: they lose only what really closes', [V('V1', abc), V('V2', [clip('t', 35, 60), clip('u', 80, 90)]), C('C1', [cap('x', 30, 70), cap('y', 70, 110)])], cut('b'), [50, 70])
  add('captions: a locked track and one that does not follow cuts stay whole', [V('V1', abc), C('C1', [cap('x', 30, 100)], LOCKED), C('C2', [cap('y', 30, 100)], STAYS), C('C3', [cap('z', 30, 100)])], cut('b'))
  add('captions: a cut made on one takes the others', [V('V1', [clip('a', 0, 40), clip('c', 60, 120)]), C('C1', [cap('x', 10, 40), cap('y', 40, 60), cap('z', 60, 90)], STAYS), C('C2', [cap('w', 30, 70)])], cut('y'))
  add('captions: a clip and a caption deleted together', [V('V1', abc), C('C1', [cap('x', 20, 42), cap('y', 42, 84), cap('z', 84, 100)])], cut('b', 'y'))
  add('captions: a gap closed under them', [V('V1', [clip('a', 0, 40), clip('b', 80, 100)]), C('C1', [cap('x', 30, 50), cap('y', 50, 90), cap('z', 90, 100)])], { fn: 'closeGap', track: 'V1', at: 50 }, [50])
  const said = (id: string, start: number, end: number) => capWords(id, start, end, [['One', 0, 10], [' two', 12, 30], [' three', 30, 50], [' four', 55, 68]])
  add('captions: their words lose the frames that close', [V('V1', abc), C('C1', [said('x', 30, 100)]), C('C2', [said('y', 60, 130)])], cut('b'))
  add('captions: and those of several gaps', [V('V1', [clip('a', 0, 40), clip('b', 40, 50), clip('c', 50, 70), clip('d', 70, 75), clip('e', 75, 120)]), C('C1', [said('x', 30, 100)])], cut('b', 'd'))
  add('captions: a gap opened under one leaves it whole', [V('V1', abc), C('C1', [cap('x', 30, 50), cap('y', 50, 90)])], { fn: 'insertGap', at: 40, length: 9 })
}

/** Everything that holds a ripple up is named. */
function helds() {
  const abc = [clip('a', 0, 10), clip('b', 10, 20, { link: 'l1' }), clip('c', 20, 30)]
  const cut = (...items: string[]): PlanCall => ({ fn: 'rippleDelete', items })
  const over = (n: string, end: number) => [clip(`${n}1`, 0, end), clip(`${n}2`, 20, 30)]
  add('held up by several tracks, the tightest first named', [V('V1', abc), V('V2', over('p', 13)), A('A1', over('q', 17)), A('A2', over('r', 10)), A('A3', over('s', 16), STAYS), A('A4', [clip('t', 0, 30)])], cut('b'), [15, 20])
  add('held up by its own linked sound and by others', [V('V1', abc), A('A1', [clip('s', 10, 20, { link: 'l1' }), clip('t', 20, 30)]), A('A2', over('r', 14))], cut('b'))
  add('held up by its own sound over a copy', [V('V1', [clip('a', 0, 10), clip('b', 10, 20), clip('c', 20, 30)]), V('V2', [clip('top', 10, 20, { linkedTo: 'b', link: 'l1' })]), A('A1', [clip('s', 10, 18, { link: 'l1' }), clip('t', 20, 30)])], cut('b'))
  add('held up at several gaps by different tracks', [V('V1', [...abc, clip('d', 30, 40), clip('e', 40, 50)]), A('A1', [clip('r', 5, 35), clip('q', 40, 45)]), A('A2', [clip('m', 0, 12), clip('n', 20, 30)])], cut('b', 'd'))
  add('held up when a gap closes', [V('V1', [clip('a', 0, 10), clip('b', 20, 30)]), A('A1', over('q', 17)), A('A2', over('r', 15))], { fn: 'closeGap', track: 'V1', at: 15 })
}

/** Clips whose sound begins before the picture (J cuts) or after it (L cuts): a ripple keeps them together. */
function splitCuts() {
  /** V1: a, b, c; A1: their sounds, that of b from `at` (its picture: 20). */
  const talk = (at: number, more = true) => [
    V('V1', [clip('a', 0, 20, { link: 'la' }), clip('b', 20, 40, { link: 'lb', in: 200 }), ...(more ? [clip('c', 40, 50, { link: 'lc' })] : [])]),
    A('A1', [clip('as', 0, at, { link: 'la' }), clip('bs', at, 40, { link: 'lb', in: 180 + at }), ...(more ? [clip('cs', 40, 50, { link: 'lc' })] : [])]),
  ]
  const cut = (...items: string[]): PlanCall => ({ fn: 'rippleDelete', items })
  const open = (at: number, length = 7, tracks?: string[]): PlanCall => ({ fn: 'insertGap', at, length, ...(tracks ? { tracks } : {}) })
  add('J cut: the clip after a deleted pair keeps its sound, what stays open is told', talk(12), cut('a', 'as'), [5, 12, 15, 20, 45])
  add('J cut: also when nothing follows', talk(12, false), cut('a', 'as'))
  add('L cut: the clip after a deleted pair starts where that did', talk(25), cut('a', 'as'), [20, 25])
  add('L cut: also when nothing follows', talk(25, false), cut('a', 'as'))
  add('J cut: only the picture deleted, its sound holds the next pair back', talk(12), cut('a'))
  add('J cut: only the sound deleted', talk(12), cut('as'))
  add('L cut: only the sound deleted, its picture holds the next pair back', talk(25), cut('as'))
  add('J cut: a sound that begins in the gap goes along where there is room', [V('V1', [clip('a', 10, 30), clip('b', 30, 50, { link: 'l' })]), A('A1', [clip('q', 0, 4), clip('bs', 26, 50, { link: 'l' })])], cut('a'), [26, 30])
  add('J cut: close gap', [V('V1', [clip('a', 0, 10), clip('b', 30, 50, { link: 'l' })]), A('A1', [clip('q', 0, 12), clip('bs', 26, 50, { link: 'l' })])], { fn: 'closeGap', track: 'V1', at: 15 })
  add('J cut: insert gap at the picture cut', talk(12), open(20), [12, 20])
  add('L cut: insert gap at the picture cut', talk(25), open(20), [20, 25])
  add('L cut: insert gap at the sound cut leaves both', talk(25), open(25))
  add('J cut: insert gap on named tracks', talk(12), open(20, 7, ['V1', 'A1']))
  add('J cut: insert gap on the track of the picture only', talk(12), open(20, 7, ['V1']))
  add('J cut: insert gap where the sound would lie on another: it stays, out of step', [V('V1', [clip('b', 20, 40, { link: 'l' })]), A('A1', [clip('bs', 6, 10, { link: 'l' }), clip('q', 12, 19)])], open(20))
  add('the original decides for its copy', [V('V1', [clip('a', 0, 10), clip('o', 10, 40)]), V('V2', [clip('top', 20, 30, { linkedTo: 'o' }), clip('t', 40, 45)])], open(20))
  add('picture that stays open is told, also when the sound could close', [V('V1', [clip('a', 0, 10), clip('b', 10, 15), clip('c', 15, 25), clip('d', 25, 30)]), A('A1', [clip('s', 0, 25)])], cut('a', 'c', 's'))
}

/** Tracks that do not follow cuts (`ripple` false). */
function follows() {
  const abc = [clip('a', 0, 10), clip('b', 10, 20), clip('c', 20, 30)]
  const song = (end = 100) => clip('song', 0, end, { asset: 'song' })
  const cut = (...items: string[]): PlanCall => ({ fn: 'rippleDelete', items })
  const close = (track: string, at: number): PlanCall => ({ fn: 'closeGap', track, at })
  const open = (at: number, tracks?: string[]): PlanCall => ({ fn: 'insertGap', at, length: 7, ...(tracks ? { tracks } : {}) })

  // Ripple delete.
  add('follow cuts off: music over the cut holds nothing up and stays', [V('V1', abc), A('A1', [song(22), clip('next', 22, 60, { asset: 'song' })], STAYS)], cut('b'), [5, 15, 20, 40], [15, 25])
  add('follow cuts on: the same music holds the cut up', [V('V1', abc), A('A1', [song(22), clip('next', 22, 60, { asset: 'song' })])], cut('b'), [5, 15, 20, 40], [15, 25])
  add('follow cuts off: a title and a caption after the cut stay', [V('V1', abc), V('V2', [scene('s', 22, 28)], STAYS), C('C1', [cap('x', 0, 5), cap('y', 24, 30)], STAYS)], cut('b'))
  add('follow cuts off on the track the cut is made on: it takes part', [V('V1', abc, STAYS), V('V2', [clip('t', 25, 28)]), A('A1', [song()], STAYS)], cut('b'), [25])
  add('follow cuts off on one of two tracks cut: both take part', [V('V1', abc), A('A1', [clip('s', 10, 20), clip('u', 20, 24)], STAYS), A('A2', [clip('w', 21, 24)], STAYS)], cut('b', 's'))
  add('follow cuts off and locked: it stays', [V('V1', abc), A('A1', [clip('s', 20, 30)], { ...STAYS, ...LOCKED })], cut('b'))
  add('follow cuts off on every other track', [V('V1', abc), V('V2', [clip('t', 5, 15), clip('u', 20, 25)], STAYS), A('A1', [song()], STAYS)], cut('a', 'c'), [12, 35])

  // Partners on a track that does not follow.
  const p = [pair('1', 0, 10), pair('2', 10, 20), pair('3', 20, 30), pair('4', 30, 40)]
  const [pv, pa] = [p.map((x) => x.v), p.map((x) => x.a)]
  add('follow cuts off: a linked sound goes along where it is free, the rest of its track stays', [V('V1', abc.map((c, i) => (i === 2 ? p[2]!.v : c))), A('A1', [clip('w', 0, 5), p[2]!.a, clip('z', 40, 50)], STAYS)], cut('b'))
  add('follow cuts off: a linked sound with no room stays and has drifted', [V('V1', [abc[0]!, abc[1]!, p[2]!.v, p[3]!.v]), A('A1', [clip('w', 0, 12), p[2]!.a, p[3]!.a], STAYS)], cut('b'))
  add('follow cuts off: linked sounds one after the other go along together', [V('V1', [abc[0]!, abc[1]!, p[2]!.v, p[3]!.v]), A('A1', [p[2]!.a, p[3]!.a], STAYS)], cut('b'))
  add('follow cuts off: the sound of a cut left in keeps what follows it from going along', [V('V1', pv), A('A1', pa, STAYS)], cut('v2'))
  add('follow cuts off: a pair cut together closes on both', [V('V1', pv), A('A1', pa, STAYS)], cut('v2', 'a2'))
  add('follow cuts off: a Subject-on-top copy goes along with its original', [V('V1', abc), V('V2', [clip('top', 20, 30, { linkedTo: 'c' })], STAYS)], cut('b'))
  add('follow cuts off: an original goes along with its copy, and its sound with it', [V('V1', [clip('c', 20, 30, { audio: false, link: 'l1' })], STAYS), V('V2', [clip('b', 10, 20), clip('top', 20, 30, { linkedTo: 'c' })]), A('A1', [clip('s', 20, 30, { link: 'l1' })], STAYS)], cut('b'))
  add('follow cuts off: of several partners the one that starts nearest leads', [V('V1', [clip('x', 0, 10, { link: 'l1' }), clip('b', 10, 20), clip('y', 20, 30, { link: 'l1' })]), A('A1', [clip('s', 2, 9, { link: 'l1' }), clip('t', 21, 30, { link: 'l1' })], STAYS)], cut('b'))
  add('follow cuts off: partners over several gaps go by their own amounts', [V('V1', [abc[0]!, abc[1]!, p[2]!.v, clip('d', 30, 35), clip('v5', 35, 45, { link: 'l5' })]), A('A1', [p[2]!.a, clip('a5', 35, 45, { link: 'l5' })], STAYS)], cut('b', 'd'))
  add('follow cuts off: a partner that would start before frame 0 stays', [V('V1', [abc[0]!, clip('v1', 10, 20, { link: 'l1' })]), A('A1', [clip('a1', 6, 16, { link: 'l1' })], STAYS)], cut('a'))
  add('follow cuts off: a collision counts before a partner that drifts', [V('V1', [abc[0]!, abc[1]!, p[2]!.v]), V('V2', [clip('t', 8, 16), clip('u', 20, 25)]), A('A1', [clip('w', 0, 20), p[2]!.a], STAYS)], cut('b'))

  // Closing and opening a gap.
  const gap = () => [V('V1', [clip('a', 0, 10), clip('b', 20, 30)]), A('A1', [song(25), clip('next', 25, 60, { asset: 'song' })], STAYS), A('A2', [clip('s', 22, 26)])]
  add('follow cuts off: close gap under music over it', gap(), close('V1', 12), [15, 20], [30])
  add('follow cuts off: close gap on the track itself', [V('V1', [clip('a', 0, 10), clip('b', 20, 30)], STAYS), V('V2', [clip('t', 20, 25)]), A('A1', [clip('s', 21, 25)], STAYS)], close('V1', 12), [22])
  add('follow cuts off: close gap takes a linked sound along', [V('V1', [clip('a', 0, 10), p[2]!.v]), A('A1', [p[2]!.a], STAYS)], close('V1', 12))
  add('follow cuts off: insert gap leaves it', gap(), open(20), [19, 20], [25])
  add('follow cuts off: insert gap on named tracks takes those named', gap(), open(20, ['V1', 'A1']), [25])
  add('follow cuts off: insert gap takes linked sounds along, but for one that has no room', [V('V1', [p[1]!.v, p[3]!.v]), A('A1', [p[1]!.a, p[3]!.a, clip('w', 45, 50)], STAYS)], open(5))
  add('follow cuts off: insert gap on named tracks leaves partners elsewhere', [V('V1', [p[1]!.v]), A('A1', [p[1]!.a], STAYS)], open(5, ['V1']))
}

function detaches() {
  add('detach: on the first sound track', [V('V1', [clip('a', 5, 15, { volumeDb: { keys: [{ f: 100, v: -6 }, { f: 105, v: 0 }] }, color: { exposure: 1 } })]), A('A1'), A('A2')], { fn: 'detachAudio', items: ['a'] })
  add('detach: past a sound track that is taken there', [V('V1', [clip('a', 5, 15)]), A('A1', [clip('s', 14, 20)]), A('A2', [clip('t', 15, 20)])], { fn: 'detachAudio', items: ['a'] })
  add('detach: a new track when none is free, at the end', [V('V1', [clip('a', 5, 15)]), A('A1', [clip('s', 0, 6)]), C('C1')], { fn: 'detachAudio', items: ['a'] })
  add('detach: locked and muted sound tracks are passed over', [V('V1', [clip('a', 5, 15)]), A('A1', [], LOCKED), A('A2', [], { muted: true }), A('A3')], { fn: 'detachAudio', items: ['a'] })
  add('detach: a clip with speed cut into its map, and a reversed one', [V('V1', [{ ...sped(clip('a', 0, 40), 2), duration: 10, speedCut: 5, in: 110, out: 129 } as Item, sped(clip('b', 20, 40), -1)]), A('A1')], { fn: 'detachAudio', items: ['a', 'b'] })
  add('detach: the sound settings and the marked beats go along', [V('V1', [clip('a', 5, 15, { sound: { pan: -0.5, low: 3, denoise: 0.4 }, beats: true })]), A('A1')], { fn: 'detachAudio', items: ['a'] })
  add('detach: two clips at one time go on two tracks', [V('V1', [clip('a', 0, 10)]), V('V2', [clip('b', 5, 12)])], { fn: 'detachAudio', items: ['b', 'a'] })
  add('detach: a linked clip gets a new link', [V('V1', [clip('a', 0, 10, { link: 'old' }), clip('b', 10, 20, { link: 'old' })]), A('A1')], { fn: 'detachAudio', items: ['a'] })
  add('detach: a picture on solo gives its sound to a sound track on solo', [V('V1', [clip('a', 0, 10)], { solo: true }), A('A1'), A('A2', [], { solo: true })], { fn: 'detachAudio', items: ['a'] })
  add('detach: with no such track free, a new one is put on solo', [V('V1', [clip('a', 0, 10)], { solo: true }), A('A1'), A('A2', [clip('s', 0, 5)], { solo: true })], { fn: 'detachAudio', items: ['a'] })
  add('detach: a picture that a solo elsewhere silences gives a silent sound', [V('V1', [clip('a', 0, 10)]), A('A1', [], { solo: true }), A('A2')], { fn: 'detachAudio', items: ['a'] })
  add('detach passes over what has no sound to give', [V('V1', [clip('a', 0, 10, { asset: 'silent' }), clip('b', 10, 20, { audio: false }), scene('s', 20, 30), clip('p', 30, 40, { asset: 'still', in: 0 })]), A('A1', [clip('x', 0, 10)])], { fn: 'detachAudio', items: ['a', 'b', 's', 'p', 'x', 'gone'] })
  add('detach: a locked picture stays, the other is done', [V('V1', [clip('a', 0, 10)], LOCKED), V('V2', [clip('b', 0, 10)]), A('A1')], { fn: 'detachAudio', items: ['a', 'b'] })
}

function duplicates() {
  const p = pair('1', 10, 20)
  add('duplicate: right after the selection', [V('V1', [clip('a', 0, 10), clip('b', 10, 15)]), C('C1', [cap('x', 3, 6)])], { fn: 'duplicateItems', items: ['a', 'b', 'x'] })
  add('duplicate: a pair gets a link of its own', [V('V1', [p.v]), A('A1', [p.a])], { fn: 'duplicateItems', items: ['v1', 'a1'] })
  add('duplicate: half a pair has no link', [V('V1', [p.v]), A('A1', [p.a])], { fn: 'duplicateItems', items: ['a1'] })
  add('duplicate: a copy belongs to the new original', [V('V1', [clip('a', 0, 10)]), V('V2', [clip('top', 0, 10, { linkedTo: 'a' })])], { fn: 'duplicateItems', items: ['a'] })
  add('duplicate: a copy alone belongs to nothing', [V('V1', [clip('a', 0, 10)]), V('V2', [clip('top', 0, 10, { linkedTo: 'a' })])], { fn: 'duplicateItems', items: ['top'] })
  add('duplicate: the next free track when something follows', [V('V1', [clip('a', 0, 10), clip('b', 10, 20)]), V('V2', [clip('t', 15, 18)]), V('V3', [], LOCKED), V('V4')], { fn: 'duplicateItems', items: ['a'] })
  add('duplicate: a new video track goes behind the captions', [V('V1', [clip('a', 0, 10), clip('b', 10, 20)]), A('A1'), C('C1')], { fn: 'duplicateItems', items: ['a'] })
  add('duplicate: from a locked track onto another', [V('V1', [sped(clip('a', 0, 10), 0.5)], LOCKED), V('V2')], { fn: 'duplicateItems', items: ['a'] })
  const cross = (to: string, over: object = {}) => ({ transition: { to, kind: 'dissolve', length: 4, ...over } })
  add('duplicate: a transition goes between the new clips', [V('V1', [clip('a', 0, 10, { ...cross('b'), fadeIn: 3 }), clip('b', 10, 20)])], { fn: 'duplicateItems', items: ['a', 'b'] })
  add('duplicate: a clip without the one after its cut has no transition', [V('V1', [clip('a', 0, 10, cross('b')), clip('b', 10, 20)])], { fn: 'duplicateItems', items: ['a'] })
  add('detach: fades and crossfades go with the sound', [V('V1', [clip('a', 0, 10, { ...cross('b', { align: 'end' }), fadeIn: 3 }), clip('b', 10, 20, cross('c', { sound: false })), clip('c', 20, 30, { fadeOut: 5 })])], { fn: 'detachAudio', items: ['a', 'b', 'c'] })
  add('detach: one side of a transition alone has no crossfade', [V('V1', [clip('a', 0, 10, cross('b')), clip('b', 10, 20)])], { fn: 'detachAudio', items: ['a'] })
  add('duplicate of nothing', [V('V1', [clip('a', 0, 10)])], { fn: 'duplicateItems', items: ['gone'] })
}

function places() {
  const place = (mode: PlaceMode, track: string, start: number, over: Partial<NewClip> = {}, linked?: boolean): PlanCall => ({
    fn: 'placeClip', track, mode, clip: { type: 'clip', asset: 'a1', start, in: 40, out: 60, volumeDb: 0, transform: { ...TR }, ...over }, ...(linked === undefined ? {} : { linked }),
  })
  const talk = (a = 0, over: Partial<Track> = {}) => {
    const p = pair('1', 0, 100)
    return [V('V1', [p.v, clip('n', 100, 130)]), V('V2', [scene('t', 20, 90)]), A('A1', [clip('a1', a, 100, { link: 'l1', in: 100 + a })], over), A('A2', [clip('m', 0, 200, { asset: 'song' })]), C('C1', [cap('x', 40, 60), cap('y', 70, 90)])]
  }
  add('insert at a cut', talk(), place('insert', 'V1', 100), [99, 100], [99, 100])
  add('insert in the middle: all but captions is split', talk(), place('insert', 'V1', 50), [50], [49])
  add('insert: tracks that do not follow cuts, but for what is linked', [...talk(0, STAYS), V('V3', [clip('w', 0, 200)], STAYS)], place('insert', 'V1', 50))
  add('insert on a track that does not follow cuts', [V('V1', [clip('a', 0, 100), clip('b', 100, 200)], STAYS), V('V2', [clip('t', 100, 120)])], place('insert', 'V1', 100))
  add('insert: a sound that begins later goes with the second half', talk(60), place('insert', 'V1', 50))
  add('insert: a sound that begins before its picture is not cut', [V('V1', [clip('v', 60, 100, { link: 'l' })]), A('A1', [clip('s', 40, 100, { link: 'l' })])], place('insert', 'V1', 50))
  add('insert of a sound', talk(), place('insert', 'A2', 50, { asset: 'song' }))
  add('insert: locked tracks stay', [...talk(0, LOCKED), V('V3', [clip('w', 0, 200)], LOCKED)], place('insert', 'V1', 50))
  add('insert on a locked track', [V('V1', [clip('a', 0, 100)], LOCKED)], place('insert', 'V1', 50))
  add('insert: a cut-out on a locked track holds its clip together', [V('V1', [clip('a', 0, 100)]), V('V2', [clip('top', 0, 100, { linkedTo: 'a' })], LOCKED)], place('insert', 'V1', 50))
  add('insert: the same on another track leaves it whole', [V('V1', [clip('a', 0, 100)]), V('V2', [clip('top', 0, 100, { linkedTo: 'a' })], LOCKED), V('V3')], place('insert', 'V3', 50))
  add('insert: a cut-out is split with its clip', [V('V1', [sped(clip('a', 0, 100), 2)]), V('V2', [sped(clip('top', 0, 50, { out: 200, linkedTo: 'a' }), 2)])], place('insert', 'V1', 30))
  add('overwrite: over the ends of two clips and all of a third', [V('V1', [clip('a', 0, 100), clip('b', 100, 110), clip('c', 110, 200)]), V('V2', [clip('t', 0, 200)])], place('overwrite', 'V1', 95), [100], [150])
  add('overwrite inside one clip', [V('V1', [clip('a', 0, 100, { audio: false })])], place('overwrite', 'V1', 40))
  add('overwrite: picture and sound', talk(), place('overwrite', 'V1', 40))
  add('overwrite with linking off', talk(), place('overwrite', 'V1', 40, {}, false))
  add('overwrite: the picture only', talk(), place('overwrite', 'V1', 40, { audio: false }))
  add('overwrite: the picture only, over a clip with its own sound', [V('V1', [clip('a', 0, 100)]), A('A1', [clip('m', 0, 50, { asset: 'song' })])], place('overwrite', 'V1', 40, { audio: false }))
  add('overwrite with a still', [V('V1', [clip('a', 0, 50), clip('b', 50, 100)])], place('overwrite', 'V1', 40, { asset: 'still', in: 0, out: 20 }))
  add('overwrite: a sound never touches the picture', talk(), place('overwrite', 'A1', 40))
  add('overwrite: a linked sound on a locked track stays', talk(0, LOCKED), place('overwrite', 'V1', 40))
  add('overwrite: a sound that ends later is cut where the place ends', [V('V1', [clip('v', 40, 60, { link: 'l', audio: false })]), A('A1', [clip('s', 30, 70, { link: 'l' })])], place('overwrite', 'V1', 40))
  add('overwrite a clip with a cut-out, and its transition', [V('V1', [clip('a', 0, 40, { transition: { to: 'b', kind: 'dissolve', length: 6 } }), clip('b', 40, 60), clip('c', 60, 90)]), V('V2', [clip('top', 40, 60, { linkedTo: 'b' })])], place('overwrite', 'V1', 40))
  add('overwrite in an empty place', [V('V1', [clip('a', 0, 40)])], place('overwrite', 'V1', 40))
}

function moves() {
  const abc = [clip('a', 10, 20), clip('b', 20, 30), clip('c', 30, 40)]
  const move = (items: string[], delta: number, trackDelta = 0, over: { kind?: Track['kind']; keepTracks?: boolean } = {}): PlanCall => ({ fn: 'moveItems', items, delta, trackDelta, ...over })
  add('move neighbours to the right', [V('V1', abc)], move(['a', 'b', 'c'], 5))
  add('move neighbours to the left', [V('V1', abc)], move(['c', 'b', 'a'], -5))
  add('move stops at frame 0, all by one amount', [V('V1', abc), C('C1', [cap('x', 3, 6)])], move(['b', 'x'], -10))
  add('move of nothing', [V('V1', abc)], move(['a'], 0))
  add('move leaves markers and comments alone', [V('V1', abc)], move(['a', 'b', 'c'], 5), [12, 40], [12, 40])
  const p = pair('1', 0, 10)
  add('move up a track: every kind', [V('V1', [p.v]), A('A1', [p.a]), V('V2'), A('A2')], move(['v1', 'a1'], 3, 1))
  add('move up a track: one kind only', [V('V1', [p.v]), A('A1', [p.a]), V('V2'), A('A2')], move(['v1', 'a1'], 3, 1, { kind: 'video' }))
  add('move stops at the last track', [V('V1', [clip('a', 0, 10)]), V('V2', [clip('b', 20, 30)]), V('V3')], move(['a', 'b'], 0, 5))
  add('move down stops at the first track', [V('V1'), V('V2', [clip('a', 0, 10)]), V('V3', [clip('b', 20, 30)])], move(['a', 'b'], 0, -2))
  add('move onto another: the next free track in front', [V('V1', [clip('a', 0, 10), clip('b', 10, 20)]), V('V2', [clip('t', 12, 14)]), V('V3', [], LOCKED), V('V4')], move(['a'], 5))
  add('move onto another: a new track behind the captions', [V('V1', [clip('a', 0, 10), clip('b', 10, 20)]), A('A1'), C('C1')], move(['a'], 5))
  add('move onto another: the selection keeps its shape', [V('V1', [clip('a', 0, 10), clip('b', 10, 20)]), V('V2', [clip('t', 2, 8)]), V('V3')], move(['a', 't'], 5))
  add('move onto another: only the kind that is in the way changes tracks', [V('V1', [p.v, clip('b', 10, 20)]), V('V2'), A('A1', [p.a])], move(['v1', 'a1'], 5))
  add('move onto another: sound and captions go down', [A('A1', [clip('s', 0, 10), clip('t', 10, 20)]), C('C1', [cap('x', 0, 5), cap('y', 6, 9)])], move(['s', 'x'], 4))
  add('move past a neighbour into the space behind it', [V('V1', [clip('a', 0, 10), clip('b', 10, 20)])], move(['a'], 20))
  add('move takes a Subject-on-top copy along, not a linked sound', [V('V1', [p.v]), V('V2', [clip('top', 0, 10, { linkedTo: 'v1' })]), A('A1', [p.a])], move(['v1'], 5))
  add('move leaves locked items', [V('V1', [clip('a', 0, 10)]), V('V2', [clip('l', 0, 10)], LOCKED)], move(['a', 'l'], 5))
  add('move keeping tracks stops at the neighbours', [V('V1', [clip('a', 5, 10), clip('b', 13, 20)]), V('V2', [clip('t', 5, 8)])], move(['a', 't'], 10, 0, { keepTracks: true }))
  add('move keeping tracks to the left', [V('V1', [clip('a', 5, 10), clip('b', 13, 20), clip('c', 20, 25)])], move(['b', 'c'], -10, 0, { keepTracks: true }))
}

function settings() {
  const TR = { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 }
  const LOOK: Setting[] = ['place', 'opacity', 'crop', 'color', 'effects', 'masks', 'sound', 'fades']
  const paste = (from: string[], items: string[], what: Setting[] = LOOK, over: { keys?: boolean; at?: number } = {}): PlanCall => ({ fn: 'pasteSettings', from, items, what, keys: true, ...over })
  const eased: Keyed = { keys: [{ f: 104, v: 0, ease: 'in' }, { f: 112, v: 40, ease: 'hold' }, { f: 118, v: -10, ease: 'bezier', out: { x: 0.3, v: 12 } }, { f: 131, v: 25.5, ease: 'inOut', in: { x: 0.6, v: -3 } }, { f: 160, v: 3 }] }
  const shake = { id: 'e1', effect: 'shake', on: true, settings: { at: 108, length: 9, strength: 20, speed: 12, seed: 1 }, channels: { x: [{ f: 108, v: 0 }, { f: 110, v: 8.25 }, { f: 117, v: 0 }], y: [{ f: 108, v: 0 }, { f: 117, v: 0 }] } }
  const page = { id: 'e2', effect: 'effects/glow.html', on: false, settings: { amount: { keys: [{ f: 100, v: 0, ease: 'out' }, { f: 129, v: 1 }] }, tint: '#ffcc00', soft: true, size: 3 } }
  const full = {
    transform: { ...TR, x: eased, y: -20, scale: 1.25, scaleX: 2, anchorX: 10, flipX: true, opacity: { keys: [{ f: 100, v: 0 }, { f: 110, v: 1 }] }, blend: 'screen', cropLeft: 0.1, cropTop: { keys: [{ f: 90, v: 0 }, { f: 150, v: 0.5 }] } },
    color: { exposure: { keys: [{ f: 105, v: -1, ease: 'inOut' }, { f: 125, v: 1 }] }, contrast: 0.2, gainR: 0.1, curve: [[0, 0], [0.5, 0.6], [1, 1]], lut: 'luts/a.cube', lutStrength: 0, pick: '#ff0000', pickInvert: true },
    effects: [shake, page],
    chroma: { color: '#00ff00', range: 0.4, edge: 0.2, spill: 0.5 },
    shapes: [{ id: 's1', kind: 'ellipse', x: eased, y: 0, w: 200, h: 100, rotation: { keys: [{ f: 100, v: 0 }, { f: 130, v: 90 }] }, feather: 12 }],
    volumeDb: { keys: [{ f: 100, v: -60, ease: 'out' }, { f: 115, v: 0 }] },
    sound: { pan: -0.5, high: 3, clean: 1, oneVoice: true },
    fadeIn: 6,
  }
  const adj = (id: string, start: number, end: number, over: object = {}) => ({ id, type: 'adjustment', version: 1, start, duration: end - start, ...over }) as Item
  const a = clip('a', 0, 40, full)
  const plain = [clip('b', 40, 80, { in: 300 }), clip('c', 80, 90, { transform: { ...TR, cropRight: 0.2, scaleY: 0.5 }, color: { saturation: -1 }, sound: { low: 2, clean: 0.5 }, fadeOut: 3 })]
  add('paste settings: everything but speed, with the keys', [V('V1', [a, ...plain])], paste(['a'], ['b', 'c']))
  add('paste settings: without keys, the values under the playhead', [V('V1', [a, ...plain])], paste(['a'], ['b', 'c'], LOOK, { keys: false, at: 9 }))
  add('paste settings: without keys and no playhead on it, the values of its middle', [V('V1', [a, ...plain])], paste(['a'], ['b'], LOOK, { keys: false, at: 40 }))
  add('paste settings: only the parts asked for', [V('V1', [a, ...plain])], paste(['a'], ['b', 'c'], ['crop', 'fades']))
  add('paste settings: scenes, stills, adjustment clips and sounds take what they can', [V('V1', [a, scene('s', 40, 60, 7), clip('i', 60, 80, { asset: 'still' })]), V('V2', [adj('j', 5, 45, { in: 3, color: { contrast: 1 } })]), A('A1', [clip('m', 0, 50, { asset: 'song' }), clip('q', 50, 60, { asset: 'silent' })]), C('C1', [cap('x', 0, 9)])], paste(['a'], ['s', 'i', 'j', 'm', 'q', 'x']))
  add('paste settings: from an adjustment clip', [V('V1', [clip('b', 0, 40)]), V('V2', [adj('j', 5, 45, { in: 3, color: { contrast: { keys: [{ f: 8, v: 0 }, { f: 20, v: 1 }] } }, effects: [{ ...shake, settings: { ...shake.settings, at: 5 }, channels: { wash: [{ f: 5, v: 1 }, { f: 9, v: 0 }] } }] })])], paste(['j'], ['b'], ['color', 'effects']))
  add('paste settings: the picture gives its own, the sound its own', [V('V1', [clip('p', 0, 20, { audio: false, link: 'l1', color: { exposure: 1 } }), clip('q', 20, 40, { audio: false, link: 'l2' })]), A('A1', [clip('s', 0, 20, { link: 'l1', volumeDb: -9, sound: { even: 0.5 } }), clip('t', 20, 40, { link: 'l2' })])], paste(['p', 's'], ['q', 't'], ['color', 'sound']))
  add('paste settings: a copy follows its original, locked tracks and the copied one are left out', [V('V1', [clip('a', 0, 10, { color: { exposure: 1 }, volumeDb: -5 }), clip('b', 10, 20)]), V('V2', [clip('top', 10, 20, { linkedTo: 'b' })]), V('V3', [clip('l', 0, 10)], LOCKED)], paste(['a'], ['a', 'b', 'top', 'l'], ['color', 'sound', 'opacity']))
  add('paste settings: what the copied one has not is taken off', [V('V1', [clip('n', 0, 40), { ...a, id: 'f', start: 40 } as Item])], paste(['n'], ['f']))
  const speeds: [string, Keyed, Keyed][] = [['fast onto plain', 2, 1], ['plain onto slow', 1, 0.5], ['plain onto backwards', 1, -1.5], ['backwards onto plain', -1, 1], ['backwards onto backwards', -2, -0.7], ['a ramp onto plain', { keys: [{ f: 0, v: 0.5 }, { f: 20, v: 3, ease: 'in' }] }, 1]]
  const at = (c: Item, speed: Keyed): Item => (speed === 1 ? c : sped(c, speed))
  for (const [name, mine, theirs] of speeds) add(`paste settings: keys stay where they are on the timeline, ${name}`, [V('V1', [at(clip('a', 0, 40, full), mine)]), V('V2', [at(clip('b', 0, 60, { in: 200 }), theirs)])], paste(['a'], ['b']))
  const ramp: Keyed = { keys: [{ f: 4, v: 2 }, { f: 16, v: 0.5 }] }
  add('paste settings: speed, and the keys on the clip as it is then', [V('V1', [at(clip('a', 0, 40, full), 2), clip('b', 40, 100), clip('c', 110, 130)])], paste(['a'], ['b', 'c'], [...LOOK, 'speed']))
  add('paste settings: a slower speed stops at the next clip', [V('V1', [at(clip('a', 0, 20), 0.5), clip('b', 40, 80), clip('c', 100, 130)])], paste(['a'], ['b', 'c'], ['speed']))
  add('paste settings: a ramp onto a plain clip and another ramp', [V('V1', [at(clip('a', 0, 40), ramp)]), V('V2', [clip('b', 0, 40), at(clip('c', 100, 140), { keys: [{ f: 0, v: 1 }, { f: 9, v: 3 }] })])], paste(['a'], ['b', 'c'], ['speed']))
  add('paste settings: speed back to plain, not on a still', [V('V1', [clip('a', 0, 40)]), V('V2', [at(clip('b', 0, 40), 2), clip('i', 60, 80, { asset: 'still' })])], paste(['a'], ['b', 'i'], ['speed']))
  add('paste settings onto nothing', [V('V1', [a])], paste(['a'], ['gone']))
}

function exchanges() {
  const TR = { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 }
  const more = {
    take2: asset('take2', 1001),
    other: asset('other', 400),
    tiny: asset('tiny', 30),
    mute: asset('mute', 1000, { hasAudio: false }),
    cut: asset('cut', 1000, { hasAudio: false, role: 'mask', of: 'a1' }),
  }
  const put = (item: string, file: string, over: { linked?: boolean; from?: number; short?: 'cut' | 'slow' } = {}): PlanCall => ({ fn: 'replaceClip', item, asset: file, ...over })
  const go = (name: string, tracks: Track[], call: PlanCall) => add(`exchange: ${name}`, tracks, call, [], [], { ...ASSETS, ...more })
  const eased: Keyed = { keys: [{ f: 104, v: 0, ease: 'in' }, { f: 131, v: 25.5 }, { f: 160, v: 3 }] }
  const full = {
    transform: { ...TR, x: eased, scale: 1.25, opacity: { keys: [{ f: 100, v: 0 }, { f: 110, v: 1 }] } },
    color: { exposure: { keys: [{ f: 105, v: -1 }, { f: 125, v: 1 }] }, contrast: 0.2 },
    effects: [
      { id: 'e1', effect: 'shake', on: true, settings: { at: 108, length: 9, strength: 20, speed: 12, seed: 1 }, channels: { x: [{ f: 108, v: 0 }, { f: 117, v: 0 }] } },
      { id: 'e2', effect: 'effects/glow.html', on: false, settings: { amount: { keys: [{ f: 100, v: 0 }, { f: 129, v: 1 }] }, tint: '#ffcc00' } },
    ],
    volumeDb: { keys: [{ f: 100, v: -60 }, { f: 115, v: 0 }] },
    fadeIn: 6,
  }
  const tied = { mask: { asset: 'cut', invert: false, feather: 2, grow: 0 }, steady: { amount: 0.5, zoom: 1.1 }, sound: { clean: 1, oneVoice: true, low: 2 }, shapes: [{ id: 's1', kind: 'ellipse', x: eased, y: 0, w: 200, h: 100 }] }
  const next = clip('n', 40, 60, { asset: 'song', in: 0 })
  const trans = { transition: { to: 'b', kind: 'dissolve', length: 8 } }
  go('a file as long goes on at the same moment', [V('V1', [clip('a', 0, 40, { ...full, ...trans }), clip('b', 40, 60)])], put('a', 'take2'))
  go('another file starts at its beginning, the keys with it', [V('V1', [clip('a', 0, 40, full), clip('b', 40, 60)])], put('a', 'other'))
  go('from a moment asked for', [V('V1', [clip('a', 0, 40, full)])], put('a', 'other', { from: 77 }))
  go('from a moment too late', [V('V1', [clip('a', 0, 40)])], put('a', 'other', { from: 380 }))
  go('too short: nothing is done', [V('V1', [clip('a', 0, 40, full)])], put('a', 'tiny'))
  go('too short: the clip ends with the file', [V('V1', [clip('a', 0, 40, full), clip('b', 40, 60)])], put('a', 'tiny', { short: 'cut' }))
  go('too short: slowed down', [V('V1', [clip('a', 0, 40, full), clip('b', 40, 60)])], put('a', 'tiny', { short: 'slow' }))
  go('too short by more than a clip can be slowed', [V('V1', [clip('a', 0, 400)])], put('a', 'tiny', { short: 'slow' }))
  go('what belongs to the old picture goes, with the cut-out', [V('V1', [clip('a', 0, 40, tied)]), V('V2', [clip('top', 0, 40, { linkedTo: 'a', mask: tied.mask }), clip('other', 40, 50)])], put('a', 'take2'))
  go('named by its cut-out', [V('V1', [clip('a', 0, 40)]), V('V2', [clip('top', 0, 40, { linkedTo: 'a' })])], put('top', 'take2'))
  go('a cut-out on a locked track', [V('V1', [clip('a', 0, 40)]), V('V2', [clip('top', 0, 40, { linkedTo: 'a' })], LOCKED)], put('a', 'take2'))
  const pair = (over: object = {}) => [V('V1', [clip('p', 10, 40, { audio: false, link: 'l1' })]), A('A1', [clip('s', 4, 46, { in: 94, link: 'l1', volumeDb: -9, ...over })])]
  go('the linked sound gets the file too, as far from the picture as it was', pair(), put('p', 'take2'))
  go('a linked sound that starts earlier', pair(), put('p', 'other'))
  go('a linked sound that goes on past the end of the file', pair(), put('p', 'tiny', { short: 'cut' }))
  go('a linked sound slowed down with the picture', pair(), put('p', 'tiny', { short: 'slow' }))
  go('the picture alone', pair(), put('p', 'other', { linked: false }))
  go('a file without sound leaves the linked sound', pair(), put('p', 'mute'))
  go('a linked sound on a locked track stays', [V('V1', [clip('p', 10, 40, { link: 'l1' })]), A('A1', [clip('s', 10, 40, { link: 'l1' })], LOCKED)], put('p', 'take2'))
  go('a locked track', [V('V1', [clip('a', 0, 40)], LOCKED)], put('a', 'take2'))
  go('no picture for a picture, no sound for a sound', [V('V1', [clip('a', 0, 40)]), A('A1', [next])], put('a', 'song'))
  go('a sound clip takes no silent file', [A('A1', [next])], put('n', 'mute'))
  go('a sound clip takes the sound of a video', [A('A1', [next])], put('n', 'other'))
  go('a still, and back', [V('V1', [clip('a', 0, 40, full)])], put('a', 'still'))
  go('a video for a still', [V('V1', [clip('a', 0, 40, { asset: 'still', in: 0 })])], put('a', 'other'))
  const speeds: [string, Keyed][] = [['fast', 2], ['slow', 0.5], ['backwards', -1.5], ['a ramp', { keys: [{ f: 4, v: 2 }, { f: 16, v: 0.5 }] }], ['a ramp backwards', { keys: [{ f: 0, v: -0.5 }, { f: 20, v: -3, ease: 'in' }] }]]
  for (const [name, speed] of speeds) {
    const c = sped(clip('a', 0, 40, full), speed) as ClipItem
    const tracks = () => [V('V1', [c])]
    go(`${name}: another file`, tracks(), put('a', 'other'))
    go(`${name}: a file as long`, tracks(), put('a', 'take2'))
    go(`${name}: too short, cut`, tracks(), put('a', 'tiny', { short: 'cut' }))
    go(`${name}: too short, slowed`, tracks(), put('a', 'tiny', { short: 'slow' }))
    go(`${name}: a still`, [V('V1', [c, clip('b', itemEnd(c) + 3, itemEnd(c) + 9)])], put('a', 'still'))
    if (c.duration! > 9) go(`${name}, its start trimmed: another file`, [V('V1', [withShownRange({ ...c, start: 7, speedCut: 7, duration: c.duration! - 7 })])], put('a', 'other'))
  }
}

const realRandom = Math.random
Math.random = () => {
  throw new Error('Math.random during corpus generation: ids come from the counter')
}
try {
  rippleDeletes()
  closeGaps()
  insertGaps()
  follows()
  captions()
  helds()
  splitCuts()
  detaches()
  duplicates()
  places()
  moves()
  settings()
  exchanges()
} finally {
  Math.random = realRandom
}
const block = (c: object) => `  {\n${Object.entries(c).map(([k, v]) => `    ${JSON.stringify(k)}: ${JSON.stringify(v)}`).join(',\n')}\n  }`
mkdirSync(OUT, { recursive: true })
writeFileSync(join(OUT, 'plan-cases.json'), `[\n${cases.map(block).join(',\n')}\n]\n`)
console.log(`conformance: ${cases.length} plan cases`)

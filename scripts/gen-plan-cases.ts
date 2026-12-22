// Writes conformance/plan/plan-cases.json: timeline edits planned by packages/project/src/plan.ts and applied by applyOps.
// See conformance/README.md for the format.
//
//   pnpm exec tsx scripts/gen-plan-cases.ts          (re-running must leave `git diff` empty)
//
// Determinism: ids of new things come from a counter, and Math.random throws while the cases are built.
import { mkdirSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { withSpeed, type ClipItem, type Item, type Keyed, type Track } from '../packages/project/src/index.js'
import { ASSETS, cap, clip, commented, marked, projectOf, runPlanCase, scene, sequence, track, type PlanCall, type PlanCase } from '../packages/project/test/plan-kit.js'

const OUT = join(dirname(fileURLToPath(import.meta.url)), '..', 'conformance', 'plan')

const cases: PlanCase[] = []
/** `markers`, `comments`: the frames of the sequence's markers and review comments. */
function add(name: string, tracks: Track[], call: PlanCall, markers: number[] = [], comments: number[] = []) {
  const input = { name, state: { project: projectOf(ASSETS), sequences: [commented(marked(sequence(...tracks), ...markers), ...comments)] }, sequence: 'q1', call }
  cases.push({ ...input, expect: runPlanCase(structuredClone(input)) })
}
const V = (id: string, items: Item[] = [], over: Partial<Track> = {}) => track(id, 'video', items, over)
const A = (id: string, items: Item[] = [], over: Partial<Track> = {}) => track(id, 'audio', items, over)
const C = (id: string, items: Item[] = [], over: Partial<Track> = {}) => track(id, 'caption', items, over)
const LOCKED = { locked: true } as const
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
  add('ripple delete stops at an item inside the gap', [V('V1', abc), C('C1', [cap('x', 12, 15), cap('y', 21, 24)])], { fn: 'rippleDelete', items: ['b'] })
  add('ripple delete cannot close at all', [V('V1', abc), C('C1', [cap('x', 12, 20), cap('y', 20, 24)])], { fn: 'rippleDelete', items: ['b'] })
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
  add('ripple delete: markers stay when nothing can close', [V('V1', abc), C('C1', [cap('x', 12, 20), cap('y', 20, 24)])], { fn: 'rippleDelete', items: ['b'] }, [12, 20, 25])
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
  add('close gap cannot close at all', [V('V1', [clip('a', 0, 10), clip('b', 20, 30)]), C('C1', [cap('x', 5, 20), cap('y', 20, 24)])], close('V1', 12), [15, 25])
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

function detaches() {
  add('detach: on the first sound track', [V('V1', [clip('a', 5, 15, { volumeDb: { keys: [{ f: 100, v: -6 }, { f: 105, v: 0 }] }, color: { exposure: 1 } })]), A('A1'), A('A2')], { fn: 'detachAudio', items: ['a'] })
  add('detach: past a sound track that is taken there', [V('V1', [clip('a', 5, 15)]), A('A1', [clip('s', 14, 20)]), A('A2', [clip('t', 15, 20)])], { fn: 'detachAudio', items: ['a'] })
  add('detach: a new track when none is free, at the end', [V('V1', [clip('a', 5, 15)]), A('A1', [clip('s', 0, 6)]), C('C1')], { fn: 'detachAudio', items: ['a'] })
  add('detach: locked and muted sound tracks are passed over', [V('V1', [clip('a', 5, 15)]), A('A1', [], LOCKED), A('A2', [], { muted: true }), A('A3')], { fn: 'detachAudio', items: ['a'] })
  add('detach: a clip with speed cut into its map, and a reversed one', [V('V1', [{ ...sped(clip('a', 0, 40), 2), duration: 10, speedCut: 5, in: 110, out: 129 } as Item, sped(clip('b', 20, 40), -1)]), A('A1')], { fn: 'detachAudio', items: ['a', 'b'] })
  add('detach: two clips at one time go on two tracks', [V('V1', [clip('a', 0, 10)]), V('V2', [clip('b', 5, 12)])], { fn: 'detachAudio', items: ['b', 'a'] })
  add('detach: a linked clip gets a new link', [V('V1', [clip('a', 0, 10, { link: 'old' }), clip('b', 10, 20, { link: 'old' })]), A('A1')], { fn: 'detachAudio', items: ['a'] })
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
  add('duplicate of nothing', [V('V1', [clip('a', 0, 10)])], { fn: 'duplicateItems', items: ['gone'] })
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

const realRandom = Math.random
Math.random = () => {
  throw new Error('Math.random during corpus generation: ids come from the counter')
}
try {
  rippleDeletes()
  closeGaps()
  insertGaps()
  detaches()
  duplicates()
  moves()
} finally {
  Math.random = realRandom
}
const block = (c: object) => `  {\n${Object.entries(c).map(([k, v]) => `    ${JSON.stringify(k)}: ${JSON.stringify(v)}`).join(',\n')}\n  }`
mkdirSync(OUT, { recursive: true })
writeFileSync(join(OUT, 'plan-cases.json'), `[\n${cases.map(block).join(',\n')}\n]\n`)
console.log(`conformance: ${cases.length} plan cases`)

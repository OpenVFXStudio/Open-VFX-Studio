// Writes conformance/plan/cut-cases.json: frames cut out by packages/project/src/cut-range.ts, the ops applied by applyOps.
// See conformance/README.md for the format.
//
//   pnpm exec tsx scripts/gen-cut-cases.ts          (re-running must leave `git diff` empty)
import { mkdirSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { withSpeed, type ClipItem, type Item, type Track } from '../packages/project/src/index.js'
import { runCutCase, type CutCase } from '../packages/project/test/cut-kit.js'
import { ASSETS, cap, capWords, clip, commented, marked, projectOf, scene, sequence, track } from '../packages/project/test/plan-kit.js'

const OUT = join(dirname(fileURLToPath(import.meta.url)), '..', 'conformance', 'plan')
const cases: CutCase[] = []
function add(name: string, tracks: Track[], ranges: [number, number][], o: { tracks?: string[]; markers?: number[]; comments?: number[]; soft?: true } = {}) {
  const input = {
    name,
    state: { project: projectOf(ASSETS), sequences: [commented(marked(sequence(...tracks), ...(o.markers ?? [])), ...(o.comments ?? []))] },
    sequence: 'q1',
    ranges: ranges.map(([start, end]) => ({ start, end })),
    ...(o.tracks ? { tracks: o.tracks } : {}),
    ...(o.soft ? { soft: o.soft } : {}),
  }
  cases.push({ ...input, expect: runCutCase(structuredClone(input)) })
}
const V = (id: string, items: Item[], over: Partial<Track> = {}) => track(id, 'video', items, over)
const A = (id: string, items: Item[], over: Partial<Track> = {}) => track(id, 'audio', items, over)
const C = (id: string, items: Item[], over: Partial<Track> = {}) => track(id, 'caption', items, over)
const abc = () => [clip('a', 0, 30), clip('b', 30, 60), clip('c', 60, 90)]
const pair = (n: string, start: number, end: number) => ({ v: clip(`v${n}`, start, end, { audio: false, link: `l${n}` }), a: clip(`a${n}`, start, end, { link: `l${n}` }) })

add('inside one clip, sound and scenes across, a caption inside', [V('V1', abc()), V('V2', [scene('w', 10, 80, 4)]), A('A1', [clip('m', 0, 200, { asset: 'song' })]), C('C1', [cap('x', 40, 50), cap('y', 70, 80)])], [[40, 50]])
add('over the edges of clips', [V('V1', abc()), C('C1', [cap('x', 20, 40), cap('y', 50, 80)])], [[25, 65]])
add('exactly one clip', [V('V1', abc()), A('A1', [clip('m', 0, 90)])], [[30, 60]])
add('a caption across gets shorter, the next stays right after it', [V('V1', [clip('a', 0, 100)]), C('C1', [cap('x', 10, 90), cap('y', 90, 95)])], [[40, 60]])
add('several ranges, out of order, two touching', [V('V1', [clip('a', 0, 100)]), C('C1', [cap('x', 5, 95)])], [[60, 70], [10, 15], [15, 20]])
add('nothing in the range: the gap closes', [V('V1', [clip('a', 0, 10), clip('b', 40, 60)]), A('A1', [clip('m', 0, 12), clip('n', 38, 50)])], [[15, 35]])
add('a locked track stays', [V('V1', abc()), A('A1', [clip('m', 0, 90)], { locked: true })], [[10, 20]])
add('a track that does not follow cuts stays, and what belongs to a clip that moves goes along', [V('V1', [pair('1', 0, 30).v, pair('2', 30, 60).v]), A('A1', [pair('1', 0, 30).a, pair('2', 30, 60).a], { ripple: false }), A('A2', [clip('m', 0, 90, { asset: 'song' })], { ripple: false })], [[0, 10]])
add('a linked pair is cut in two together', [V('V1', [pair('1', 0, 60).v]), A('A1', [pair('1', 0, 60).a])], [[20, 40]])
add('only the tracks named', [V('V1', abc()), A('A1', [clip('m', 0, 90)], { ripple: false }), C('C1', [cap('x', 0, 90)])], [[10, 20]], { tracks: ['A1', 'C1'] })
add('markers and comments', [V('V1', [clip('a', 0, 100)])], [[40, 60]], { markers: [5, 40, 45, 60, 80], comments: [30, 55, 70] })
add('a clip with its copy on top', [V('V1', [clip('a', 0, 100)]), V('V2', [clip('copy', 0, 100, { linkedTo: 'a' })])], [[40, 60]])
add('a clip whose copy is on a locked track is not cut in two', [V('V1', [clip('a', 0, 100)]), V('V2', [clip('copy', 0, 100, { linkedTo: 'a' })], { locked: true })], [[40, 60]])
add('a clip with speed keeps its map', [V('V1', [withSpeed(clip('a', 0, 100) as ClipItem, 2, null), clip('b', 60, 90)])], [[10, 20]])
const mixed = () => [clip('a', 0, 30, { fadeIn: 5, transition: { to: 'b', kind: 'dissolve', length: 10 } }), clip('b', 30, 60, { in: 40, out: 70, fadeOut: 8 })]
add('inside the clip before a transition: the second half has it', [V('V1', mixed())], [[8, 15]])
add('inside the clip after a transition', [V('V1', mixed())], [[40, 48]])
add('over a cut with a transition', [V('V1', mixed())], [[25, 35]])
add('the whole clip after a transition', [V('V1', [...mixed(), clip('c', 60, 90)])], [[30, 60]])
add('past the end of everything', [V('V1', abc())], [[80, 200]])
add('an empty range', [V('V1', abc())], [[20, 20]])
add('a caption across loses the time of its words with the frames', [V('V1', [clip('a', 0, 100)]), C('C1', [capWords('x', 10, 90, [['One', 0, 20], [' two', 20, 45], [' three', 50, 80]])])], [[40, 60]])
add('and one the range begins or ends in keeps them where they are said', [V('V1', [clip('a', 0, 100)]), C('C1', [capWords('x', 10, 45, [['One', 0, 20], [' two', 20, 35]]), capWords('y', 50, 90, [['Three', 0, 20], [' four', 20, 40]])])], [[40, 60]])
add('soft joins: each sound that is cut fades a frame, what has none or is whole does not', [V('V1', [pair('1', 0, 60).v, clip('b', 60, 90), clip('q', 90, 120, { audio: false })]), A('A1', [pair('1', 0, 60).a]), A('A2', [clip('m', 0, 40), clip('n', 40, 120)])], [[20, 40], [80, 100]], { soft: true })
add('soft joins twice in one clip, and one beside its own fade', [V('V1', [clip('a', 0, 100, { fadeOut: 6 })])], [[20, 30], [50, 60]], { soft: true })
add('a cut by the words takes the captions whose words go, whole', [V('V1', [clip('a', 0, 120)]), C('C1', [capWords('x', 10, 39, [['One', 0, 28]]), capWords('y', 39, 82, [['Two', 1, 20], [' three', 20, 42]]), capWords('z', 82, 110, [['Four', 2, 25]])]), C('C2', [cap('l', 38, 81), cap('n', 90, 110)]), C('C3', [cap('long', 20, 100)])], [[41, 80]], { soft: true })
add('and leaves one with a word that stays', [V('V1', [clip('a', 0, 120)]), C('C1', [capWords('x', 10, 70, [['I', 0, 4], [' said', 5, 30], [' so', 31, 58]])])], [[15, 72]], { soft: true })
add('a soft join cut in two again keeps each fade at its end', [V('V1', [clip('a', 0, 100, { soundFadeIn: 1, soundFadeOut: 1 })])], [[40, 60]])

mkdirSync(OUT, { recursive: true })
const block = (c: object) => `  {\n${Object.entries(c).map(([k, v]) => `    ${JSON.stringify(k)}: ${JSON.stringify(v)}`).join(',\n')}\n  }`
writeFileSync(join(OUT, 'cut-cases.json'), `[\n${cases.map(block).join(',\n')}\n]\n`)
console.log(`${cases.length} cases`)

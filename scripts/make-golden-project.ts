// Writes crates/ovs-project/tests/fixtures/ts-made-project/: a project folder made by the TypeScript core
// (@ovs/project store + history), for the Rust golden-folder test (plan 1b, Review Focus 1). Committed output.
//
//   pnpm exec tsx scripts/make-golden-project.ts      (re-running leaves `git diff` empty)
//
// Contents: a 5,000-item main sequence, a small mixed sequence (scene, caption, nested sequence, markers), comments
// with screenshot PNGs, an ended agent run with item, marker, caption and comment edits, later human edits, and an
// entry that was undone (undo entry + `undone` marker line). History is written with appendHistory, one flush per
// edit, like the core does.
//
// Determinism: Math.random is a seeded PRNG and Date is a fake clock (+1 s per `new Date()`), so ids and
// timestamps are the same on every run.
import { mkdirSync, rmSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { applyOps, History, toOtio, type Actor, type Comment, type Item, type Op, type OpState, type UndoTarget } from '../packages/project/src/index.js'
import { appendHistory, initProjectDir, loadProject, saveProject } from '../packages/project/src/store.js'

// --- determinism ---------------------------------------------------------------------------------------------
let seed = 0x0c0ffee
Math.random = () => {
  // mulberry32
  seed = (seed + 0x6d2b79f5) | 0
  let t = seed
  t = Math.imul(t ^ (t >>> 15), t | 1)
  t ^= t + Math.imul(t ^ (t >>> 7), t | 61)
  return ((t ^ (t >>> 14)) >>> 0) / 4294967296
}
const RealDate = Date
let clock = RealDate.UTC(2026, 10, 1, 9, 0, 0)
class FakeDate extends RealDate {
  constructor(...args: unknown[]) {
    if (args.length === 0) {
      super(clock)
      clock += 1000
    } else super(...(args as [string]))
  }
  static override now(): number {
    return clock
  }
}
globalThis.Date = FakeDate as unknown as DateConstructor

// --- paths ---------------------------------------------------------------------------------------------------
const ROOT = join(dirname(fileURLToPath(import.meta.url)), '..')
const FIXTURES = join(ROOT, 'crates', 'ovs-project', 'tests', 'fixtures')
const OUT = join(FIXTURES, 'ts-made-project')
const EXPECTED = join(FIXTURES, 'ts-made-project.expected')

// 1x1 PNGs (red, blue).
const PNG_RED = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8DwHwAFBQIAX8jx0gAAAABJRU5ErkJggg==', 'base64')
const PNG_BLUE = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPj/HwADBwIAMCbHYQAAAABJRU5ErkJggg==', 'base64')

const human: Actor = { kind: 'human', name: 'josh' }
const agent: Actor = { kind: 'agent', name: 'claude' }
const TR = { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 }
const clip = (id: string, start: number, inF: number, out: number, asset = 'a1'): Item => ({ id, type: 'clip', start, version: 1, asset, in: inF, out, volumeDb: 0, transform: { ...TR } })

async function main(): Promise<void> {
  rmSync(OUT, { recursive: true, force: true })
  rmSync(EXPECTED, { recursive: true, force: true })
  await initProjectDir(OUT, 'Golden 골든 프로젝트')
  const loaded = await loadProject(OUT)
  let state: OpState = { project: loaded.project, sequences: loaded.sequences }
  const history: History = loaded.history
  const main = state.project.mainSequence
  const mainSeq = state.sequences.get(main)!
  const v1 = mainSeq.tracks[0]!.id
  const cc = mainSeq.tracks[2]!.id

  // --- imported content (not in history): assets, 5,000 clips, a mixed and a nested sequence ---
  writeFileSync(join(OUT, 'assets', 'a1.mp4'), 'not really a video\n')
  writeFileSync(join(OUT, 'scenes', 'title.tsx'), 'export default function Title() { return null }\n')
  const asset = { kind: 'video' as const, srcFps: 30, width: 1920, height: 1080, hasAudio: true, vfr: false, proxy: null, meta: {} }
  state.project.assets.a1 = { id: 'a1', path: 'assets/a1.mp4', durationFrames: 60000, ...asset }
  state.project.assets.a2 = { id: 'a2', path: 'assets/gone.mp4', durationFrames: 900, ...asset }
  for (let i = 0; i < 5000; i++) mainSeq.tracks[0]!.items.push(clip(`c${String(i).padStart(4, '0')}`, i * 10, 0, 10))
  state.sequences.set('q-inner', { id: 'q-inner', name: 'Inner', tracks: [{ id: 'ti-v1', kind: 'video', name: 'V1', muted: false, items: [clip('i1', 0, 0, 30)] }], markers: [], comments: [] })
  state.sequences.set('q-mix', {
    id: 'q-mix',
    name: 'Mix 믹스',
    tracks: [
      {
        id: 'tm-v1',
        kind: 'video',
        name: 'V1',
        muted: false,
        items: [
          { id: 's1', type: 'scene', start: 0, version: 1, src: 'scenes/title.tsx', duration: 60, props: { title: '안녕' }, transform: { ...TR } },
          clip('x1', 60, 100, 130),
          { id: 'n1', type: 'sequence', start: 100, version: 1, sequence: 'q-inner', in: 0, out: 30 },
        ],
      },
      { id: 'tm-a1', kind: 'audio', name: 'A1', muted: false, items: [clip('xa', 0, 0, 45)] },
      { id: 'tm-cc', kind: 'caption', name: 'CC', muted: false, items: [{ id: 'cap0', type: 'caption', start: 10, version: 1, duration: 30, text: '안녕 Hello', style: 'default' }] },
    ],
    markers: [
      { id: 'mk-c', at: 0, label: 'Start', kind: 'chapter' },
      { id: 'mk-m', at: 50, label: 'Check', kind: 'marker' },
    ],
    comments: [],
  })
  state.project.sequenceIds.push('q-inner', 'q-mix')
  await saveProject(OUT, state, [main, 'q-inner', 'q-mix'])

  // --- edits, each recorded and flushed like the core does ---
  const edit = async (actor: Actor, description: string, ops: Op[], runId: string | null = null, undoOf?: UndoTarget) => {
    const r = applyOps(state, ops, actor, new Map())
    if (!r.ok) throw new Error(`${description}: ${r.error.code}: ${r.error.message}`)
    state = r.state
    const e = history.record({ actor, runId, description, ops, inverse: r.inverse, touched: r.touched, ...(undoOf ? { undoOf } : {}) })
    await saveProject(OUT, state, r.dirtySequences)
    await appendHistory(OUT, history.drain())
    return e
  }
  const comment = (id: string, at: number, itemIds: string[], text: string): Comment => ({
    id,
    at,
    region: { x: 0.1, y: 0.2, w: 0.3, h: 0.25 },
    drawing: null,
    itemIds,
    text,
    screenshot: `cache/comments/${id}.png`,
    author: 'josh',
    status: 'pending',
    resolution: null,
    createdAt: new Date().toISOString(),
  })

  mkdirSync(join(OUT, 'cache', 'comments'), { recursive: true })
  writeFileSync(join(OUT, 'cache', 'comments', 'm1.png'), PNG_RED)
  await edit(human, 'Comment: tighten this', [{ op: 'addComment', sequence: main, comment: comment('m1', 25, ['c0002'], 'tighten this 여기') }])
  await edit(human, 'Send to agent', [{ op: 'setComment', sequence: main, comment: 'm1', patch: { status: 'sent' } }])

  // An agent run, ended, touching items, a marker, a caption and the comment.
  const run = history.beginRun(agent, 'tighten the intro')
  await appendHistory(OUT, history.drain())
  await edit(agent, 'delete c0003', [{ op: 'deleteItem', sequence: main, item: 'c0003' }], run.id)
  await edit(agent, 'extend c0002', [{ op: 'trimItem', sequence: main, item: 'c0002', edge: 'end', to: 35 }], run.id)
  await edit(
    agent,
    'quieter c0004, chapter, caption',
    [
      { op: 'setItem', sequence: main, item: 'c0004', patch: { volumeDb: -6 } },
      { op: 'addMarker', sequence: main, marker: { id: 'mk1', at: 0, label: 'Intro', kind: 'chapter' } },
      { op: 'addItem', sequence: main, track: cc, item: { id: 'cap1', type: 'caption', start: 0, duration: 30, text: 'Hi 안녕', style: 'default' } },
    ],
    run.id,
  )
  await edit(agent, 'resolve m1', [{ op: 'setComment', sequence: main, comment: 'm1', patch: { status: 'resolved', resolution: 'extended c0002 into the gap' } }], run.id)
  history.endRun(run.id)
  await appendHistory(OUT, history.drain())

  // Later human edits on other items (the run stays undoable without conflicts).
  await edit(human, 'quieter c4000', [{ op: 'setItem', sequence: main, item: 'c4000', patch: { volumeDb: -3 } }])
  const moved = await edit(human, 'move c4999', [{ op: 'moveItem', sequence: main, item: 'c4999', start: 60000 }])

  // Undo that move like the core's undo: an `Undo: …` entry, then an `undone` marker line.
  const target: UndoTarget = { entryId: moved.id }
  const versions = new Map<string, number>()
  for (const s of state.sequences.values()) for (const t of s.tracks) for (const it of t.items) versions.set(it.id, it.version)
  const plan = history.undoPlan(target, (id) => versions.get(id), state)
  if (plan.conflicts.length) throw new Error(`unexpected conflicts ${plan.conflicts.join(',')}`)
  await edit(human, `Undo: ${moved.description}`, plan.ops, null, target)
  history.markUndone(target)
  await appendHistory(OUT, history.drain())

  writeFileSync(join(OUT, 'cache', 'comments', 'm2.png'), PNG_BLUE)
  await edit(human, 'Comment: music too loud', [{ op: 'addComment', sequence: main, comment: comment('m2', 40000, ['c4000'], 'music too loud') }])

  // Expected outputs computed by the TS core, for the Rust test to compare against.
  mkdirSync(EXPECTED, { recursive: true })
  const otio = toOtio(state.project, state.sequences, 'q-mix', { sceneFiles: { s1: 'C:/renders/내 렌더/title.mov' }, projectDir: 'C:\\proj dir\\' })
  writeFileSync(join(EXPECTED, 'otio-q-mix.json'), JSON.stringify(otio, null, 2) + '\n')
  console.log(`wrote ${OUT}`)
}

await main()

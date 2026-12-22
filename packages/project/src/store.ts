// Project folder persistence (Node only; subpath export `@ovs/project/store`, R4).
// Layout: project.json, sequences/<id>.json, assets/, scenes/, history/history.jsonl, cache/.
// Every write goes to a temp file first and is then renamed over the target, so a crash leaves the old file.
import { access, appendFile, mkdir, readFile, rename, rm, writeFile } from 'node:fs/promises'
import path from 'node:path'
import { History, type HistoryRecord } from './history.js'
import { createProject, ProjectSchema, schemaVersion, SequenceSchema, type Project, type Sequence } from './schema.js'
import { exportLoudness, LOUDNESS } from './sound.js'

export type StoreState = { project: Project; sequences: Map<string, Sequence> }

/** Test seam: runs after the temp file is written and before it is renamed. */
export const __testHooks: { beforeRename?: (target: string) => void | Promise<void> } = {}

let tmpCounter = 0

async function writeJsonAtomic(file: string, data: unknown): Promise<void> {
  await writeTextAtomic(file, JSON.stringify(data, null, 2))
}

async function writeTextAtomic(file: string, text: string): Promise<void> {
  const tmp = `${file}.${process.pid}.${tmpCounter++}.tmp`
  await writeFile(tmp, text, 'utf8')
  try {
    await __testHooks.beforeRename?.(file)
    await rename(tmp, file)
  } catch (e) {
    await rm(tmp, { force: true })
    throw e
  }
}

const seqFile = (dir: string, id: string) => path.join(dir, 'sequences', `${id}.json`)

export async function initProjectDir(dir: string, name: string, opts: Partial<{ fps: number; width: number; height: number }> = {}): Promise<void> {
  for (const sub of ['sequences', 'assets', 'scenes', 'history', 'cache']) await mkdir(path.join(dir, sub), { recursive: true })
  const { project, sequence } = createProject(name, opts)
  await writeJsonAtomic(seqFile(dir, sequence.id), sequence)
  await writeJsonAtomic(path.join(dir, 'project.json'), project)
}

async function exists(file: string): Promise<boolean> {
  try {
    await access(file)
    return true
  } catch {
    return false
  }
}

export async function loadProject(dir: string): Promise<{ project: Project; sequences: Map<string, Sequence>; history: History }> {
  const project = ProjectSchema.parse(JSON.parse(await readFile(path.join(dir, 'project.json'), 'utf8')))
  const sequences = new Map<string, Sequence>()
  for (const id of project.sequenceIds) {
    sequences.set(id, SequenceSchema.parse(JSON.parse(await readFile(seqFile(dir, id), 'utf8'))))
  }
  for (const a of Object.values(project.assets)) {
    // Asset paths are absolute or relative to the project folder.
    if (await exists(path.resolve(dir, a.path))) delete a.missing
    else a.missing = true
  }
  return { project, sequences, history: await loadHistory(dir) }
}

const historyLog = (dir: string) => path.join(dir, 'history', 'history.jsonl')
const legacyHistory = (dir: string) => path.join(dir, 'history', 'history.json')

/**
 * I6: history is an append-only JSON-lines log. A torn last line (crash mid-append) is dropped and the file
 * rewritten clean; a legacy history/history.json is migrated once.
 */
async function loadHistory(dir: string): Promise<History> {
  let text: string
  try {
    text = await readFile(historyLog(dir), 'utf8')
  } catch (e) {
    if ((e as NodeJS.ErrnoException).code !== 'ENOENT') throw e
    let legacy: ReturnType<History['toJSON']>
    try {
      legacy = JSON.parse(await readFile(legacyHistory(dir), 'utf8')) as ReturnType<History['toJSON']>
    } catch (e2) {
      if ((e2 as NodeJS.ErrnoException).code === 'ENOENT') return new History()
      throw e2
    }
    const h = new History(legacy.entries, legacy.runs)
    await saveHistory(dir, h)
    await rm(legacyHistory(dir), { force: true })
    return h
  }
  const records: HistoryRecord[] = []
  let torn = false
  const lines = text.split('\n')
  lines.forEach((line, i) => {
    if (!line.trim()) return
    try {
      records.push(JSON.parse(line) as HistoryRecord)
    } catch (e) {
      if (i < lines.length - 1 && lines.slice(i + 1).some((l) => l.trim())) throw new Error(`history.jsonl line ${i + 1} is corrupt: ${(e as Error).message}`)
      torn = true
    }
  })
  const h = History.fromRecords(records)
  if (torn || (text.length > 0 && !text.endsWith('\n'))) await saveHistory(dir, h)
  return h
}

/** Writes project.json and only the dirty sequence files; a dirty id missing from the map was removed, so its file is deleted. */
export async function saveProject(dir: string, state: StoreState, dirtySequences: string[]): Promise<void> {
  await mkdir(path.join(dir, 'sequences'), { recursive: true })
  const dirty = [...new Set(dirtySequences)]
  // Order matters for crash safety: new sequence files first, then project.json (the index), then deletions.
  // A crash in between leaves at worst an orphan file, never a project.json pointing at a missing one.
  for (const id of dirty) {
    const seq = state.sequences.get(id)
    if (seq) await writeJsonAtomic(seqFile(dir, id), seq)
  }
  // `missing` is derived at load time, never persisted; the schema version follows what the sequences use, and is 3 with
  // folders in the media library.
  const assets = Object.fromEntries(Object.entries(state.project.assets).map(([k, { missing: _m, ...a }]) => [k, a]))
  await writeJsonAtomic(path.join(dir, 'project.json'), { ...state.project, schema: state.project.bins?.length || exportLoudness(state.project.settings) !== LOUDNESS.first ? 3 : schemaVersion(state.sequences.values()), assets })
  for (const id of dirty) if (!state.sequences.has(id)) await rm(seqFile(dir, id), { force: true })
}

/** Rewrites the whole history log (migration, repair, tests). Normal saves use appendHistory. */
export async function saveHistory(dir: string, history: History): Promise<void> {
  await mkdir(path.join(dir, 'history'), { recursive: true })
  await writeTextAtomic(historyLog(dir), history.snapshotRecords().map((r) => JSON.stringify(r) + '\n').join(''))
}

/** Appends history changes (History.drain()) to the log: cost proportional to the change, not the history. */
export async function appendHistory(dir: string, records: HistoryRecord[]): Promise<void> {
  if (!records.length) return
  await mkdir(path.join(dir, 'history'), { recursive: true })
  await appendFile(historyLog(dir), records.map((r) => JSON.stringify(r) + '\n').join(''), 'utf8')
}

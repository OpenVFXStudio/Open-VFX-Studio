// The recorder's files on disk (recording: Open-VFX-Studio-dev specs/2026-12-09-recording-design.md). The recorder page
// sends each 1-second chunk over IPC; the main process appends it to its source's file and keeps `recording.json`
// beside them in the core's shape (crates/ovs-core/src/recording/manifest.rs). Nothing is held in memory. Files go
// only into one folder directly under the open project's `media/recordings/` (the core made it). Node fs only, no
// electron, so it is testable.
import { mkdirSync, renameSync, statSync, writeFileSync } from 'node:fs'
import { appendFile as fsAppendFile } from 'node:fs/promises'
import path from 'node:path'
import { isSourceKind, type SourceKind } from './recorderIpc.js'

export const RECORDINGS_DIR = 'media/recordings'
export const MANIFEST = 'recording.json'

export type ManifestSource = { kind: SourceKind; file: string; mime: string; startMs: number | null; /** Epoch ms at which the file's first sound was made (a voice). */ capturedAt?: number; bytes: number; endedEarly: boolean }
/** A voice recorded while the timeline plays: the frame it plays from, and when (epoch ms) it began to. */
export type Voice = { at: number; playedAt?: number }
export type Manifest = {
  version: 1
  id: string
  state: 'recording' | 'stopped' | 'done'
  startedAt: number
  utcOffsetMin: number
  sources: ManifestSource[]
  /** The sequence it was started for and whether it goes on the timeline (from the core's view); recovery places it
   * on that sequence. Absent in older manifests. */
  sequence?: string
  timeline?: boolean
  voice?: Voice
}

export type Placement = { sequence?: string; timeline?: boolean; voice?: Voice }

const num = (v: unknown): v is number => typeof v === 'number' && Number.isFinite(v)
/** The view's voice, or undefined when the recording is not one. */
export function voiceOf(view: Record<string, unknown> | null): Voice | undefined {
  const v = view?.voice as Partial<Record<keyof Voice, unknown>> | null | undefined
  if (!v || typeof v !== 'object' || !num(v.at)) return undefined
  return { at: v.at, ...(num(v.playedAt) ? { playedAt: v.playedAt } : {}) }
}

/** The view's sequence and timeline choice, for the manifest (only well-typed values). */
export function placementOf(view: Record<string, unknown> | null): Placement {
  const out: Placement = {}
  if (typeof view?.sequence === 'string' && view.sequence) out.sequence = view.sequence
  if (typeof view?.timeline === 'boolean') out.timeline = view.timeline
  const voice = voiceOf(view)
  if (voice) out.voice = voice
  return out
}

/** A folder name the core makes (`2026-12-09_14-32-05`, `-2`…): letters, digits, `_`, `-`, `.`; not `.` or `..`. */
const LEAF = /^[A-Za-z0-9_][A-Za-z0-9_.-]{0,127}$/

/** The absolute folder for a project-relative `media/recordings/<one folder>`; null for anything else. */
export function recordingDir(projectDir: string, rel: string): string | null {
  if (typeof projectDir !== 'string' || !path.isAbsolute(projectDir) || typeof rel !== 'string') return null
  const m = /^media\/recordings\/([^/\\]+)$/.exec(rel)
  const leaf = m?.[1]
  if (!leaf || !LEAF.test(leaf) || leaf.endsWith('.')) return null
  return path.join(projectDir, 'media', 'recordings', leaf)
}

/** The raw file's name the page uses for a kind: `<screen|sound|webcam|mic>.rec.<mkv|webm>`. */
const fileBase = (kind: SourceKind) => (kind === 'systemSound' ? 'sound' : kind)
const okFile = (kind: SourceKind, file: string) => file === `${fileBase(kind)}.rec.mkv` || file === `${fileBase(kind)}.rec.webm`

export type SourceFilesOptions = {
  /** Wall clock (ms) for the once-a-second manifest updates. */
  now?: () => number
  /** Appends bytes to a file (tests fail it to play a full disk). */
  appendFile?: (file: string, data: Uint8Array) => Promise<void>
}

type Source = ManifestSource & { path: string; tail: Promise<void>; error: unknown }

const BYTES_EVERY_MS = 1000
const RENAME_RETRY_MS = 30
/** Waits without returning to the event loop (a manifest write is small and rarely retried). */
const pause = (ms: number) => Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, ms)

/**
 * One recording's files: `open` each source, `append` its chunks (in order per source; a write error rejects, and
 * every later chunk of that source too: the recording stops and what was saved stays), `started` when its recorder
 * started, `finish` when it stopped (the manifest says `stopped`; the core then saves it).
 */
export class SourceFiles {
  private readonly sources: Source[] = []
  private readonly now: () => number
  private readonly append_: (file: string, data: Uint8Array) => Promise<void>
  private lastWrite = Number.NEGATIVE_INFINITY
  private state: Manifest['state'] = 'recording'
  /** finish was called: no more chunks. */
  private finishing = false

  constructor(
    readonly dir: string,
    private readonly info: { id: string; startedAt: number; utcOffsetMin: number } & Placement,
    opts: SourceFilesOptions = {},
  ) {
    this.now = opts.now ?? Date.now
    this.append_ = opts.appendFile ?? ((f, d) => fsAppendFile(f, d))
  }

  /** Why a source cannot be opened (a bad kind or name, or a kind already taken), or null. */
  private problem(kind: SourceKind, file: string, taken: readonly SourceKind[]): string | null {
    if (this.finishing) return 'this recording has finished'
    if (!isSourceKind(kind)) return `unknown source ${String(kind)}`
    if (typeof file !== 'string' || !okFile(kind, file)) return `bad file name for ${kind}: ${String(file)}`
    if (taken.includes(kind)) return `${kind} is already open`
    return null
  }

  /** Opens every source, after checking them all: one bad source opens none. */
  openAll(sources: readonly { kind: SourceKind; file: string; mime: string }[]): void {
    const taken = this.sources.map((s) => s.kind)
    for (const s of sources) {
      const why = this.problem(s.kind, s.file, taken)
      if (why) throw new Error(why)
      taken.push(s.kind)
    }
    for (const s of sources) this.open(s.kind, s.file, s.mime)
  }

  /** Creates the source's (empty) file and lists it in the manifest. Throws for a bad kind or name, or a second open. */
  open(kind: SourceKind, file: string, mime: string): void {
    const why = this.problem(kind, file, this.sources.map((s) => s.kind))
    if (why) throw new Error(why)
    mkdirSync(this.dir, { recursive: true })
    const p = path.join(this.dir, file)
    writeFileSync(p, new Uint8Array(0), { flag: 'a' })
    this.sources.push({ kind, file, mime: String(mime), startMs: null, bytes: statSync(p).size, endedEarly: false, path: p, tail: Promise.resolve(), error: null })
    this.writeManifest()
  }

  /** Appends one chunk after the source's earlier ones. */
  append(kind: SourceKind, chunk: Uint8Array): Promise<void> {
    const s = this.sources.find((x) => x.kind === kind)
    if (!s) return Promise.reject(new Error(`${String(kind)} is not open`))
    if (this.finishing) return Promise.reject(new Error('this recording has finished'))
    const run = s.tail.then(async () => {
      if (s.error) throw s.error
      try {
        await this.append_(s.path, chunk)
      } catch (e) {
        s.error = e
        // What reached the disk before the error is kept and counted.
        try {
          s.bytes = statSync(s.path).size
        } catch {
          /* the count stays at the last good chunk */
        }
        this.tryWriteManifest()
        throw e
      }
      s.bytes += chunk.byteLength
      if (this.now() - this.lastWrite >= BYTES_EVERY_MS) this.tryWriteManifest()
    })
    s.tail = run.catch(() => undefined)
    return run
  }

  /** The source's recorder start time on the recorder's clock (ms). */
  started(kind: SourceKind, startMs: number, capturedAt?: number): void {
    const s = this.sources.find((x) => x.kind === kind)
    if (!s || typeof startMs !== 'number' || !Number.isFinite(startMs)) return
    s.startMs = startMs
    if (num(capturedAt)) s.capturedAt = capturedAt
    this.tryWriteManifest()
  }

  /** The recording these are the files of. */
  get id(): string {
    return this.info.id
  }

  /** The timeline began to play for this voice: the manifest says when, so its place outlives a crash. */
  played(voice: Voice | undefined): void {
    if (!voice || !this.info.voice || voice.playedAt === undefined || this.info.voice.playedAt === voice.playedAt) return
    this.info.voice = { ...this.info.voice, playedAt: voice.playedAt }
    this.tryWriteManifest()
  }

  /** After the last chunk: waits for the writes, marks the sources that ended early, and says `stopped`. */
  async finish(endedEarly: Record<string, boolean>): Promise<void> {
    this.finishing = true
    await Promise.all(this.sources.map((s) => s.tail))
    this.state = 'stopped'
    for (const s of this.sources) s.endedEarly = endedEarly?.[s.kind] === true
    this.writeManifest()
  }

  manifest(): Manifest {
    return {
      version: 1,
      id: this.info.id,
      state: this.state,
      startedAt: this.info.startedAt,
      utcOffsetMin: this.info.utcOffsetMin,
      sources: this.sources.map(({ kind, file, mime, startMs, capturedAt, bytes, endedEarly }) => ({ kind, file, mime, startMs, ...(capturedAt === undefined ? {} : { capturedAt }), bytes, endedEarly })),
      ...(this.info.sequence === undefined ? {} : { sequence: this.info.sequence }),
      ...(this.info.timeline === undefined ? {} : { timeline: this.info.timeline }),
      ...(this.info.voice === undefined ? {} : { voice: this.info.voice }),
    }
  }

  /** `recording.json.tmp`, then renamed over `recording.json` (as the core writes it). */
  private writeManifest(): void {
    const target = path.join(this.dir, MANIFEST)
    const tmp = `${target}.tmp`
    writeFileSync(tmp, JSON.stringify(this.manifest(), null, 2))
    this.lastWrite = this.now()
    for (let i = 0; ; i++) {
      try {
        renameSync(tmp, target)
        return
      } catch (e) {
        // Windows: a reader (the core, an antivirus) can hold the target for a moment.
        if (i >= 4) throw e
        pause(RENAME_RETRY_MS)
      }
    }
  }

  /** A manifest update while recording: one that fails is retried by the next. */
  private tryWriteManifest(): void {
    try {
      this.writeManifest()
    } catch {
      /* the next update or finish writes it */
    }
  }
}

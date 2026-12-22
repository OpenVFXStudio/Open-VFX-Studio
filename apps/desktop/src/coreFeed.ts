// What the shell itself hears from the core, for closing (closing.ts) and notifications (notifier.ts): the page may
// hang, reload or be closed, so the shell does not ask it. All jobs on each connection (what ended while there was
// none is in them), then every job event; what runs (GET /api/work) again when an event may have changed it. Pure here
// (fetch, WebSocket and timers are passed in).
import type { Work } from './closing.js'
import type { Job } from './notify.js'
import { BACKOFF_FIRST_MS, BACKOFF_MAX_MS, type LinkFetch, type LinkSession, type LinkSocket } from './recorderLink.js'

/** A burst of events asks the core once. */
export const WORK_EVERY_MS = 300
/** The events after which something else may run, or an agent may wait for an answer. */
const MOVES_WORK = new Set(['job', 'agent_work', 'agents', 'chat', 'control', 'model_approvals', 'recording'])

export type FeedDeps = {
  fetch: LinkFetch
  connect: (url: string) => LinkSocket
  setTimer: (fn: () => void, ms: number) => unknown
  clearTimer: (t: unknown) => void
  /** Every job the core has, on each connection; `core` tells one core from another. */
  onJobs: (jobs: Job[], core: string) => void
  onJob: (job: Job) => void
  onWork: (work: Work) => void
}

export class CoreFeed {
  private session: LinkSession | null = null
  private socket: LinkSocket | null = null
  private retryTimer: unknown = null
  private workTimer: unknown = null
  private backoff = BACKOFF_FIRST_MS
  /** Bumped on every connection: what an older one still says is not heard. */
  private gen = 0

  constructor(private readonly d: FeedDeps) {}

  setSession(s: LinkSession): void {
    if (this.session?.port === s.port && this.session.token === s.token) return
    this.session = { port: s.port, token: s.token }
    this.backoff = BACKOFF_FIRST_MS
    this.connect()
  }

  close(): void {
    this.session = null
    this.drop()
  }

  /** What runs now; null when the core does not answer. */
  async work(): Promise<Work | null> {
    return (await this.get('/api/work')) as Work | null
  }

  private async get(path: string): Promise<unknown> {
    const s = this.session
    if (!s) return null
    try {
      const r = await this.d.fetch(`http://127.0.0.1:${s.port}${path}`, { method: 'GET', headers: { Authorization: `Bearer ${s.token}` } })
      return r.ok ? (JSON.parse(await r.text()) as unknown) : null
    } catch {
      return null
    }
  }

  private drop(): void {
    this.gen++
    if (this.retryTimer !== null) this.d.clearTimer(this.retryTimer)
    if (this.workTimer !== null) this.d.clearTimer(this.workTimer)
    this.retryTimer = this.workTimer = null
    const old = this.socket
    this.socket = null
    if (!old) return
    old.onopen = old.onmessage = old.onclose = old.onerror = null
    try {
      old.close()
    } catch {
      /* already closed */
    }
  }

  private connect(): void {
    this.drop()
    const s = this.session
    if (!s) return
    const gen = this.gen
    let ws: LinkSocket
    try {
      ws = this.d.connect(`ws://127.0.0.1:${s.port}/api/events?token=${encodeURIComponent(s.token)}`)
    } catch {
      return this.retry()
    }
    this.socket = ws
    ws.onopen = () => {
      if (gen !== this.gen) return
      this.backoff = BACKOFF_FIRST_MS
      void this.get('/api/jobs').then((v) => {
        if (gen !== this.gen) return
        const jobs = (v as { jobs?: Job[] } | null)?.jobs
        if (!Array.isArray(jobs)) return this.retry()
        this.d.onJobs(jobs, s.token)
        return this.readWork(gen)
      })
    }
    ws.onmessage = (ev) => {
      if (gen !== this.gen || typeof ev.data !== 'string') return
      let e: { type?: unknown; job?: Job } | null
      try {
        e = JSON.parse(ev.data) as typeof e
      } catch {
        return
      }
      if (e?.type === 'job' && e.job) this.d.onJob(e.job)
      if (typeof e?.type === 'string' && MOVES_WORK.has(e.type) && this.workTimer === null)
        this.workTimer = this.d.setTimer(() => {
          this.workTimer = null
          void this.readWork(gen)
        }, WORK_EVERY_MS)
    }
    ws.onclose = ws.onerror = () => {
      if (gen === this.gen) this.retry()
    }
  }

  private async readWork(gen: number): Promise<void> {
    const w = await this.work()
    if (w && gen === this.gen) this.d.onWork(w)
  }

  private retry(): void {
    this.drop()
    const wait = this.backoff
    this.backoff = Math.min(wait * 2, BACKOFF_MAX_MS)
    this.retryTimer = this.d.setTimer(() => {
      this.retryTimer = null
      this.connect()
    }, wait)
  }
}

// Which notifications come of the work, and when (the decisions are in notify.ts). A render, an install and a waiting
// agent say so at once. Things made with AI are gathered until none runs or waits (an agent may be about to ask for the
// next), so a row of them is one notification; an agent that finishes takes that with it. Nothing is said twice, nor of
// what had ended before OVS heard of this core. What may not be shown when it is due is dropped, never kept for later.
import type { Work } from './closing.js'
import { allowed, groupOf, modelOf, type Job, type Kind, type Note, type NotifySettings } from './notify.js'

/** Work that took less says nothing: the user is still looking. */
export const SHORT_MS = 10_000
/** After the last generation of a row, and after an in-app agent's turn: the next may begin. */
export const MADE_SETTLE_MS = 4000
/** An agent from outside opens one run after another. */
export const AGENT_SETTLE_MS = 15_000
/** An agent still at work holds what was made for this long at most. */
export const HOLD_MS = 5 * 60_000

export type NotifierDeps = {
  now: () => number
  /** OVS is the window in front. */
  inFront: () => boolean
  settings: () => NotifySettings
  show: (n: Note) => void
  setTimer: (fn: () => void, ms: number) => unknown
  clearTimer: (t: unknown) => void
}

type Agent = { name: string; from: number; seen: number; outside: boolean; failed: boolean; timer: unknown }
type Row = { made: number; failed: number; models: Set<string>; from: number; to: number; held: number }

const ms = (iso: string | null | undefined, other: number): number => {
  const t = Date.parse(iso ?? '')
  return Number.isFinite(t) ? t : other
}
const fileOf = (j: Job): { outFile?: unknown; seconds?: unknown } => (j.result && typeof j.result === 'object' ? j.result : {})

export class Notifier {
  private core: string | null = null
  private ended = new Set<string>()
  /** The generations and chains that run or wait. */
  private live = new Set<string>()
  private row: Row | null = null
  private rowTimer: unknown = null
  private agents = new Map<string, Agent>()
  /** Questions that wait; null until the core has said once. */
  private asks: number | null = null

  constructor(private readonly d: NotifierDeps) {}

  /** Every job of the core, on each connection to it. */
  jobs(jobs: Job[], core: string): void {
    if (core !== this.core) {
      this.core = core
      this.ended = new Set(jobs.filter((j) => j.endedAt).map((j) => j.id))
      this.live.clear()
      this.dropRow()
      for (const a of this.agents.values()) this.stopAgent(a)
      this.agents.clear()
      this.asks = null
    }
    for (const j of jobs) this.job(j)
  }

  job(j: Job): void {
    const group = groupOf(j.kind)
    if (!group || this.ended.has(j.id)) return
    const gathers = group === 'made' || group === 'chain'
    if (j.state === 'queued' || j.state === 'running') {
      if (gathers) {
        this.live.add(j.id)
        this.stopRowTimer()
      }
      return
    }
    this.ended.add(j.id)
    this.live.delete(j.id)
    const to = ms(j.endedAt, this.d.now())
    const from = ms(j.createdAt, to)
    if (gathers) {
      if (j.state !== 'cancelled') this.gather(j, group === 'chain', from, to)
      return this.rowSoon()
    }
    if (j.state === 'cancelled' || to - from < SHORT_MS) return
    const name = j.subject ?? j.label
    const error = j.error ?? ''
    if (group === 'renders') {
      const r = fileOf(j)
      this.show(
        'renders',
        j.state === 'failed'
          ? { what: 'renderFailed', name, error }
          : { what: 'renderDone', name, seconds: typeof r.seconds === 'number' ? r.seconds : null, tookMs: to - from, file: typeof r.outFile === 'string' ? r.outFile : null },
      )
    } else this.show('installs', j.state === 'failed' ? { what: 'installFailed', name, error } : { what: 'installDone', name, tookMs: to - from })
  }

  /** What runs (closing.ts): the agents at work and the questions that wait. */
  work(w: Work): void {
    const now = this.d.now()
    const at = new Map(w.pieces.filter((p) => p.kind === 'agent').map((p) => [p.id, p]))
    for (const [id, p] of at) {
      const a = this.agents.get(id)
      if (a) {
        this.stopAgent(a)
        Object.assign(a, { timer: null, seen: now, failed: false })
      } else this.agents.set(id, { name: p.name ?? p.label, from: now, seen: now, outside: p.fate === 'agentOutside', failed: false, timer: null })
    }
    for (const [id, a] of this.agents) {
      if (at.has(id) || a.timer !== null) continue
      if (w.stopped) {
        this.agents.delete(id)
        this.rowSoon()
        continue
      }
      a.seen = now
      a.failed = !a.outside && w.agentFailed
      a.timer = this.d.setTimer(() => this.agentEnded(id, a), a.outside ? AGENT_SETTLE_MS : MADE_SETTLE_MS)
    }
    if (this.asks === 0 && w.asks > 0) {
      const one = [...at.values()].find((p) => p.fate === 'agentStops') ?? (at.size === 1 ? [...at.values()][0] : undefined)
      this.show('agent', { what: 'agentAsks', name: one?.name ?? null })
    }
    this.asks = w.asks
  }

  private stopAgent(a: Agent): void {
    if (a.timer !== null) this.d.clearTimer(a.timer)
    a.timer = null
  }

  private agentEnded(id: string, a: Agent): void {
    this.agents.delete(id)
    const { made, failed } = this.row ?? { made: 0, failed: 0 }
    const long = a.seen - a.from >= SHORT_MS
    const done = long && this.live.size === 0
    if (long && this.show('agent', a.failed ? { what: 'agentFailed', name: a.name } : { what: 'agentDone', name: a.name, made: done ? made : 0, failed: done ? failed : 0 }) && done && !a.failed) return this.dropRow()
    this.rowSoon()
  }

  private gather(j: Job, chain: boolean, from: number, to: number): void {
    // A chain that ended well is its steps; one that failed counts when none of its steps did (a step was refused).
    if (chain && (j.state === 'done' || this.row?.failed)) return
    const r = (this.row ??= { made: 0, failed: 0, models: new Set(), from, to, held: this.d.now() })
    if (j.state === 'failed') r.failed++
    else r.made++
    const model = modelOf(j)
    if (model) r.models.add(model)
    r.from = Math.min(r.from, from)
    r.to = Math.max(r.to, to)
  }

  /** Says what was made once nothing more comes: after a moment, or while an agent works, when it has been held long. */
  private rowSoon(): void {
    const r = this.row
    this.stopRowTimer()
    if (!r || this.live.size > 0) return
    const wait = this.agents.size > 0 ? Math.max(MADE_SETTLE_MS, r.held + HOLD_MS - this.d.now()) : MADE_SETTLE_MS
    this.rowTimer = this.d.setTimer(() => {
      this.rowTimer = null
      this.dropRow()
      if (r.to - r.from >= SHORT_MS) this.show('made', { what: 'made', made: r.made, failed: r.failed, models: [...r.models] })
    }, wait)
  }

  private stopRowTimer(): void {
    if (this.rowTimer !== null) this.d.clearTimer(this.rowTimer)
    this.rowTimer = null
  }

  private dropRow(): void {
    this.stopRowTimer()
    this.row = null
  }

  /** Shows it if it may be shown now; true also when only the moment was wrong (OVS in front, a mute): it was dealt
   *  with. False when this kind is off, so another kind may say it. */
  private show(kind: Kind, n: Note): boolean {
    const s = this.d.settings()
    if (allowed(s, kind, this.d.now(), this.d.inFront())) this.d.show(n)
    return s[kind]
  }
}

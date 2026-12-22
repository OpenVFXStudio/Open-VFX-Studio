// Closing OVS while work runs (spec: closing and notifications). The window's close button, a quit and Restart to update
// all come here: nothing runs, it closes at once; work runs or waits, one question names it and says what closing does
// to it (the core knows: GET /api/work). Close when done keeps the window open until nothing runs or waits; work that
// failed on the way keeps it open and is named. Pure here (the core, the page, the dialogs and timers are passed in).

/** main → the page: what to show (CloseView). */
export const CLOSE_STATE_CHANNEL = 'ovs:close-state'
/** The page asks once as it loads (a page that was loaded again while the question or the wait was on). */
export const CLOSE_GET_CHANNEL = 'ovs:close-get'
/** The page's answers (CloseAnswer). */
export const CLOSE_ANSWER_CHANNEL = 'ovs:close-answer'

/** What a clean close does to a piece of work: crates/ovs-core/src/work.rs says it, the page puts it in words. */
export type Fate = 'goesOn' | 'lost' | 'filesKept' | 'startsOver' | 'byItself' | 'agentStops' | 'agentOutside' | 'restNotMade'
/** Whether the work so far is gone then (the others go on later, or keep what they made). */
export const loses = (f: Fate): boolean => f === 'lost' || f === 'startsOver' || f === 'restNotMade'
export type Piece = { id: string; kind: string; name: string | null; label: string; waiting: boolean; progress: number; etaSec: number | null; fate: Fate }
export type Failed = { id: string; kind: string; name: string | null; label: string }
/** `GET /api/work`. */
export type Work = { pieces: Piece[]; asks: number; recording: boolean; stopped: boolean; agentFailed: boolean; failed: Failed[] }

export type CloseWhy = 'close' | 'update'
export type CloseView =
  | { kind: 'idle' }
  /** The question. `pieces` follows the work; empty once it has ended meanwhile. `waiting`: Close when done was on. */
  | { kind: 'asking'; why: CloseWhy; pieces: Piece[]; waiting: boolean }
  | { kind: 'waiting'; why: CloseWhy }
  /** Close when done did not close: this failed (nothing named: the core itself stopped). */
  | { kind: 'stayed'; why: CloseWhy; failed: Failed[] }
/** `seen`: the page shows the question. `open`: Keep open, or the strip put away. */
export type CloseAnswer = 'seen' | 'keep' | 'whenDone' | 'now' | 'open'
const ANSWERS: readonly CloseAnswer[] = ['seen', 'keep', 'whenDone', 'now', 'open']
export const closeAnswer = (v: unknown): CloseAnswer | null => (ANSWERS.includes(v as CloseAnswer) ? (v as CloseAnswer) : null)

/** A page that has not shown the question by then hangs: a system dialog asks instead. */
export const ACK_MS = 2000
/** Nothing has run for this long: done (the next step of an agent or a chain begins within it). */
export const SETTLE_MS = 3000
/** While it waits, the core is also asked this often: an event can be lost with the connection. */
export const POLL_MS = 5000

export type ClosingDeps = {
  /** Whether closing stops the core: one that ran before this window goes on without it, and so does its work. */
  owned: () => boolean
  /** What runs now, or null when the core does not answer (in about a second). */
  work: () => Promise<Work | null>
  /** The recording's own question first, then its save. False: keep recording, so nothing closes. */
  recording: () => Promise<boolean>
  tell: (v: CloseView) => void
  /** Brings the window forward for a question. */
  show: () => void
  systemAsk: (why: CloseWhy, pieces: Piece[], signal: AbortSignal) => Promise<CloseAnswer>
  /** Closes (or installs the update): final() is true from here on. */
  go: (why: CloseWhy) => void
  setTimer: (fn: () => void, ms: number) => unknown
  clearTimer: (t: unknown) => void
}

export class Closing {
  private state: CloseView = { kind: 'idle' }
  private done = false
  private checking = false
  /** What runs, last heard of. */
  private last: Work | null = null
  /** The failures there were when the question was asked: only new ones keep OVS open. */
  private old = new Set<string>()
  /** The in-app agent, while it is at work under a question or a wait. */
  private agent: Piece | null = null
  private system: AbortController | null = null
  private ack: unknown = null
  private settle: unknown = null
  private poll: unknown = null

  constructor(private readonly d: ClosingDeps) {}

  view(): CloseView {
    return this.state
  }

  /** Closing goes ahead: nothing asks any more. */
  final(): boolean {
    return this.done
  }

  /** The user closes the window, quits, or restarts to update. */
  async request(why: CloseWhy): Promise<void> {
    if (this.done || this.checking) return
    this.checking = true
    try {
      if (!(await this.d.recording()) || this.done) return
      const work = this.d.owned() ? ((await this.d.work()) ?? this.last) : null
      if (this.done) return
      if (work) this.last = work
      if (!work || work.pieces.length === 0) return this.leave(why)
      this.ask(why, work)
    } finally {
      this.checking = false
    }
  }

  private ask(why: CloseWhy, work: Work): void {
    this.d.show()
    if (this.system) return // it is asking already
    const was = this.state
    if (was.kind === 'idle' || was.kind === 'stayed') {
      this.old = new Set(work.failed.map((f) => f.id))
      this.agent = null
    }
    this.watchAgent(work)
    this.set({ kind: 'asking', why, pieces: work.pieces, waiting: was.kind === 'waiting' || (was.kind === 'asking' && was.waiting) })
    this.stop('ack')
    this.ack = this.d.setTimer(() => this.askBySystem(), ACK_MS)
  }

  private askBySystem(): void {
    const v = this.state
    if (v.kind !== 'asking' || this.system) return
    const c = (this.system = new AbortController())
    // A page that wakes up later finds the question already taken back.
    this.d.tell({ kind: 'idle' })
    void this.d.systemAsk(v.why, v.pieces, c.signal).then((a) => {
      if (this.system !== c) return
      this.system = null
      this.answer(a)
    })
  }

  /** The page's (or the system dialog's) answer. */
  answer(a: CloseAnswer): void {
    const v = this.state
    if (this.done || v.kind === 'idle') return
    this.stop('ack')
    if (a === 'seen') return
    this.system?.abort()
    this.system = null
    if (a === 'now') return this.leave(v.why)
    if (a === 'open') return this.idle()
    if (v.kind !== 'asking') return
    if (a === 'whenDone' || v.waiting) {
      this.set({ kind: 'waiting', why: v.why })
      this.schedulePoll()
      if (this.last) this.waitOn(this.last)
    } else this.idle()
  }

  /** What runs has changed (or was asked again). */
  workChanged(work: Work): void {
    this.last = work
    const v = this.state
    if (this.done) return
    if (v.kind === 'asking') {
      this.watchAgent(work)
      this.state = { ...v, pieces: work.pieces }
      if (!this.system) this.d.tell(this.state)
    } else if (v.kind === 'waiting') this.waitOn(work)
  }

  /** The core stopped by itself (it is started again): what it ran is gone, so "when done" does not come. */
  coreLost(): void {
    this.last = null
    const v = this.state
    if (this.done || v.kind === 'idle' || v.kind === 'stayed') return
    this.stopAll()
    if (v.kind === 'waiting' || v.waiting) this.set({ kind: 'stayed', why: v.why, failed: [] })
    else this.set({ kind: 'idle' })
  }

  /** It went ahead, and OVS is still here (the update did not install): closing asks again from now on. */
  notGone(): void {
    this.done = false
    this.idle()
  }

  /** A quit nothing may hold (Windows shuts down, the core will not start). */
  force(): void {
    this.done = true
    this.stopAll()
  }

  private waitOn(work: Work): void {
    const v = this.state
    if (v.kind !== 'waiting') return
    const failed: Failed[] = work.failed.filter((f) => !this.old.has(f.id))
    const was = this.agent
    this.watchAgent(work)
    if (was && !this.agent && work.agentFailed && !work.stopped) failed.push({ id: was.id, kind: was.kind, name: was.name, label: was.label })
    if (failed.length) {
      this.stopAll()
      return this.set({ kind: 'stayed', why: v.why, failed })
    }
    if (work.pieces.length || work.recording) return this.stop('settle')
    this.settle ??= this.d.setTimer(() => void this.settled(), SETTLE_MS)
  }

  private async settled(): Promise<void> {
    const work = await this.d.work()
    if (this.done || this.state.kind !== 'waiting' || this.settle === null) return
    this.settle = null
    // A core that does not answer is not one that is done: the poll asks again.
    if (!work) return
    this.last = work
    if (work.pieces.length || work.recording || work.failed.some((f) => !this.old.has(f.id))) return this.waitOn(work)
    this.leave(this.state.why)
  }

  private schedulePoll(): void {
    this.stop('poll')
    this.poll = this.d.setTimer(() => {
      void this.d.work().then((w) => {
        if (this.done || this.state.kind !== 'waiting') return
        if (w) this.workChanged(w)
        if (this.state.kind === 'waiting') this.schedulePoll()
      })
    }, POLL_MS)
  }

  private watchAgent(work: Work): void {
    this.agent = work.pieces.find((p) => p.fate === 'agentStops') ?? null
  }

  private leave(why: CloseWhy): void {
    this.done = true
    this.stopAll()
    this.d.go(why)
  }

  private idle(): void {
    this.stopAll()
    this.set({ kind: 'idle' })
  }

  private set(v: CloseView): void {
    this.state = v
    this.d.tell(v)
  }

  private stop(t: 'ack' | 'settle' | 'poll'): void {
    if (this[t] !== null) this.d.clearTimer(this[t])
    this[t] = null
  }

  private stopAll(): void {
    this.stop('ack')
    this.stop('settle')
    this.stop('poll')
    this.system?.abort()
    this.system = null
  }
}

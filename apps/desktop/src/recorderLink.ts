// The recorder's connection to the core, held by the shell's main process (recording: controller ruling on Task 8). The
// recorder page never talks to the core itself: a restarted core listens on a new port (`--port 0`), and the page must
// keep capturing at its old origin. So main registers the recorder (its key never reaches a renderer), keeps the event
// WebSocket (hello with the key), forwards the recorder's events to the page, makes the page's HTTP calls with the
// current session and the key (only recording paths), and after a core restart registers again and adopts the running
// recording. Pure here (fetch, WebSocket and timers are passed in) so it is testable.
import { phaseOf, type RecError } from './recorderIpc.js'

export type LinkSession = { port: number; token: string }

/** The part of a fetch Response the link reads. */
export type LinkResponse = { ok: boolean; status: number; text(): Promise<string> }
export type LinkFetch = (url: string, init: { method: string; headers: Record<string, string>; body?: string }) => Promise<LinkResponse>

/** A browser-style WebSocket (Node 22's global one in Electron's main). */
export type LinkSocket = {
  send(text: string): void
  close(): void
  onopen: (() => void) | null
  onmessage: ((ev: { data: unknown }) => void) | null
  onclose: (() => void) | null
  onerror: (() => void) | null
}

export type LinkDeps = {
  fetch: LinkFetch
  connect: (url: string) => LinkSocket
  setTimer: (fn: () => void, ms: number) => unknown
  clearTimer: (t: unknown) => void
  /** A `recording` or `recorder_command` event, or the link's own `core_restarted` (see RestartEvent), for the page. */
  onEvent: (ev: Record<string, unknown>) => void
  /** Wall clock, ms (default Date.now): how long reopening the project took. */
  now?: () => number
}

/**
 * What a core restart meant for the recording the old core had (sent to the page as an event):
 * - `adopted` (it was recording or paused): the new core's adopt answered (`ok`, `status`, `body`); the page keeps
 *   capturing;
 * - `cancel` (it was counting down): the new core does not know it, so no capture may start; the page drops it;
 * - `recovery` (it was saving): its files say `stopped` and the new core offers them in recovery; the page shows the
 *   failed state with `error`.
 */
export type RestartEvent =
  | { type: 'core_restarted'; outcome: 'adopted'; recording: Record<string, unknown>; ok: boolean; status: number; body: unknown }
  | { type: 'core_restarted'; outcome: 'cancel'; recording: Record<string, unknown> }
  | { type: 'core_restarted'; outcome: 'recovery'; recording: Record<string, unknown>; error: RecError }

export const RESTARTED_WHILE_SAVING: RecError = {
  code: 'CoreRestarted',
  message: 'OVS restarted while saving the recording. It is offered in recovery: put it on the timeline from there.',
}

/** What the page gets back from a core call. */
export type CoreReply = { ok: boolean; status: number; body: unknown }

export const KEY_HEADER = 'X-OVS-Recorder'
export const BACKOFF_FIRST_MS = 500
export const BACKOFF_MAX_MS = 8000
/** A registration must say hello within 10 s (the core's LAPSE_MS); one older than this is made again before it does. */
export const REGISTRATION_FRESH_MS = 8000

const SEGMENT = /^[A-Za-z0-9._~-]+$/

/**
 * Whether the page may make this call through the shell: GET/POST under /api/recorder and /api/recordings (not
 * register: the shell holds the only key), and GET /api/project. Plain segments only (no `..`, `%`, query or `//`).
 */
export function corePathAllowed(method: string, path: string): boolean {
  if (typeof method !== 'string' || typeof path !== 'string') return false
  if (method !== 'GET' && method !== 'POST') return false
  if (path === '/api/project') return method === 'GET'
  const parts = path.split('/')
  if (parts[0] !== '' || parts[1] !== 'api' || (parts[2] !== 'recorder' && parts[2] !== 'recordings')) return false
  const rest = parts.slice(3)
  if (rest.some((s) => !SEGMENT.test(s) || s === '.' || s === '..')) return false
  return !(parts[2] === 'recorder' && rest[0] === 'register')
}

const parse = (text: string): unknown => {
  if (!text) return null
  try {
    return JSON.parse(text)
  } catch {
    return text
  }
}

/** The recorder's registration, event connection and HTTP calls to the core. */
export class RecorderLink {
  private session: LinkSession | null = null
  private key: string | null = null
  private socket: LinkSocket | null = null
  private timer: unknown = null
  /** Bumped on every (re)connect and on close: callbacks of an older connection are ignored. */
  private gen = 0
  private backoff = BACKOFF_FIRST_MS
  private closed = false
  private open = false
  private last: Record<string, unknown> | null = null
  /** The live recording of the core that went away, to adopt on the new one. */
  private toAdopt: Record<string, unknown> | null = null
  /** Until the adopt has answered, the new core's `recording` events (its first says "none") wait here (the latest). */
  private holding = false
  private held: Record<string, unknown> | null = null
  /** A connection to the current core has opened before: the next open is a reconnect to the same core. */
  private openedOnce = false
  /** Run before registering on a new core (main reopens the project, so the recording adopted next belongs to it). */
  private prepare: (() => Promise<unknown>) | null = null
  /** The `live` the core was last told (JSON), on the open connection. */
  private sentLive: string | null = null

  constructor(private readonly deps: LinkDeps) {}

  /** The last `recording` view the core sent (null for none). */
  lastRecording(): Record<string, unknown> | null {
    return this.last
  }

  /**
   * What this recorder is capturing, for the core: the recording to adopt after a restart, else the last view while it
   * counts down, records, is paused or saves (files may be open); null otherwise. The core's recovery leaves exactly that
   * folder alone (an idle recorder holds none: a recording cut off by a crash is offered).
   */
  live(): { id: string; dir: string } | null {
    const v = this.toAdopt ?? this.last
    const phase = phaseOf(v?.phase)
    if (!v || typeof v.id !== 'string' || typeof v.dir !== 'string') return null
    return phase === 'countdown' || phase === 'recording' || phase === 'paused' || phase === 'saving' ? { id: v.id, dir: v.dir } : null
  }

  /** Whether the link is registered and its event connection is open. */
  connected(): boolean {
    return this.open
  }

  /** The core's address and token: the first one connects; a new one (a restarted core) runs `prepare` (reopening the
   * project; a failure is ignored), then registers again and adopts the running recording. The same one again does
   * nothing. */
  setSession(s: LinkSession, prepare?: () => Promise<unknown>): void {
    if (this.closed) return
    const prev = this.session
    if (prev && prev.port === s.port && prev.token === s.token) return
    this.session = { port: s.port, token: s.token }
    this.toAdopt = null
    this.holding = false
    this.held = null
    this.openedOnce = false
    const last = this.last
    if (prev && last) {
      // The core adopts only a recording that is capturing; a countdown never started and a save is left to recovery.
      const phase = phaseOf(last.phase)
      if (phase === 'recording' || phase === 'paused') {
        this.toAdopt = last
        this.holding = true
        this.held = null
      }
      else if (phase === 'countdown') this.deps.onEvent({ type: 'core_restarted', outcome: 'cancel', recording: last } satisfies RestartEvent)
      else if (phase === 'saving') this.deps.onEvent({ type: 'core_restarted', outcome: 'recovery', recording: last, error: RESTARTED_WHILE_SAVING } satisfies RestartEvent)
    }
    this.prepare = prepare ?? null
    this.backoff = BACKOFF_FIRST_MS
    void this.connect()
  }

  /** Stops: no more reconnects (the core unregisters the recorder when the connection closes). */
  close(): void {
    this.closed = true
    this.gen++
    this.drop()
  }

  /** A call to the core for the page, with the current session and the key; refused outside `corePathAllowed`. */
  async request(method: string, path: string, body?: unknown): Promise<CoreReply> {
    if (!corePathAllowed(method, path)) throw { code: 'Forbidden', message: `The recorder may not call ${String(method)} ${String(path)}.` } satisfies RecError
    return this.call(method, path, body, true)
  }

  /** A call with the key (the shell's own: the studio's start and answer). */
  async keyed(method: 'GET' | 'POST', path: string, body?: unknown): Promise<CoreReply> {
    return this.call(method, path, body, true)
  }

  private async call(method: string, path: string, body: unknown, withKey: boolean): Promise<CoreReply> {
    const s = this.session
    if (!s) return { ok: false, status: 0, body: { error: 'NoCore', message: 'The core is not running.' } }
    const headers: Record<string, string> = { Authorization: `Bearer ${s.token}` }
    if (withKey && this.key) headers[KEY_HEADER] = this.key
    if (body !== undefined) headers['Content-Type'] = 'application/json'
    try {
      const res = await this.deps.fetch(`http://127.0.0.1:${s.port}${path}`, { method, headers, ...(body === undefined ? {} : { body: JSON.stringify(body) }) })
      return { ok: res.ok, status: res.status, body: parse(await res.text()) }
    } catch (e) {
      return { ok: false, status: 0, body: { error: 'NoCore', message: e instanceof Error ? e.message : String(e) } }
    }
  }

  private drop(): void {
    if (this.timer !== null) this.deps.clearTimer(this.timer)
    this.timer = null
    const old = this.socket
    this.socket = null
    this.key = null
    this.open = false
    if (old) {
      old.onopen = old.onmessage = old.onclose = old.onerror = null
      try {
        old.close()
      } catch {
        /* already closed */
      }
    }
  }

  /** Registers, opens the event connection and says hello; adopts the old core's recording once connected. */
  private async connect(): Promise<void> {
    const gen = ++this.gen
    this.drop()
    const s = this.session
    if (!s || this.closed) return
    const prepare = this.prepare
    const register = async (): Promise<string | null> => {
      const reg = await this.call('POST', '/api/recorder/register', {}, false)
      const key = (reg.body as { key?: unknown } | null)?.key
      return reg.ok && typeof key === 'string' ? key : null
    }
    // Registered before the project is reopened: until this recorder says hello (with what it captures), the new core
    // holds back every folder still `recording` from recovery, which the studio asks for as the project opens.
    let key = await register()
    if (gen !== this.gen) return
    if (!key) return this.retry(gen) // `prepare` stays for the next try
    this.prepare = null
    if (prepare) {
      const now = this.deps.now ?? Date.now
      const t0 = now()
      try {
        await prepare()
      } catch {
        /* adopt anyway: the recording then fails or is recovered on its own */
      }
      if (gen !== this.gen) return
      // Too old to say hello in time: register again.
      if (now() - t0 > REGISTRATION_FRESH_MS) {
        key = await register()
        if (gen !== this.gen) return
        if (!key) return this.retry(gen)
      }
    }
    this.key = key
    let ws: LinkSocket
    try {
      ws = this.deps.connect(`ws://127.0.0.1:${s.port}/api/events?token=${encodeURIComponent(s.token)}`)
    } catch {
      return this.retry(gen)
    }
    this.socket = ws
    ws.onopen = () => {
      if (gen !== this.gen) return
      const live = this.live()
      ws.send(JSON.stringify({ type: 'hello', role: 'recorder', key, live }))
      this.sentLive = JSON.stringify(live)
      this.open = true
      this.backoff = BACKOFF_FIRST_MS
      const reconnect = this.openedOnce
      this.openedOnce = true
      const adopt = this.toAdopt
      this.toAdopt = null
      // The same core after a dropped connection: it unregistered the recorder and fails a recording nobody captures
      // after a while, so a live one is adopted again (the same id is a reconnect to the core); the page needs no word.
      const phase = phaseOf(this.last?.phase)
      if (!adopt && reconnect && this.last && (phase === 'recording' || phase === 'paused'))
        void this.call('POST', '/api/recorder/adopt', { recording: this.last }, true)
      if (adopt)
        void this.call('POST', '/api/recorder/adopt', { recording: adopt }, true).then((r) => {
          if (this.closed) return
          this.deps.onEvent({ type: 'core_restarted', outcome: 'adopted', recording: adopt, ...r } satisfies RestartEvent)
          // Then the latest view the new core sent meanwhile.
          this.holding = false
          const held = this.held
          this.held = null
          if (held) this.forwardRecording(held)
        })
    }
    ws.onmessage = (ev) => {
      if (gen !== this.gen || typeof ev.data !== 'string') return
      let m: unknown
      try {
        m = JSON.parse(ev.data)
      } catch {
        return
      }
      const e = m as Record<string, unknown> | null
      if (!e || typeof e !== 'object') return
      if (e.type === 'recording') {
        if (this.holding) this.held = e
        else this.forwardRecording(e)
      } else if (e.type === 'recorder_command') {
        this.deps.onEvent(e)
      }
    }
    ws.onclose = () => {
      if (gen === this.gen) this.retry(gen)
    }
    ws.onerror = () => {
      if (gen === this.gen) this.retry(gen)
    }
  }

  private forwardRecording(e: Record<string, unknown>): void {
    this.last = (e.recording && typeof e.recording === 'object' ? e.recording : null) as Record<string, unknown> | null
    this.sayLive()
    this.deps.onEvent(e)
  }

  /** Tells the core what this recorder captures now, when that changed since it was last told. */
  private sayLive(): void {
    const live = JSON.stringify(this.live())
    if (!this.open || !this.socket || live === this.sentLive) return
    try {
      this.socket.send(JSON.stringify({ type: 'recorder_live', live: this.live() }))
      this.sentLive = live
    } catch {
      /* the connection is going; the next hello says it */
    }
  }

  /** The connection failed or dropped: register and connect again after 500 ms, doubling to 8 s. */
  private retry(gen: number): void {
    if (gen !== this.gen || this.closed) return
    this.gen++
    const g = this.gen
    this.drop()
    const wait = this.backoff
    this.backoff = Math.min(this.backoff * 2, BACKOFF_MAX_MS)
    this.timer = this.deps.setTimer(() => {
      this.timer = null
      if (g === this.gen && !this.closed) void this.connect()
    }, wait)
  }
}

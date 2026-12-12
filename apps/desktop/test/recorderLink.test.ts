// The recorder's link to the core, held by the shell: registration, hello, events for the page, the page's calls
// (only recording paths, with the key), adopting the running recording after a core restart, and reconnecting.
import { describe, expect, it } from 'vitest'
import { BACKOFF_MAX_MS, corePathAllowed, KEY_HEADER, RecorderLink, type LinkSocket } from '../src/recorderLink.js'

type Call = { url: string; method: string; headers: Record<string, string>; body?: unknown }

class FakeSocket implements LinkSocket {
  sent: unknown[] = []
  closed = false
  onopen: (() => void) | null = null
  onmessage: ((ev: { data: unknown }) => void) | null = null
  onclose: (() => void) | null = null
  onerror: (() => void) | null = null
  constructor(readonly url: string) {}
  send(text: string) {
    this.sent.push(JSON.parse(text))
  }
  close() {
    this.closed = true
  }
  emit(ev: unknown) {
    this.onmessage?.({ data: JSON.stringify(ev) })
  }
}

function setup(opts: { register?: (port: number) => { status: number; body: unknown }; now?: () => number } = {}) {
  const calls: Call[] = []
  const sockets: FakeSocket[] = []
  const timers: { fn: () => void; ms: number; cleared: boolean }[] = []
  const events: Record<string, unknown>[] = []
  let keys = 0
  const link = new RecorderLink({
    fetch: async (url, init) => {
      const u = new URL(url)
      calls.push({ url, method: init.method, headers: init.headers, body: init.body === undefined ? undefined : JSON.parse(init.body) })
      if (u.port === '9999') throw new Error('ECONNREFUSED')
      let status = 200
      let body: unknown = { ok: true }
      if (u.pathname === '/api/recorder/register') {
        const r = opts.register?.(Number(u.port))
        if (r) ({ status, body } = r)
        else body = { key: `key-${++keys}` }
      }
      return { ok: status < 400, status, text: async () => JSON.stringify(body) }
    },
    connect: (url) => {
      const s = new FakeSocket(url)
      sockets.push(s)
      return s
    },
    setTimer: (fn, ms) => {
      const t = { fn, ms, cleared: false }
      timers.push(t)
      return t
    },
    clearTimer: (t) => {
      ;(t as { cleared: boolean }).cleared = true
    },
    onEvent: (ev) => events.push(ev),
    ...(opts.now ? { now: opts.now } : {}),
  })
  const flush = () => new Promise((r) => setTimeout(r, 0))
  /** Runs the newest pending timer. */
  const tick = async () => {
    const t = [...timers].reverse().find((x) => !x.cleared)
    if (!t) throw new Error('no timer')
    t.cleared = true
    t.fn()
    await flush()
  }
  return { link, calls, sockets, timers, events, flush, tick }
}

describe('corePathAllowed', () => {
  it('lets the page reach only the recording routes and the project', () => {
    for (const [m, p] of [
      ['GET', '/api/recorder'],
      ['POST', '/api/recorder/reply'],
      ['POST', '/api/recorder/adopt'],
      ['GET', '/api/recordings/current'],
      ['POST', '/api/recordings/2026-12-09_14-32-05/started'],
      ['POST', '/api/recordings/abc-1/saved'],
      ['GET', '/api/project'],
    ]) {
      expect(corePathAllowed(m!, p!), `${m} ${p}`).toBe(true)
    }
  })
  it('refuses register (the key stays in the shell), other routes, odd paths and methods', () => {
    for (const [m, p] of [
      ['POST', '/api/recorder/register'],
      ['POST', '/api/project'],
      ['POST', '/api/project/open'],
      ['GET', '/api/settings'],
      ['PUT', '/api/recordings/x'],
      ['DELETE', '/api/recordings/x'],
      ['GET', '/api/recordings/../project'],
      ['GET', '/api/recordings/%2e%2e/project'],
      ['GET', '/api/recordings//x'],
      ['GET', '/api/recordings/x?token=1'],
      ['GET', '/api/recordingsx'],
      ['GET', 'http://evil/api/recordings'],
      ['GET', 'api/recordings'],
    ]) {
      expect(corePathAllowed(m!, p!), `${m} ${p}`).toBe(false)
    }
  })
})

describe('RecorderLink', () => {
  it('registers, opens the event socket with the token, says hello with the key and forwards recording events', async () => {
    const { link, calls, sockets, events, flush } = setup()
    link.setSession({ port: 4100, token: 't k' })
    await flush()
    expect(calls[0]).toMatchObject({ url: 'http://127.0.0.1:4100/api/recorder/register', method: 'POST', headers: { Authorization: 'Bearer t k' } })
    expect(calls[0]!.headers[KEY_HEADER]).toBeUndefined()
    expect(sockets[0]!.url).toBe('ws://127.0.0.1:4100/api/events?token=t%20k')
    expect(link.connected()).toBe(false)
    sockets[0]!.onopen!()
    expect(sockets[0]!.sent).toEqual([{ type: 'hello', role: 'recorder', key: 'key-1', live: null }])
    expect(link.connected()).toBe(true)
    const view = { id: 'r1', phase: 'recording' }
    sockets[0]!.emit({ type: 'recorder_command', command: { do: 'stop', recording: view } })
    sockets[0]!.emit({ type: 'recording', recording: view, recorder: true })
    sockets[0]!.emit({ type: 'job', id: 'j1' })
    sockets[0]!.onmessage!({ data: 'not json' })
    expect(events).toEqual([
      { type: 'recorder_command', command: { do: 'stop', recording: view } },
      { type: 'recording', recording: view, recorder: true },
    ])
    expect(link.lastRecording()).toEqual(view)
    sockets[0]!.emit({ type: 'recording', recording: null, recorder: true })
    expect(link.lastRecording()).toBeNull()
  })

  it('tells the core what it is capturing whenever that changes (recovery leaves that folder alone)', async () => {
    const { link, sockets, flush } = setup()
    link.setSession({ port: 4100, token: 't' })
    await flush()
    sockets[0]!.onopen!()
    const live = (s: FakeSocket) => s.sent.filter((m) => (m as { type?: unknown }).type === 'recorder_live')
    const v = { id: 'r1', dir: 'media/recordings/x' }
    sockets[0]!.emit({ type: 'recording', recording: { ...v, phase: 'asking' }, recorder: true })
    expect(live(sockets[0]!)).toEqual([]) // asking: nothing captured yet
    for (const phase of ['countdown', 'recording', 'paused', 'recording', 'saving'])
      sockets[0]!.emit({ type: 'recording', recording: { ...v, phase }, recorder: true })
    expect(live(sockets[0]!)).toEqual([{ type: 'recorder_live', live: v }]) // once, while it stays the same
    sockets[0]!.emit({ type: 'recording', recording: { ...v, phase: 'failed' }, recorder: true })
    expect(live(sockets[0]!)).toEqual([{ type: 'recorder_live', live: v }, { type: 'recorder_live', live: null }])
    sockets[0]!.emit({ type: 'recording', recording: null, recorder: true })
    expect(live(sockets[0]!)).toHaveLength(2)
  })

  it("makes the page's calls with the current session and the key; refuses others", async () => {
    const { link, calls, sockets, flush } = setup()
    link.setSession({ port: 4100, token: 't' })
    await flush()
    sockets[0]!.onopen!()
    const r = await link.request('POST', '/api/recordings/r1/started', { at: 1 })
    expect(r).toEqual({ ok: true, status: 200, body: { ok: true } })
    expect(calls.at(-1)).toEqual({
      url: 'http://127.0.0.1:4100/api/recordings/r1/started',
      method: 'POST',
      headers: { Authorization: 'Bearer t', [KEY_HEADER]: 'key-1', 'Content-Type': 'application/json' },
      body: { at: 1 },
    })
    await expect(link.request('POST', '/api/recorder/register', {})).rejects.toMatchObject({ code: 'Forbidden' })
    await expect(link.request('GET', '/api/settings')).rejects.toMatchObject({ code: 'Forbidden' })
    const n = calls.length
    await link.request('GET', '/api/project')
    expect(calls.length).toBe(n + 1)
    expect(calls.at(-1)!.headers['Content-Type']).toBeUndefined()
  })

  it('answers status 0 when the core cannot be reached, and with no session', async () => {
    const { link, flush } = setup()
    expect(await link.request('GET', '/api/recordings/current')).toMatchObject({ ok: false, status: 0 })
    link.setSession({ port: 9999, token: 't' })
    await flush()
    expect(await link.request('GET', '/api/recordings/current')).toMatchObject({ ok: false, status: 0, body: { error: 'NoCore' } })
  })

  it('after a core restart: registers on the new core, says hello, adopts the live recording, and uses the new session', async () => {
    const { link, calls, sockets, events, flush } = setup()
    link.setSession({ port: 4100, token: 'old' })
    await flush()
    sockets[0]!.onopen!()
    const view = { id: 'r1', phase: 'paused', dir: 'media/recordings/x' }
    sockets[0]!.emit({ type: 'recording', recording: view, recorder: true })
    link.setSession({ port: 4200, token: 'new' })
    expect(sockets[0]!.closed).toBe(true)
    await flush()
    expect(calls.at(-1)).toMatchObject({ url: 'http://127.0.0.1:4200/api/recorder/register', headers: { Authorization: 'Bearer new' } })
    expect(sockets[1]!.url).toBe('ws://127.0.0.1:4200/api/events?token=new')
    // the new core's first event (no recording yet) does not lose the one to adopt
    sockets[1]!.onopen!()
    sockets[1]!.emit({ type: 'recording', recording: null, recorder: true })
    await flush()
    // The hello says what it captures, so the new core does not offer that folder in recovery meanwhile.
    expect(sockets[1]!.sent[0]).toEqual({ type: 'hello', role: 'recorder', key: 'key-2', live: { id: 'r1', dir: 'media/recordings/x' } })
    const adopt = calls.find((c) => c.url.endsWith('/api/recorder/adopt'))
    expect(adopt).toMatchObject({ url: 'http://127.0.0.1:4200/api/recorder/adopt', method: 'POST', headers: { Authorization: 'Bearer new', [KEY_HEADER]: 'key-2' }, body: { recording: view } })
    // old socket's late events are ignored
    sockets[0]!.onmessage?.({ data: JSON.stringify({ type: 'recording', recording: view }) })
    expect(events.filter((e) => e.type === 'recording')).toHaveLength(2)
    await link.request('GET', '/api/recordings/current')
    expect(calls.at(-1)).toMatchObject({ url: 'http://127.0.0.1:4200/api/recordings/current', headers: { [KEY_HEADER]: 'key-2' } })
  })

  it('after a core restart: registers first (the new core holds back the folder meanwhile), then reopens the project, then hello and adopt (also when reopening fails)', async () => {
    for (const fails of [false, true]) {
      const { link, calls, sockets, flush } = setup()
      link.setSession({ port: 4100, token: 'old' })
      await flush()
      sockets[0]!.onopen!()
      sockets[0]!.emit({ type: 'recording', recording: { id: 'r1', phase: 'recording' }, recorder: true })
      const order: string[] = []
      let opened!: () => void
      const reopen = new Promise<void>((resolve, reject) => (opened = () => (fails ? reject(new Error('RecordingRunning')) : resolve())))
      link.setSession({ port: 4200, token: 'new' }, () => {
        order.push('open')
        return reopen
      })
      await flush()
      expect(order).toEqual(['open'])
      // Registered before the project opens (the studio asks for recovery as it opens), no hello before the open ends.
      expect(calls.filter((c) => c.url.startsWith('http://127.0.0.1:4200')).map((c) => new URL(c.url).pathname)).toEqual(['/api/recorder/register'])
      expect(sockets).toHaveLength(1)
      opened()
      await flush()
      expect(sockets).toHaveLength(2)
      sockets[1]!.onopen!()
      await flush()
      expect(calls.filter((c) => c.url.startsWith('http://127.0.0.1:4200')).map((c) => new URL(c.url).pathname)).toEqual(['/api/recorder/register', '/api/recorder/adopt'])
    }
  })

  it('after a core restart: registers again when reopening the project took longer than the hello may wait', async () => {
    let now = 0
    const { link, calls, sockets, flush } = setup({ now: () => now })
    link.setSession({ port: 4100, token: 'old' })
    await flush()
    sockets[0]!.onopen!()
    sockets[0]!.emit({ type: 'recording', recording: { id: 'r1', phase: 'recording', dir: 'media/recordings/x' }, recorder: true })
    let opened!: () => void
    link.setSession({ port: 4200, token: 'new' }, () => new Promise<void>((r) => (opened = r)))
    await flush()
    now += 9_000
    opened()
    await flush()
    expect(calls.filter((c) => c.url.startsWith('http://127.0.0.1:4200')).map((c) => new URL(c.url).pathname)).toEqual(['/api/recorder/register', '/api/recorder/register'])
    sockets[1]!.onopen!()
    expect(sockets[1]!.sent[0]).toMatchObject({ type: 'hello', key: 'key-3' })
  })

  it('after a core restart: tells the page the recording was adopted', async () => {
    const { link, sockets, events, flush } = setup()
    link.setSession({ port: 4100, token: 'a' })
    await flush()
    sockets[0]!.onopen!()
    const view = { id: 'r1', phase: 'recording' }
    sockets[0]!.emit({ type: 'recording', recording: view, recorder: true })
    link.setSession({ port: 4200, token: 'b' })
    await flush()
    expect(events.some((e) => e.type === 'core_restarted')).toBe(false) // not before the adopt answered
    sockets[1]!.onopen!()
    await flush()
    expect(events.at(-1)).toEqual({ type: 'core_restarted', outcome: 'adopted', recording: view, ok: true, status: 200, body: { ok: true } })
  })

  it("after a core restart: holds the new core's recording events until the adopt answered, then core_restarted, then the latest view", async () => {
    const { link, sockets, events, flush } = setup()
    link.setSession({ port: 4100, token: 'a' })
    await flush()
    sockets[0]!.onopen!()
    const view = { id: 'r1', phase: 'recording' }
    sockets[0]!.emit({ type: 'recording', recording: view, recorder: true })
    const before = events.length
    link.setSession({ port: 4200, token: 'b' })
    await flush()
    sockets[1]!.onopen!()
    // the new core's hello answer (no recording yet), a command, then the adopted view: all before the adopt's reply
    sockets[1]!.emit({ type: 'recording', recording: null, recorder: true })
    sockets[1]!.emit({ type: 'recorder_command', command: { do: 'listSources', requestId: 'q1' } })
    const adopted = { id: 'r1', phase: 'recording', adopted: true }
    sockets[1]!.emit({ type: 'recording', recording: adopted, recorder: true })
    expect(link.lastRecording()).toEqual(view) // a held null does not lose the view
    await flush()
    expect(events.slice(before).map((e) => (e.type === 'core_restarted' ? `restarted ${String(e.outcome)}` : e.type === 'recording' ? `recording ${JSON.stringify(e.recording)}` : String(e.type)))).toEqual([
      'recorder_command',
      'restarted adopted',
      `recording ${JSON.stringify(adopted)}`,
    ])
    expect(link.lastRecording()).toEqual(adopted)
    // after that, events flow straight through
    sockets[1]!.emit({ type: 'recording', recording: null, recorder: true })
    expect(events.at(-1)).toEqual({ type: 'recording', recording: null, recorder: true })
  })

  it('after a core restart during the countdown: no adopt; the page is told at once to cancel (no capture)', async () => {
    const { link, calls, sockets, events, flush } = setup()
    link.setSession({ port: 4100, token: 'a' })
    await flush()
    sockets[0]!.onopen!()
    const view = { id: 'r1', phase: 'countdown' }
    sockets[0]!.emit({ type: 'recording', recording: view, recorder: true })
    link.setSession({ port: 4200, token: 'b' }, () => new Promise(() => undefined)) // the reopen never ends
    expect(events.at(-1)).toEqual({ type: 'core_restarted', outcome: 'cancel', recording: view })
    await flush()
    expect(calls.some((c) => c.url.endsWith('/adopt'))).toBe(false)
  })

  it('after a core restart while saving: no adopt; the page is told the recording is offered in recovery', async () => {
    const { link, calls, sockets, events, flush } = setup()
    link.setSession({ port: 4100, token: 'a' })
    await flush()
    sockets[0]!.onopen!()
    const view = { id: 'r1', phase: 'saving' }
    sockets[0]!.emit({ type: 'recording', recording: view, recorder: true })
    link.setSession({ port: 4200, token: 'b' })
    expect(events.at(-1)).toMatchObject({ type: 'core_restarted', outcome: 'recovery', recording: view, error: { code: 'CoreRestarted' } })
    await flush()
    sockets[1]!.onopen!()
    await flush()
    expect(calls.some((c) => c.url.endsWith('/adopt'))).toBe(false)
  })

  it('a reconnect after a drop does not run the restart preparation again', async () => {
    const { link, sockets, flush, tick } = setup()
    link.setSession({ port: 4100, token: 'a' })
    await flush()
    let runs = 0
    link.setSession({ port: 4200, token: 'b' }, async () => void runs++)
    await flush()
    sockets.at(-1)!.onclose!()
    await tick()
    expect(runs).toBe(1)
  })

  it('after a drop on the same core: registers again and adopts the live recording, without a restart event', async () => {
    const { link, calls, sockets, events, flush, tick } = setup()
    link.setSession({ port: 4100, token: 't' })
    await flush()
    sockets[0]!.onopen!()
    const view = { id: 'r1', phase: 'recording', dir: 'media/recordings/x' }
    sockets[0]!.emit({ type: 'recording', recording: view, recorder: true })
    expect(calls.some((c) => c.url.endsWith('/adopt'))).toBe(false)
    sockets[0]!.onclose!()
    await tick()
    sockets[1]!.onopen!()
    await flush()
    expect(sockets[1]!.sent).toEqual([{ type: 'hello', role: 'recorder', key: 'key-2', live: { id: 'r1', dir: 'media/recordings/x' } }])
    const adopt = calls.filter((c) => c.url.endsWith('/api/recorder/adopt'))
    expect(adopt).toHaveLength(1)
    expect(adopt[0]).toMatchObject({ url: 'http://127.0.0.1:4100/api/recorder/adopt', headers: { [KEY_HEADER]: 'key-2' }, body: { recording: view } })
    expect(events.some((e) => e.type === 'core_restarted')).toBe(false)
    // Nothing live: a drop adopts nothing.
    sockets[1]!.emit({ type: 'recording', recording: { ...view, phase: 'done' }, recorder: true })
    sockets[1]!.onclose!()
    await tick()
    sockets[2]!.onopen!()
    await flush()
    expect(calls.filter((c) => c.url.endsWith('/api/recorder/adopt'))).toHaveLength(1)
  })

  it('adopts nothing when no recording was live, and does nothing for the same session', async () => {
    const { link, calls, sockets, flush } = setup()
    link.setSession({ port: 4100, token: 'a' })
    await flush()
    sockets[0]!.onopen!()
    link.setSession({ port: 4100, token: 'a' })
    await flush()
    expect(sockets).toHaveLength(1)
    sockets[0]!.emit({ type: 'recording', recording: { id: 'r1', phase: 'done' }, recorder: true })
    link.setSession({ port: 4200, token: 'b' })
    await flush()
    sockets[1]!.onopen!()
    await flush()
    expect(calls.some((c) => c.url.endsWith('/adopt'))).toBe(false)
  })

  it('reconnects a dropped connection with backoff (500 ms doubling to 8 s), registering again each time', async () => {
    const { link, calls, sockets, timers, flush, tick } = setup()
    link.setSession({ port: 4100, token: 't' })
    await flush()
    sockets[0]!.onopen!()
    sockets[0]!.onclose!()
    expect(link.connected()).toBe(false)
    const waits: number[] = []
    for (let i = 0; i < 6; i++) {
      waits.push(timers.at(-1)!.ms)
      await tick()
      sockets.at(-1)!.onerror!()
    }
    expect(waits).toEqual([500, 1000, 2000, 4000, 8000, BACKOFF_MAX_MS])
    expect(calls.filter((c) => c.url.endsWith('/register'))).toHaveLength(7)
    // a connection that opens resets the backoff
    await tick()
    sockets.at(-1)!.onopen!()
    expect(link.connected()).toBe(true)
    sockets.at(-1)!.onclose!()
    expect(timers.at(-1)!.ms).toBe(500)
  })

  it('retries when registering fails (another recorder still connected, or no core)', async () => {
    let taken = true
    const { link, sockets, timers, flush, tick } = setup({ register: () => (taken ? { status: 409, body: { error: 'RecorderTaken' } } : undefined!) })
    link.setSession({ port: 4100, token: 't' })
    await flush()
    expect(sockets).toHaveLength(0)
    expect(timers.at(-1)!.ms).toBe(500)
    taken = false
    await tick()
    expect(sockets).toHaveLength(1)
  })

  it('close stops everything: no reconnect', async () => {
    const { link, sockets, timers, flush } = setup()
    link.setSession({ port: 4100, token: 't' })
    await flush()
    sockets[0]!.onopen!()
    link.close()
    expect(sockets[0]!.closed).toBe(true)
    expect(timers.filter((t) => !t.cleared)).toHaveLength(0)
    link.setSession({ port: 4200, token: 'u' })
    await flush()
    expect(sockets).toHaveLength(1)
  })
})

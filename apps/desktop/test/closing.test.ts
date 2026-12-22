// Closing while work runs (closing.ts): when it asks, what the page and the system dialog are told, closing when the
// work is done, a failure on the way, an update, and closing twice.
import { describe, expect, it } from 'vitest'
import { ACK_MS, Closing, SETTLE_MS, type CloseAnswer, type CloseView, type Failed, type Piece, type Work } from '../src/closing.js'

const piece = (id: string, over: Partial<Piece> = {}): Piece => ({ id, kind: 'render', name: `${id}.mp4`, label: id, waiting: false, progress: 0.4, etaSec: 60, fate: 'goesOn', ...over })
const work = (pieces: Piece[] = [], over: Partial<Work> = {}): Work => ({ pieces, asks: 0, recording: false, stopped: false, agentFailed: false, failed: [], ...over })
const failed = (id: string): Failed => ({ id, kind: 'render', name: `${id}.mp4`, label: id })
const flush = async () => {
  for (let i = 0; i < 20; i++) await Promise.resolve()
}

function setup(first: Work | null, opts: { owned?: boolean; recording?: () => Promise<boolean> } = {}) {
  const s = { work: first as Work | null, views: [] as CloseView[], went: [] as string[], shown: 0, system: [] as { signal: AbortSignal; answer: (a: CloseAnswer) => void; pieces: Piece[] }[] }
  const timers: { fn: () => void; at: number; on: boolean }[] = []
  let now = 0
  const c = new Closing({
    owned: () => opts.owned ?? true,
    work: async () => s.work,
    recording: opts.recording ?? (async () => true),
    tell: (v) => s.views.push(v),
    show: () => s.shown++,
    systemAsk: (_why, pieces, signal) => new Promise((answer) => s.system.push({ signal, answer, pieces })),
    go: (why) => s.went.push(why),
    setTimer: (fn, ms) => {
      const t = { fn, at: now + ms, on: true }
      timers.push(t)
      return t
    },
    clearTimer: (t) => void ((t as { on: boolean }).on = false),
  })
  const pass = async (ms: number) => {
    const end = now + ms
    for (;;) {
      const next = timers.filter((t) => t.on && t.at <= end).sort((a, b) => a.at - b.at)[0]
      if (!next) break
      now = next.at
      next.on = false
      next.fn()
      await flush()
    }
    now = end
    await flush()
  }
  const change = async (w: Work) => {
    s.work = w
    c.workChanged(w)
    await flush()
  }
  return { c, s, pass, change, ask: async (why: 'close' | 'update' = 'close') => (await c.request(why), await flush()) }
}

describe('closing', () => {
  it('closes at once when nothing runs', async () => {
    const t = setup(work())
    await t.ask()
    expect(t.s.went).toEqual(['close'])
    expect(t.s.views).toEqual([])
    expect(t.c.final()).toBe(true)
  })

  it('asks again when the update did not install and OVS is still here', async () => {
    const t = setup(work())
    await t.ask('update')
    expect(t.c.final()).toBe(true)
    t.c.notGone()
    expect(t.c.final()).toBe(false)
    expect(t.c.view()).toEqual({ kind: 'idle' })
    t.s.work = work([piece('a')])
    await t.ask()
    expect(t.s.went).toEqual(['update'])
    expect(t.c.view()).toMatchObject({ kind: 'asking' })
  })

  it('does not ask for a core that goes on without this window', async () => {
    const t = setup(work([piece('a')]), { owned: false })
    await t.ask()
    expect(t.s.went).toEqual(['close'])
  })

  it('asks with the work, brings the window forward, and Keep working changes nothing', async () => {
    const t = setup(work([piece('a')]))
    await t.ask()
    expect(t.s.views.at(-1)).toEqual({ kind: 'asking', why: 'close', pieces: [piece('a')], waiting: false })
    expect(t.s.shown).toBe(1)
    t.c.answer('seen')
    t.c.answer('keep')
    await t.pass(60_000)
    expect(t.c.view()).toEqual({ kind: 'idle' })
    expect(t.s.went).toEqual([])
    expect(t.s.system).toEqual([])
  })

  it('Close anyway closes', async () => {
    const t = setup(work([piece('a')]))
    await t.ask()
    t.c.answer('now')
    expect(t.s.went).toEqual(['close'])
  })

  it('asks with a system dialog when the page does not answer in time, and the page then shows none', async () => {
    const t = setup(work([piece('a')]))
    await t.ask()
    await t.pass(ACK_MS - 1)
    expect(t.s.system).toHaveLength(0)
    await t.pass(1)
    expect(t.s.system).toHaveLength(1)
    expect(t.s.system[0]!.pieces).toEqual([piece('a')])
    expect(t.s.views.at(-1)).toEqual({ kind: 'idle' })
    // Closing again while it is up does not put up a second.
    await t.ask()
    await t.pass(ACK_MS)
    expect(t.s.system).toHaveLength(1)
    t.s.system[0]!.answer('now')
    await flush()
    expect(t.s.went).toEqual(['close'])
  })

  it('closing twice asks once more, not twice, and a page that hung after the first gets the system dialog', async () => {
    const t = setup(work([piece('a')]))
    await Promise.all([t.c.request('close'), t.c.request('close')])
    await flush()
    expect(t.s.views).toHaveLength(1)
    t.c.answer('seen')
    await t.ask()
    expect(t.s.views).toHaveLength(2)
    await t.pass(ACK_MS)
    expect(t.s.system).toHaveLength(1)
  })

  it('keeps the list true while the question is open', async () => {
    const t = setup(work([piece('a'), piece('b')]))
    await t.ask()
    await t.change(work([piece('b')]))
    expect(t.s.views.at(-1)).toMatchObject({ kind: 'asking', pieces: [{ id: 'b' }] })
    await t.change(work())
    expect(t.s.views.at(-1)).toMatchObject({ kind: 'asking', pieces: [] })
    expect(t.s.went).toEqual([])
  })

  it('Close when done waits for the work and what joins it, then closes', async () => {
    const t = setup(work([piece('a')]))
    await t.ask()
    t.c.answer('whenDone')
    expect(t.s.views.at(-1)).toEqual({ kind: 'waiting', why: 'close' })
    await t.change(work())
    await t.pass(SETTLE_MS - 1)
    await t.change(work([piece('b', { waiting: true })]))
    await t.pass(60_000)
    expect(t.s.went).toEqual([])
    await t.change(work())
    await t.pass(SETTLE_MS)
    expect(t.s.went).toEqual(['close'])
  })

  it('a recording holds it open', async () => {
    const t = setup(work([piece('a')]))
    await t.ask()
    t.c.answer('whenDone')
    await t.change(work([], { recording: true }))
    await t.pass(60_000)
    expect(t.s.went).toEqual([])
  })

  it('stays open for work that failed, also while the question was open, and names it', async () => {
    const t = setup(work([piece('a'), piece('b')], { failed: [failed('old')] }))
    await t.ask()
    await t.change(work([piece('b')], { failed: [failed('old'), failed('a')] }))
    t.c.answer('whenDone')
    expect(t.c.view()).toEqual({ kind: 'stayed', why: 'close', failed: [failed('a')] })
    await t.pass(60_000)
    expect(t.s.went).toEqual([])
    t.c.answer('open')
    expect(t.c.view()).toEqual({ kind: 'idle' })
  })

  it('stays open when the agent ended with an error, not when the user stopped it', async () => {
    const agent = piece('agent:Claude', { kind: 'agent', name: 'Claude', fate: 'agentStops' })
    const t = setup(work([agent]))
    await t.ask()
    t.c.answer('whenDone')
    await t.change(work([], { agentFailed: true }))
    expect(t.c.view()).toMatchObject({ kind: 'stayed', failed: [{ kind: 'agent', name: 'Claude' }] })
    const u = setup(work([agent]))
    await u.ask()
    u.c.answer('whenDone')
    await u.change(work([], { agentFailed: true, stopped: true }))
    await u.pass(SETTLE_MS)
    expect(u.s.went).toEqual(['close'])
  })

  it('Keep open ends the wait', async () => {
    const t = setup(work([piece('a')]))
    await t.ask()
    t.c.answer('whenDone')
    t.c.answer('open')
    await t.change(work())
    await t.pass(60_000)
    expect(t.s.went).toEqual([])
    expect(t.c.view()).toEqual({ kind: 'idle' })
  })

  it('closing while it waits asks again; Keep working goes back to waiting', async () => {
    const t = setup(work([piece('a')]))
    await t.ask()
    t.c.answer('whenDone')
    await t.ask()
    expect(t.s.views.at(-1)).toMatchObject({ kind: 'asking', waiting: true })
    t.c.answer('keep')
    expect(t.c.view()).toEqual({ kind: 'waiting', why: 'close' })
  })

  it('an update takes the same way and is what happens at the end', async () => {
    const t = setup(work([piece('a')]))
    await t.ask('update')
    expect(t.s.views.at(-1)).toMatchObject({ kind: 'asking', why: 'update' })
    t.c.answer('whenDone')
    await t.change(work())
    await t.pass(SETTLE_MS)
    expect(t.s.went).toEqual(['update'])
  })

  it('the recording question goes first, and Keep recording ends it there', async () => {
    const t = setup(work([piece('a')]), { recording: async () => false })
    await t.ask()
    expect(t.s.views).toEqual([])
    expect(t.s.went).toEqual([])
    expect(t.c.final()).toBe(false)
  })

  it('a core that does not answer: asks about the work last heard of, closes when there was none', async () => {
    const t = setup(null)
    t.c.workChanged(work([piece('a')]))
    await t.ask()
    expect(t.s.views.at(-1)).toMatchObject({ kind: 'asking', pieces: [{ id: 'a' }] })
    const u = setup(null)
    await u.ask()
    expect(u.s.went).toEqual(['close'])
  })

  it('never closes when done on a core that does not answer, and stays open when the core was lost', async () => {
    const t = setup(work([piece('a')]))
    await t.ask()
    t.c.answer('whenDone')
    t.s.work = null
    t.c.workChanged(work())
    await t.pass(SETTLE_MS * 3)
    expect(t.s.went).toEqual([])
    t.c.coreLost()
    expect(t.c.view()).toEqual({ kind: 'stayed', why: 'close', failed: [] })
  })

  it('hears of the end without an event (a lost connection)', async () => {
    const t = setup(work([piece('a')]))
    await t.ask()
    t.c.answer('whenDone')
    t.s.work = work()
    await t.pass(30_000)
    expect(t.s.went).toEqual(['close'])
  })

  it('a quit that must not be held (shutdown, a core that will not start) takes the question away', async () => {
    const t = setup(work([piece('a')]))
    await t.ask()
    await t.pass(ACK_MS)
    t.c.force()
    expect(t.c.final()).toBe(true)
    expect(t.s.system[0]!.signal.aborted).toBe(true)
    t.s.system[0]!.answer('keep')
    await flush()
    expect(t.c.final()).toBe(true)
    expect(t.s.went).toEqual([])
  })
})

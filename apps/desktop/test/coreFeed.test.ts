// The shell's own ear on the core (coreFeed.ts): the jobs on every (re)connection, then each event; what runs is asked
// again when it may have changed; a new core starts over.
import { describe, expect, it } from 'vitest'
import { CoreFeed, WORK_EVERY_MS } from '../src/coreFeed.js'
import type { LinkSocket } from '../src/recorderLink.js'

const flush = async () => {
  for (let i = 0; i < 20; i++) await Promise.resolve()
}
function setup() {
  const sockets: (LinkSocket & { sent: string[]; closed: boolean })[] = []
  const timers: { fn: () => void; ms: number; on: boolean }[] = []
  const seen: unknown[][] = []
  const asked: string[] = []
  const s = { up: true, jobs: [{ id: 'a' }] as unknown[] }
  const f = new CoreFeed({
    fetch: async (url) => {
      asked.push(new URL(url).pathname)
      if (!s.up) throw new Error('down')
      const body = url.endsWith('/api/jobs') ? { jobs: s.jobs } : { pieces: [], failed: [] }
      return { ok: true, status: 200, text: async () => JSON.stringify(body) }
    },
    connect: () => {
      const k: LinkSocket & { sent: string[]; closed: boolean } = {
        sent: [],
        closed: false,
        onopen: null,
        onmessage: null,
        onclose: null,
        onerror: null,
        send: (t) => void k.sent.push(t),
        close: () => void (k.closed = true),
      }
      sockets.push(k)
      return k
    },
    setTimer: (fn, ms) => {
      const t = { fn, ms, on: true }
      timers.push(t)
      return t
    },
    clearTimer: (t) => void ((t as { on: boolean }).on = false),
    onJobs: (jobs, core) => seen.push(['jobs', jobs.length, core]),
    onJob: (j) => seen.push(['job', j.id]),
    onWork: () => seen.push(['work']),
  })
  const due = () => timers.filter((t) => t.on)
  const tick = async () => {
    due().forEach((t) => ((t.on = false), t.fn()))
    await flush()
  }
  return { f, s, sockets, seen, asked, tick, due }
}

describe('CoreFeed', () => {
  it('reads the jobs once it is connected, then passes each one on', async () => {
    const t = setup()
    t.f.setSession({ port: 1, token: 't' })
    t.sockets[0]!.onopen!()
    await flush()
    expect(t.seen).toEqual([['jobs', 1, 't'], ['work']])
    t.sockets[0]!.onmessage!({ data: JSON.stringify({ type: 'job', job: { id: 'b' } }) })
    expect(t.seen.at(-1)).toEqual(['job', 'b'])
  })
  it('asks what runs once for a burst of events, and not for others', async () => {
    const t = setup()
    t.f.setSession({ port: 1, token: 't' })
    t.sockets[0]!.onopen!()
    await flush()
    t.asked.length = 0
    for (let i = 0; i < 50; i++) t.sockets[0]!.onmessage!({ data: JSON.stringify({ type: i % 2 ? 'chat' : 'agent_work' }) })
    expect(t.due().map((x) => x.ms)).toEqual([WORK_EVERY_MS])
    await t.tick()
    expect(t.asked).toEqual(['/api/work'])
    t.sockets[0]!.onmessage!({ data: JSON.stringify({ type: 'comments' }) })
    expect(t.due()).toEqual([])
  })
  it('connects again after a drop, and reads the jobs again', async () => {
    const t = setup()
    t.f.setSession({ port: 1, token: 't' })
    t.sockets[0]!.onopen!()
    await flush()
    t.sockets[0]!.onclose!()
    await t.tick()
    t.sockets[1]!.onopen!()
    await flush()
    expect(t.seen.filter((x) => x[0] === 'jobs')).toHaveLength(2)
  })
  it('a new core: the old connection says nothing more', async () => {
    const t = setup()
    t.f.setSession({ port: 1, token: 't' })
    const old = t.sockets[0]!
    const late = old.onmessage
    t.f.setSession({ port: 2, token: 'u' })
    expect(old.closed).toBe(true)
    late?.({ data: JSON.stringify({ type: 'job', job: { id: 'x' } }) })
    expect(t.seen).toEqual([])
    t.f.close()
    expect(t.sockets[1]!.closed).toBe(true)
  })
  it('work() is null when the core does not answer', async () => {
    const t = setup()
    expect(await t.f.work()).toBeNull()
    t.f.setSession({ port: 1, token: 't' })
    expect(await t.f.work()).toMatchObject({ pieces: [] })
    t.s.up = false
    expect(await t.f.work()).toBeNull()
  })
})

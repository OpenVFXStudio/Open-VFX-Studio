// Notifications as work goes on (notifier.ts): one per render, one for a row of generations, agents, and nothing
// twice, nothing old, nothing small, nothing cancelled.
import { describe, expect, it } from 'vitest'
import { AGENT_SETTLE_MS, HOLD_MS, MADE_SETTLE_MS, Notifier } from '../src/notifier.js'
import type { Work } from '../src/closing.js'
import { ALWAYS_ON, type Job, type Note, type NotifySettings } from '../src/notify.js'

const T0 = Date.parse('2026-12-22T10:00:00Z')
let n = 0
const job = (kind: string, state: Job['state'], tookSec = 60, over: Partial<Job> = {}): Job => ({
  id: `j${++n}`,
  kind,
  label: 'M: s',
  subject: 's',
  state,
  progress: 0.5,
  createdAt: T0,
  ...(state === 'running' || state === 'queued' ? {} : { endedAt: T0 + tookSec * 1000 }),
  ...over,
})
const end = (j: Job, state: Job['state'] = 'done', tookSec = 60, over: Partial<Job> = {}): Job => ({ ...j, state, endedAt: T0 + tookSec * 1000, ...over })
const work = (agents: { name: string; outside?: boolean }[] = [], over: Partial<Work> = {}): Work => ({
  pieces: agents.map((a) => ({ id: `agent:${a.name}`, kind: 'agent', name: a.name, label: a.name, waiting: false, progress: 0, etaSec: null, fate: a.outside ? 'agentOutside' : 'agentStops' })),
  asks: 0,
  recording: false,
  stopped: false,
  agentFailed: false,
  failed: [],
  ...over,
})

function setup(over: Partial<NotifySettings> = {}) {
  const s = { shown: [] as Note[], front: false, settings: { ...ALWAYS_ON, ...over } }
  let now = T0
  const timers: { fn: () => void; at: number; on: boolean }[] = []
  const x = new Notifier({
    now: () => now,
    inFront: () => s.front,
    settings: () => s.settings,
    show: (note) => s.shown.push(note),
    setTimer: (fn, ms) => {
      const t = { fn, at: now + ms, on: true }
      timers.push(t)
      return t
    },
    clearTimer: (t) => void ((t as { on: boolean }).on = false),
  })
  const pass = (ms: number) => {
    const until = now + ms
    for (;;) {
      const t = timers.filter((t) => t.on && t.at <= until).sort((a, b) => a.at - b.at)[0]
      if (!t) break
      now = Math.max(now, t.at)
      t.on = false
      t.fn()
    }
    now = until
  }
  x.jobs([], 'core1')
  x.work(work())
  return { x, s, pass, what: () => s.shown.map((v) => v.what) }
}

describe('renders and installs', () => {
  it('says what it took without its wait in the queue, which still counts as waited for', () => {
    const { x, s } = setup()
    const j = job('render', 'queued')
    x.job(j)
    x.job(end(j, 'done', 60, { startedAt: T0 + 56_000 }))
    expect(s.shown).toMatchObject([{ what: 'renderDone', tookMs: 4000 }])
  })
  it('says each once, with its file', () => {
    const t = setup()
    const r = job('render', 'running', 0, { subject: 'a.mp4' })
    t.x.job(r)
    const done = end(r, 'done', 60, { result: { outFile: 'C:\\p\\a.mp4', seconds: 80 } })
    t.x.job(done)
    t.x.job(done)
    expect(t.s.shown).toEqual([{ what: 'renderDone', name: 'a.mp4', seconds: 80, tookMs: 60_000, file: 'C:\\p\\a.mp4' }])
  })
  it('nothing for short work, cancelled work, previews, or with OVS in front', () => {
    const t = setup()
    t.x.job(job('render', 'done', 9))
    t.x.job(job('render', 'cancelled'))
    t.x.job(job('thumbs', 'done'))
    t.s.front = true
    t.x.job(job('render', 'done'))
    t.s.front = false
    t.pass(HOLD_MS)
    expect(t.s.shown).toEqual([])
  })
  it('a kind that is off or a mute says nothing, and nothing comes later for it', () => {
    const t = setup({ renders: false })
    t.x.job(job('render', 'failed'))
    t.x.job(job('install-model', 'done'))
    t.s.settings = { ...ALWAYS_ON, mute: { from: T0, until: T0 + 1000 } }
    t.x.job(job('install-model', 'failed'))
    t.pass(5000)
    expect(t.what()).toEqual(['installDone'])
  })
})

describe('what ended before, or twice', () => {
  it('jobs that ended before OVS heard of this core are old; a gap in the connection is caught up once', () => {
    const t = setup()
    const old = job('render', 'done')
    t.x.jobs([old], 'core2')
    const r = job('render', 'running')
    t.x.job(r)
    t.x.jobs([old, end(r)], 'core2')
    t.x.jobs([old, end(r)], 'core2')
    t.x.job(end(r))
    expect(t.what()).toEqual(['renderDone'])
  })
  it('a core that was replaced leaves nothing waiting', () => {
    const t = setup()
    t.x.job(job('generate', 'running'))
    t.x.job(job('generate', 'done'))
    t.x.jobs([], 'core2')
    t.pass(HOLD_MS)
    expect(t.s.shown).toEqual([])
  })
})

describe('generations in a row', () => {
  it('one notification when none runs or waits, with the counts and the models', () => {
    const t = setup()
    const js = Array.from({ length: 9 }, (_, i) => job('generate', 'queued', 0, { label: i < 5 ? 'FLUX: s' : 'Kling: s' }))
    js.forEach((j) => t.x.job(j))
    js.slice(0, 8).forEach((j) => t.x.job(end(j, 'done')))
    t.pass(MADE_SETTLE_MS * 2)
    expect(t.s.shown).toEqual([])
    t.x.job(end(js[8]!, 'failed'))
    t.pass(MADE_SETTLE_MS)
    expect(t.s.shown).toEqual([{ what: 'made', made: 8, failed: 1, models: ['FLUX', 'Kling'] }])
  })
  it('a row of short ones is as long as the whole row', () => {
    const t = setup()
    const a = job('generate', 'queued')
    const b = job('generate', 'queued')
    t.x.job(a)
    t.x.job(b)
    t.x.job(end(a, 'done', 6))
    t.x.job(end(b, 'done', 12))
    t.pass(MADE_SETTLE_MS)
    expect(t.s.shown).toEqual([{ what: 'made', made: 2, failed: 0, models: ['M'] }])
  })
  it('a chain holds it to its end', () => {
    const t = setup()
    const c = job('chain', 'running')
    t.x.job(c)
    t.x.job(job('generate', 'done'))
    t.pass(60_000)
    expect(t.s.shown).toEqual([])
    t.x.job(end(c))
    t.pass(MADE_SETTLE_MS)
    expect(t.what()).toEqual(['made'])
  })
  it('the user cancelled the rest: what was made is said', () => {
    const t = setup()
    const b = job('generate', 'queued')
    t.x.job(b)
    t.x.job(job('generate', 'done'))
    t.x.job(end(b, 'cancelled'))
    t.pass(MADE_SETTLE_MS)
    expect(t.s.shown).toMatchObject([{ made: 1, failed: 0 }])
  })
  it('coming back to OVS while it is held is enough', () => {
    const t = setup()
    t.x.job(job('generate', 'done'))
    t.s.front = true
    t.pass(MADE_SETTLE_MS)
    t.s.front = false
    t.pass(HOLD_MS)
    expect(t.s.shown).toEqual([])
  })
})

describe('agents', () => {
  it('finished once it has been still a while, with what was made', () => {
    const t = setup()
    t.x.work(work([{ name: 'Claude' }]))
    t.pass(20_000)
    t.x.job(job('generate', 'done'))
    t.pass(20_000)
    expect(t.s.shown).toEqual([])
    t.x.work(work())
    t.pass(AGENT_SETTLE_MS)
    t.pass(HOLD_MS)
    expect(t.s.shown).toEqual([{ what: 'agentDone', name: 'Claude', made: 1, failed: 0 }])
  })
  it('what was made is said by itself when the agent’s kind is off, and after five minutes of its work', () => {
    const t = setup({ agent: false })
    t.x.work(work([{ name: 'Claude' }]))
    t.pass(20_000)
    t.x.job(job('generate', 'done'))
    t.x.work(work())
    t.pass(AGENT_SETTLE_MS + MADE_SETTLE_MS)
    expect(t.what()).toEqual(['made'])
    const u = setup()
    u.x.work(work([{ name: 'Claude' }]))
    u.x.job(job('generate', 'done'))
    u.pass(HOLD_MS + MADE_SETTLE_MS)
    expect(u.what()).toEqual(['made'])
  })
  it('several runs in a row from outside are one', () => {
    const t = setup()
    for (let i = 0; i < 4; i++) {
      t.x.work(work([{ name: 'Codex', outside: true }]))
      t.pass(12_000)
      t.x.work(work())
      t.pass(3_000)
    }
    t.pass(AGENT_SETTLE_MS)
    expect(t.what()).toEqual(['agentDone'])
  })
  it('two agents are told apart', () => {
    const t = setup()
    t.x.work(work([{ name: 'A', outside: true }, { name: 'B', outside: true }]))
    t.pass(20_000)
    t.x.work(work([{ name: 'B', outside: true }]))
    t.pass(AGENT_SETTLE_MS)
    expect(t.s.shown).toMatchObject([{ what: 'agentDone', name: 'A' }])
  })
  it('short work and a Stop say nothing; an error says it did not finish', () => {
    const t = setup()
    t.x.work(work([{ name: 'A' }]))
    t.pass(5_000)
    t.x.work(work())
    t.pass(HOLD_MS)
    t.x.work(work([{ name: 'A' }]))
    t.pass(20_000)
    t.x.work(work([], { stopped: true }))
    t.pass(HOLD_MS)
    expect(t.s.shown).toEqual([])
    t.x.work(work([{ name: 'A' }]))
    t.pass(20_000)
    t.x.work(work([], { agentFailed: true }))
    t.pass(AGENT_SETTLE_MS)
    expect(t.what()).toEqual(['agentFailed'])
  })
  it('a question is said at once, and once until it was answered', () => {
    const t = setup()
    t.x.work(work([{ name: 'A' }], { asks: 1 }))
    t.x.work(work([{ name: 'A' }], { asks: 1 }))
    t.x.work(work([{ name: 'A' }], { asks: 2 }))
    expect(t.s.shown).toEqual([{ what: 'agentAsks', name: 'A' }])
    t.x.work(work([{ name: 'A' }]))
    t.x.work(work([{ name: 'A' }], { asks: 1 }))
    expect(t.what()).toEqual(['agentAsks', 'agentAsks'])
  })
  it('a question that was already there when OVS connected is not news', () => {
    const t = setup()
    t.x.jobs([], 'core2')
    t.x.work(work([], { asks: 1 }))
    expect(t.s.shown).toEqual([])
  })
})

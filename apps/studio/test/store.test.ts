import { describe, expect, it } from 'vitest'
import { applyOps, createProject, withIds, type Actor, type Op, type OpState, type Project, type Sequence } from '@ovs/project'
import { ApiError, type Api } from '../src/api'
import { en } from '../src/i18n/en'
import { createStudioStore, TOAST_CONFLICT, type OpsEvent } from '../src/store'

const agent: Actor = { kind: 'agent', name: 'claude' }
let SEQ = ''
let TRACK = ''
let project: Project
let seq: Sequence

const clip = (id: string, start: number): Op => ({
  op: 'addItem', sequence: SEQ, track: TRACK,
  item: { id, type: 'clip', start, asset: 'a', in: 0, out: 30, volumeDb: 0, transform: { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 } } as never,
})
const vol = (id: string, db: number): Op => ({ op: 'setItem', sequence: SEQ, item: id, patch: { volumeDb: db } })

function fresh() {
  const p = createProject('T')
  project = { ...p.project, assets: { a: { id: 'a', path: 'a.mp4', kind: 'video', durationFrames: 300, srcFps: 30, width: 1920, height: 1080, hasAudio: true, vfr: false, proxy: null, meta: {} } } }
  seq = p.sequence
  SEQ = seq.id
  TRACK = seq.tracks[0]!.id
}

type Store = ReturnType<typeof createStudioStore>

/** One authoritative server, any number of studio clients. Knobs make the HTTP response and the WS echo late or early. */
class FakeServer {
  state: OpState = { project, sequences: new Map([[seq.id, seq]]) }
  clients: Store[] = []
  holdReplies = false
  deferWs = false
  rejectNext = 0
  projectGets = 0
  rev = 0
  holdGets = false
  /** An agent is at work: the server refuses the user's ops (AgentWorking). */
  agentWorking = false
  posts = 0
  /** Nothing answers (the core stopped). */
  gone = false
  /** The open project's folder. */
  dir = '/p'
  /** No project is open (File › Close project). */
  closed = false
  /** What was asked for, in order. */
  asked: string[] = []
  private gets: (() => void)[] = []
  private replies: (() => void)[] = []
  private wsQueue: { ev: OpsEvent; to: Store[] }[] = []

  /** An Api for one client; `self` is filled in once the store exists. */
  api(): Api {
    return {
      get: async (path: string) => {
        if (this.gone) throw new TypeError('Failed to fetch')
        this.asked.push(path)
        if (path === '/api/health') return { ok: true, project: this.closed ? null : this.dir }
        if (path === '/api/project') {
          this.projectGets++
          if (this.holdGets) await new Promise<void>((r) => this.gets.push(r))
          if (this.closed) throw new ApiError(400, { code: 'NoProject', message: 'no project is open' })
          return { dir: this.dir, project: this.state.project, rev: this.rev }
        }
        if (path.startsWith('/api/sequence/')) return { ...this.state.sequences.get(decodeURIComponent(path.slice('/api/sequence/'.length)))!, rev: this.rev }
        if (path === '/api/jobs') return { jobs: [] }
        if (path === '/api/comments') return { comments: [] }
        if (path === '/api/history?summary=1') return { entries: [], runs: [] }
        if (path === '/api/agents') return { agents: [] }
        if (path === '/api/agent-work')
          return { editing: this.agentWorking ? [{ actor: 'Claude', runId: 'r1', description: 'Cut', sinceSec: 1 }] : [], stopped: null }
        throw new Error('unexpected GET ' + path)
      },
      post: async (_path: string, body?: unknown) => {
        const b = body as { actor: Actor; clientBatchId?: string; ops: Op[] }
        this.posts++
        if (this.gone) throw new TypeError('Failed to fetch')
        if (this.agentWorking) throw new ApiError(409, { code: 'AgentWorking', message: 'Claude is editing (Cut). Wait, or press Stop.' })
        const reject = this.rejectNext > 0 && this.rejectNext--
        const out = reject ? null : this.commit(b.ops, b.actor, b.clientBatchId)
        if (this.holdReplies) await new Promise<void>((r) => this.replies.push(r))
        if (!out) throw new ApiError(409, { code: 'StaleVersion', message: 'stale' })
        return { touched: out.touched, rev: out.rev, clientBatchId: b.clientBatchId }
      },
    } as Api
  }

  commit(ops: Op[], who: Actor, clientBatchId?: string) {
    // Like the core: ids an op was sent without are made once, before it is applied and broadcast.
    ops = withIds(ops)
    const r = applyOps(this.state, ops, who, new Map())
    if (!r.ok) throw new Error(r.error.message)
    this.state = r.state
    this.rev++
    const ev: OpsEvent = { type: 'ops', actor: who, ops, touched: r.touched, rev: this.rev, ...(clientBatchId ? { clientBatchId } : {}) }
    if (this.deferWs) this.wsQueue.push({ ev, to: [...this.clients] })
    else for (const c of this.clients) c.getState().handleEvent(ev)
    return { touched: r.touched, rev: this.rev }
  }
  releaseGets() {
    this.holdGets = false
    for (const r of this.gets.splice(0)) r()
  }
  /** Another window opens a different project: new state, bumped rev, `project` event. */
  reopen() {
    const p = createProject('Other')
    this.state = { project: p.project, sequences: new Map([[p.sequence.id, p.sequence]]) }
    this.rev++
    for (const c of this.clients) c.getState().handleEvent({ type: 'project', rev: this.rev })
  }
  /** Some window closed the project: no project, bumped rev, `project` event. */
  close() {
    this.closed = true
    this.rev++
    for (const c of this.clients) c.getState().handleEvent({ type: 'project', rev: this.rev })
  }
  releaseReplies() {
    this.holdReplies = false
    for (const r of this.replies.splice(0)) r()
  }
  flushWs() {
    for (const { ev, to } of this.wsQueue.splice(0)) for (const c of to) c.getState().handleEvent(ev)
  }
  client(): Store {
    const store = createStudioStore(this.api())
    this.clients.push(store)
    return store
  }
}

const shown = (s: Store) => s.getState().sequences.get(SEQ)
/** Item ids shown on the timeline (substring checks on the JSON can hit random track ids). */
const itemIds = (s: Store) => (shown(s)?.tracks ?? []).flatMap((t) => t.items.map((i) => i.id))

describe('studio store (R29: confirmed + pending)', () => {
  it('applies an edit optimistically before the server answers', async () => {
    fresh()
    const srv = new FakeServer()
    srv.holdReplies = true
    const store = srv.client()
    await store.getState().load()
    const p = store.getState().applyLocal([clip('c1', 0)])
    expect(itemIds(store)).toContain('c1')
    srv.releaseReplies()
    await p
    expect(shown(store)).toEqual(srv.state.sequences.get(SEQ))
    expect(store.getState().toast).toBeNull()
  })

  it('rolls an edit back to the server state on 409 and shows the fixed toast', async () => {
    fresh()
    const srv = new FakeServer()
    srv.rejectNext = 1
    const store = srv.client()
    await store.getState().load()
    await store.getState().applyLocal([clip('c1', 0)])
    expect(shown(store)).toEqual(srv.state.sequences.get(SEQ))
    expect(itemIds(store)).not.toContain('c1')
    expect(store.getState().toast).toBe(TOAST_CONFLICT)
    expect(TOAST_CONFLICT).toBe('Your edit was not applied. This was changed meanwhile. You see the latest now: try again.')
  })

  it('an edit the core never got is taken back, and the toast says OVS is not answering', async () => {
    fresh()
    const srv = new FakeServer()
    const store = srv.client()
    await store.getState().load()
    srv.gone = true
    await store.getState().applyLocal([clip('c1', 0)]).catch(() => undefined)
    expect(itemIds(store)).not.toContain('c1')
    expect(store.getState().toast).toBe(en.store.editFailed(en.errors.unreachable))
  })

  it('a timeline with a size of its own is shown with it, however it came to be the one shown', async () => {
    fresh()
    const srv = new FakeServer()
    srv.commit([{ op: 'addSequence', sequence: { id: 'tall', name: 'Tall', tracks: [], markers: [], comments: [], size: { width: 1080, height: 1920 } } } as unknown as Op], agent)
    const store = srv.client()
    await store.getState().load()
    const size = () => [store.getState().currentSequence, store.getState().project!.width, store.getState().project!.height]
    expect(size()).toEqual([SEQ, 1920, 1080])
    store.getState().setCurrentSequence('tall')
    expect(size()).toEqual(['tall', 1080, 1920])
    store.getState().handleEvent({ type: 'timeline', sequence: SEQ } as never)
    expect(size()).toEqual([SEQ, 1920, 1080])
    store.getState().showSequence('tall')
    expect(size()).toEqual(['tall', 1080, 1920])
    expect([srv.state.project.width, srv.state.project.height]).toEqual([1920, 1080])
  })

  it('an edit on a track that is locked says which track, not that something changed meanwhile', async () => {
    fresh()
    const srv = new FakeServer()
    const store = srv.client()
    await store.getState().load()
    srv.commit([{ op: 'setTrack', sequence: SEQ, track: TRACK, patch: { locked: true } }], agent)
    await store.getState().applyLocal([clip('c1', 0)])
    expect(store.getState().toast).toBe(en.store.editFailed(en.timeline.trackLocked(seq.tracks[0]!.name)))
  })

  it('applies two WS ops events in order and matches the server', async () => {
    fresh()
    const srv = new FakeServer()
    const store = srv.client()
    await store.getState().load()
    srv.commit([clip('c1', 0)], agent)
    srv.commit([{ op: 'moveItem', sequence: SEQ, item: 'c1', start: 90, expect: 1 }], agent)
    expect(shown(store)).toEqual(srv.state.sequences.get(SEQ))
  })

  it('keeps an agent change that arrives while our POST is in flight (both changes present)', async () => {
    fresh()
    const srv = new FakeServer()
    srv.holdReplies = true
    const store = srv.client()
    await store.getState().load()
    const p = store.getState().applyLocal([clip('c1', 0)])
    srv.commit([clip('c2', 100)], agent) // lands on the server while our reply is pending
    const mid = itemIds(store)
    expect(mid).toContain('c1')
    expect(mid).toContain('c2')
    srv.releaseReplies()
    await p
    expect(shown(store)).toEqual(srv.state.sequences.get(SEQ))
    expect(store.getState().toast).toBeNull()
  })

  it.each([
    ['reply before echo', true],
    ['echo before reply', false],
  ])('applies our own edit exactly once (%s)', async (_n, replyFirst) => {
    fresh()
    const srv = new FakeServer()
    srv.deferWs = true
    srv.holdReplies = true
    const store = srv.client()
    await store.getState().load()
    const gets = srv.projectGets
    const p = store.getState().applyLocal([clip('c1', 0), vol('c1', -3)])
    if (replyFirst) {
      srv.releaseReplies()
      await p
      srv.flushWs()
    } else {
      srv.flushWs()
      srv.releaseReplies()
      await p
    }
    expect(shown(store)).toEqual(srv.state.sequences.get(SEQ))
    expect(srv.projectGets).toBe(gets) // no re-sync was needed: nothing was applied twice
    expect(store.getState().toast).toBeNull()
  })

  it('two windows of the same human sending identical batches both converge', async () => {
    fresh()
    const srv = new FakeServer()
    const a = srv.client()
    const b = srv.client()
    await a.getState().load()
    await b.getState().load()
    srv.commit([clip('c1', 0)], agent)
    srv.deferWs = true
    srv.holdReplies = true
    const pa = a.getState().applyLocal([vol('c1', -6)])
    const pb = b.getState().applyLocal([vol('c1', -6)]) // identical ops, same actor, different clientBatchId
    srv.flushWs()
    srv.releaseReplies()
    await Promise.all([pa, pb])
    const server = srv.state.sequences.get(SEQ)
    expect(shown(a)).toEqual(server)
    expect(shown(b)).toEqual(server)
    expect(server!.tracks[0]!.items[0]!.version).toBe(3) // both really applied on the server, once each
  })

  it('a 409 on batch 1 leaves batch 2 shown and later confirmed', async () => {
    fresh()
    const srv = new FakeServer()
    srv.holdReplies = true
    const store = srv.client()
    await store.getState().load()
    srv.rejectNext = 1
    const p1 = store.getState().applyLocal([clip('c1', 0)])
    const p2 = store.getState().applyLocal([clip('c2', 100)])
    expect(itemIds(store)).toContain('c2')
    srv.releaseReplies()
    await Promise.all([p1, p2])
    const s = itemIds(store)
    expect(s).not.toContain('c1')
    expect(s).toContain('c2')
    expect(shown(store)).toEqual(srv.state.sequences.get(SEQ))
    expect(store.getState().toast).toBe(TOAST_CONFLICT)
  })

  it('a re-sync during an in-flight batch converges (own edit not lost, not doubled)', async () => {
    fresh()
    const srv = new FakeServer()
    srv.holdReplies = true
    srv.deferWs = true
    const store = srv.client()
    await store.getState().load()
    const p = store.getState().applyLocal([clip('c1', 0)])
    await store.getState().resync() // snapshot already contains c1 (server applied it); reply still pending
    expect(shown(store)).toEqual(srv.state.sequences.get(SEQ))
    srv.releaseReplies()
    await p
    srv.flushWs() // the late echo of an already-snapshotted batch must be ignored
    await store.getState().whenIdle()
    expect(shown(store)).toEqual(srv.state.sequences.get(SEQ))
  })

  it('a re-sync keeps a batch whose POST has not resolved and the server has not seen yet', async () => {
    fresh()
    const srv = new FakeServer()
    const store = srv.client()
    await store.getState().load()
    // Server-side the batch is not applied yet: make the API hang before committing.
    let go!: () => void
    const gate = new Promise<void>((r) => (go = r))
    const real = srv.api()
    const api = { get: real.get, post: async (p: string, b?: unknown) => (await gate, real.post(p, b)) } as Api
    const slow = createStudioStore(api)
    srv.clients.push(slow)
    await slow.getState().load()
    const p = slow.getState().applyLocal([clip('c1', 0)])
    await slow.getState().resync()
    expect(itemIds(slow)).toContain('c1') // still shown from pending
    go()
    await p
    expect(shown(slow)).toEqual(srv.state.sequences.get(SEQ))
  })

  it('an event already contained in the snapshot is not applied twice (addItem would fail or duplicate)', async () => {
    fresh()
    const srv = new FakeServer()
    srv.deferWs = true
    const store = srv.client()
    await store.getState().load()
    srv.commit([clip('c1', 0)], agent) // server has it; the WS message is still in flight
    await store.getState().resync() // snapshot (rev 1) already contains c1
    const gets = srv.projectGets
    srv.flushWs() // the late event, rev 1 <= snapshot rev: dropped
    await store.getState().whenIdle()
    expect(srv.projectGets).toBe(gets) // no recovery re-sync was needed
    expect(shown(store)).toEqual(srv.state.sequences.get(SEQ))
    expect(shown(store)!.tracks[0]!.items).toHaveLength(1)
  })

  it('a gap in revisions triggers a re-sync', async () => {
    fresh()
    const srv = new FakeServer()
    srv.deferWs = true
    const store = srv.client()
    await store.getState().load()
    srv.commit([clip('c1', 0)], agent) // rev 1: never delivered
    srv.commit([clip('c2', 100)], agent) // rev 2 arrives alone
    const gets = srv.projectGets
    const queued = srv['wsQueue' as keyof FakeServer] as unknown as { ev: OpsEvent }[]
    store.getState().handleEvent(queued[1]!.ev)
    await store.getState().whenIdle()
    expect(srv.projectGets).toBeGreaterThan(gets)
    expect(shown(store)).toEqual(srv.state.sequences.get(SEQ))
  })

  it('an own echo delivered DURING a re-sync fetch (reply still pending) is applied exactly once', async () => {
    fresh()
    const srv = new FakeServer()
    srv.deferWs = true
    srv.holdReplies = true
    const store = srv.client()
    await store.getState().load()
    const p = store.getState().applyLocal([clip('c1', 0)]) // server applied it (rev 1); reply withheld
    srv.holdGets = true
    const sync = store.getState().resync() // snapshot fetch is in progress
    srv.flushWs() // our echo arrives mid-fetch
    srv.releaseGets()
    await sync
    expect(shown(store)).toEqual(srv.state.sequences.get(SEQ))
    srv.releaseReplies()
    await p
    expect(shown(store)).toEqual(srv.state.sequences.get(SEQ))
    expect(shown(store)!.tracks[0]!.items).toHaveLength(1)
    // nothing is left pending: a follow-up edit is accepted and the view stays equal to the server
    srv.holdReplies = false
    await store.getState().applyLocal([clip('c2', 100)])
    expect(store.getState().toast).toBeNull()
    expect(shown(store)).toEqual(srv.state.sequences.get(SEQ))
  })

  it('an own batch already in the snapshot is dropped when its reply rev <= confirmed rev (no echo yet)', async () => {
    fresh()
    const srv = new FakeServer()
    srv.deferWs = true
    srv.holdReplies = true
    const store = srv.client()
    await store.getState().load()
    const p = store.getState().applyLocal([clip('c1', 0)])
    await store.getState().resync() // snapshot has c1; display transiently keeps the batch
    srv.releaseReplies()
    await p // reply rev 1 <= confirmed rev 1: dropped
    expect(shown(store)).toEqual(srv.state.sequences.get(SEQ))
    srv.flushWs() // late echo: dropped by rev
    expect(shown(store)).toEqual(srv.state.sequences.get(SEQ))
    expect(store.getState().toast).toBeNull()
  })

  it('rapid agent events during a fetch do not livelock the re-sync and converge', async () => {
    fresh()
    const srv = new FakeServer()
    const store = srv.client()
    await store.getState().load()
    srv.holdGets = true
    const gets = srv.projectGets
    const sync = store.getState().resync()
    for (let i = 0; i < 20; i++) srv.commit([clip('c' + i, i * 40)], agent) // delivered live, buffered by the store
    srv.releaseGets()
    await sync
    await store.getState().whenIdle()
    expect(shown(store)).toEqual(srv.state.sequences.get(SEQ))
    expect(shown(store)!.tracks[0]!.items).toHaveLength(20)
    expect(srv.projectGets - gets).toBeLessThanOrEqual(2)
  })

  it('no toast for a batch that is already confirmed when a foreign event rebases', async () => {
    fresh()
    const srv = new FakeServer()
    srv.deferWs = true
    srv.holdReplies = true
    const store = srv.client()
    await store.getState().load()
    const p = store.getState().applyLocal([clip('c1', 0)])
    await store.getState().resync()
    srv.releaseReplies()
    await p
    srv.commit([clip('c2', 100)], agent)
    srv.flushWs()
    expect(store.getState().toast).toBeNull()
    expect(shown(store)).toEqual(srv.state.sequences.get(SEQ))
  })

  it('a project opened elsewhere makes this client re-sync', async () => {
    fresh()
    const srv = new FakeServer()
    const store = srv.client()
    await store.getState().load()
    srv.reopen()
    await store.getState().whenIdle()
    expect(store.getState().project?.name).toBe('Other')
    expect(store.getState().sequences.get(store.getState().project!.mainSequence)).toEqual(srv.state.sequences.get(srv.state.project.mainSequence))
  })

  it('an ops event arriving during the very first load fetch is buffered, not dropped', async () => {
    fresh()
    const srv = new FakeServer()
    const real = srv.api()
    let go!: () => void
    const gate = new Promise<void>((r) => (go = r))
    let held = false
    // The snapshot is captured BEFORE the commit but delivered after it (a slow response).
    const api = {
      ...real,
      get: async (p: string) => {
        const r = await real.get(p)
        if (p.startsWith('/api/sequence/') && !held) {
          held = true
          await gate
        }
        return r
      },
    } as Api
    const store = createStudioStore(api)
    srv.clients.push(store)
    const loading = store.getState().load()
    await new Promise((r) => setTimeout(r, 10))
    srv.commit([clip('c1', 0)], agent) // confirmed is still null here
    go()
    await loading
    await store.getState().whenIdle()
    expect(shown(store)).toEqual(srv.state.sequences.get(SEQ))
    expect(itemIds(store)).toContain('c1')
  })
})

describe('history events (I6)', () => {
  it('merges the entry summaries an event carries without refetching; a bare event reloads the summary', async () => {
    const gets: string[] = []
    const h = { kind: 'human' as const, name: 'user' }
    const api = {
      get: async (path: string) => {
        gets.push(path)
        return { entries: [{ id: 'z', actor: h, runId: null, description: 'reloaded', at: '', undone: false }], runs: [] }
      },
      post: async () => ({}),
    } as unknown as Api
    const store = createStudioStore(api)
    const e1 = { id: 'e1', actor: h, runId: null, description: 'Move', at: '1', undone: false }
    store.getState().handleEvent({ type: 'history', entries: [e1] })
    store.getState().handleEvent({ type: 'history', entries: [{ id: 'u1', actor: h, runId: null, description: 'Undo: Move', at: '2', undone: false, undoOf: { entryId: 'e1' } }, { ...e1, undone: true }], runs: [{ id: 'r1', actor: h, description: 'run', startedAt: '0', endedAt: null }] })
    expect(gets).toEqual([])
    const { entries, runs } = store.getState().history
    expect(entries.map((e) => [e.id, e.undone])).toEqual([['e1', true], ['u1', false]])
    expect(runs.map((r) => r.id)).toEqual(['r1'])
    store.getState().handleEvent({ type: 'history' })
    await store.getState().whenIdle()
    expect(gets).toEqual(['/api/health', '/api/history?summary=1'])
    expect(store.getState().history.entries.map((e) => e.description)).toEqual(['reloaded'])
  })
})

describe('an edit still being made (a key held down)', () => {
  const to = (start: number) => (all: ReadonlyMap<string, Sequence>): Op[] => (all.get(SEQ)!.tracks.some((t) => t.items.some((i) => i.id === 'c1' && i.start === start)) ? [] : [{ op: 'moveItem', sequence: SEQ, item: 'c1', start }])
  const at = (s: Store) => shown(s)!.tracks.flatMap((t) => t.items).find((i) => i.id === 'c1')!.start
  const ready = async () => {
    fresh()
    const srv = new FakeServer()
    const s = srv.client()
    await s.getState().load()
    await s.getState().applyLocal([clip('c1', 0)])
    return { srv, s, posts: srv.posts }
  }

  it('shows at once and is sent as one when it is over; back where it began it is none', async () => {
    const { srv, s, posts } = await ready()
    for (const n of [1, 2, 3]) s.getState().holdLocal('a', to(n))
    expect(at(s)).toBe(3)
    expect(srv.posts).toBe(posts)
    await s.getState().sendHeld()
    expect([srv.posts, srv.rev]).toEqual([posts + 1, 2])
    await s.getState().sendHeld()
    s.getState().holdLocal('a', to(9))
    s.getState().holdLocal('a', to(3))
    await s.getState().sendHeld()
    expect([srv.posts, at(s)]).toEqual([posts + 1, 3])
  })

  it('stays on top of what others change, and of a fresh read of the project', async () => {
    const { srv, s, posts } = await ready()
    s.getState().holdLocal('a', to(5))
    srv.commit([clip('x1', 300)], agent)
    await s.getState().resync()
    expect(at(s)).toBe(5)
    expect(itemIds(s)).toContain('x1')
    await s.getState().sendHeld()
    expect([srv.posts, at(s)]).toEqual([posts + 1, 5])
  })

  it('goes before the next edit, whichever that is', async () => {
    const { srv, s, posts } = await ready()
    s.getState().holdLocal('a', to(5))
    s.getState().holdLocal('b', to(6))
    expect(srv.posts).toBe(posts + 1)
    await s.getState().applyLocal([clip('c2', 300)])
    await s.getState().whenIdle()
    expect([srv.posts, at(s)]).toEqual([posts + 3, 6])
    expect(srv.state.sequences.get(SEQ)!.tracks.flatMap((t) => t.items).find((i) => i.id === 'c1')!.start).toBe(6)
  })

  it('is taken back, and says so, when an agent has started to work', async () => {
    const { srv, s, posts } = await ready()
    s.getState().holdLocal('a', to(5))
    s.getState().handleEvent({ type: 'agent_work', editing: [{ actor: 'Claude', runId: 'r1', description: 'Cut', sinceSec: 1 }], stopped: null })
    await s.getState().sendHeld()
    expect([srv.posts, at(s)]).toEqual([posts, 0])
    expect(s.getState().toast).toMatch(/^Your edit was not applied\./)
  })
})

describe('agents at work (spec: agent chains)', () => {
  it('an AgentWorking refusal shows the bar and says that the edit was not made', async () => {
    fresh()
    const srv = new FakeServer()
    const s = srv.client()
    await s.getState().load()
    srv.agentWorking = true
    await s.getState().applyLocal([clip('c1', 0)])
    await s.getState().whenIdle()
    expect(s.getState().agentWork.editing).toHaveLength(1)
    expect(s.getState().toast).toMatch(/^Your edit was not applied\. The agent is working\./)
    expect(itemIds(s)).not.toContain('c1')
  })

  it("while an agent works the user's edits are not sent", async () => {
    fresh()
    const srv = new FakeServer()
    const s = srv.client()
    await s.getState().load()
    s.getState().handleEvent({ type: 'agent_work', editing: [{ actor: 'Claude', runId: 'r1', description: 'Cut', sinceSec: 1 }], stopped: null })
    const before = srv.posts
    await s.getState().applyLocal([clip('c1', 0)])
    expect(srv.posts).toBe(before)
    expect(s.getState().toast).toMatch(/^Your edit was not applied\. The agent is working\./)
    s.getState().handleEvent({ type: 'agent_work', editing: [], stopped: null })
    await s.getState().applyLocal([clip('c2', 0)])
    expect(srv.posts).toBe(before + 1)
  })
})


describe('ids made once (live check L3)', () => {
  const noId = (start: number): Op => {
    const op = clip('x', start) as Extract<Op, { op: 'addItem' }>
    const { id: _id, ...item } = op.item
    return { ...op, item }
  }
  const serverIds = (srv: FakeServer) => srv.state.sequences.get(SEQ)!.tracks.flatMap((t) => t.items.map((i) => i.id))

  it('a clip the user adds without an id has the same id here and in the core, before the core answers', async () => {
    fresh()
    const srv = new FakeServer()
    const store = srv.client()
    await store.getState().load()
    srv.holdReplies = true
    srv.deferWs = true
    const p = store.getState().applyLocal([noId(0)])
    await Promise.resolve()
    expect(itemIds(store)).toHaveLength(1)
    expect(itemIds(store)).toEqual(serverIds(srv))
    srv.releaseReplies()
    srv.flushWs()
    await p
    expect(itemIds(store)).toEqual(serverIds(srv))
  })

  it("an agent's clip sent without an id shows with the core's id", async () => {
    fresh()
    const srv = new FakeServer()
    const store = srv.client()
    await store.getState().load()
    srv.commit([noId(0)], agent)
    expect(itemIds(store)).toHaveLength(1)
    expect(itemIds(store)).toEqual(serverIds(srv))
  })
})

// 2d UX: the guides and the control editor hold asset ids of the open project; another project drops them. While the
// editor is open the playhead stays put, and the refusal is noted for the transport's hint.
describe('studio store: the control editor and the project', () => {
  it('another project closes the control editor and clears the guides', async () => {
    fresh()
    const srv = new FakeServer()
    const store = srv.client()
    await store.getState().load()
    store.setState({ guides: { sdxl: [{ key: 'g1', kind: 'pose', source: 'frame', map: 'm1', strength: 1.2, start: 0, end: 1 }] }, controlEdit: { asset: 'm1', model: 'sdxl', key: 'g1' } })
    // A re-sync of the same project keeps them.
    await store.getState().resync()
    expect(store.getState().controlEdit).not.toBeNull()
    srv.dir = '/q'
    srv.reopen()
    await store.getState().whenIdle()
    expect(store.getState().controlEdit).toBeNull()
    expect(store.getState().guides).toEqual({})
  })

  // 3a review: the Generate form holds asset ids too (an asset input); another project starts it empty, while leaving
  // the tab (or a re-sync) keeps it.
  it('another project empties the Generate form and closes Show recipe', async () => {
    fresh()
    const srv = new FakeServer()
    const store = srv.client()
    await store.getState().load()
    store.setState({ generateForm: { chosen: 'whisper', values: { whisper: { audio: 'a1' } }, picked: {} }, recipeView: 'a1' })
    // The Technique view's values hold asset ids too; a Save as technique… asks about an asset of this project.
    store.setState({ techniqueForm: { on: true, chosen: 't', values: { t: { photo: 'a1' } }, ran: null }, saveTechnique: { asset: 'a1' } })
    await store.getState().resync()
    expect(store.getState().generateForm.chosen).toBe('whisper')
    srv.dir = '/q'
    srv.reopen()
    await store.getState().whenIdle()
    expect(store.getState().generateForm).toEqual({ chosen: null, values: {}, picked: {} })
    expect(store.getState().recipeView).toBeNull()
    expect(store.getState().techniqueForm).toEqual({ on: false, chosen: null, values: {}, ran: null })
    expect(store.getState().saveTechnique).toBeNull()
  })

  // 3b live check: a toast about the project left ("this project now uses version 2") must not follow into another.
  it('another project closes the toast; a re-sync keeps it', async () => {
    fresh()
    const srv = new FakeServer()
    const store = srv.client()
    await store.getState().load()
    store.getState().showToast('This project now uses version 2 of Neon.')
    await store.getState().resync()
    expect(store.getState().toast).toBe('This project now uses version 2 of Neon.')
    srv.dir = '/q'
    srv.reopen()
    await store.getState().whenIdle()
    expect(store.getState().toast).toBeNull()
  })

  // Another window, a second launch or an agent opens it: nothing here has emptied the store first.
  it('another project opened elsewhere takes nothing of the last one along', async () => {
    fresh()
    const srv = new FakeServer()
    const s = srv.client()
    await s.getState().load()
    await s.getState().applyLocal([clip('c1', 0)])
    s.setState({ selection: ['c1'], cuts: ['x'], playhead: 77, playing: true, vfxTarget: { item: 'c1' } as never, vfxShow: { item: 'c1' } as never })
    // A key is held down: the name of the last project, half typed.
    s.getState().holdLocal('name', () => [{ op: 'setTrack', sequence: SEQ, track: TRACK, patch: { name: 'Mine' } }])
    const before = srv.posts
    // A copy of the project: its timelines and tracks have the same ids.
    srv.state = { project: { ...srv.state.project, id: 'copy' }, sequences: srv.state.sequences }
    srv.dir = '/q'
    await s.getState().resync()
    expect(s.getState()).toMatchObject({ dir: '/q', selection: [], cuts: [], playhead: 0, playing: false, vfxTarget: null, vfxShow: null })
    expect(shown(s)!.tracks[0]!.name).not.toBe('Mine')
    await s.getState().sendHeld()
    expect(srv.posts).toBe(before)
  })

  it('another project marks its history as on its way until the side read lands; a re-sync does not', async () => {
    fresh()
    const srv = new FakeServer()
    const store = srv.client()
    await store.getState().load()
    expect(store.getState().historyWaiting).toBe(false)
    await store.getState().resync()
    expect(store.getState().historyWaiting).toBe(false)
    srv.dir = '/q'
    await store.getState().resync()
    expect(store.getState().historyWaiting).toBe(true)
    await store.getState().refreshSide()
    expect(store.getState().historyWaiting).toBe(false)
    // Opened elsewhere (a `project` event): the side data is read again too, so History does not wait forever.
    srv.dir = '/r'
    srv.reopen()
    await store.getState().whenIdle()
    expect(store.getState().dir).toBe('/r')
    expect(store.getState().historyWaiting).toBe(false)
  })

  it('a project closed in any window shows the welcome screen there, and a project opened after it shows again', async () => {
    fresh()
    const srv = new FakeServer()
    const store = srv.client()
    await store.getState().load()
    store.setState({ selection: ['c1'], controlEdit: { asset: 'm1', model: 'sdxl', key: 'g1' }, recipeView: 'a1' })
    srv.close()
    await store.getState().whenIdle()
    const s = store.getState()
    expect(s.project).toBeNull()
    expect(s.dir).toBeNull()
    expect(s.sequences.size).toBe(0)
    expect(s.currentSequence).toBeNull()
    expect(s.selection).toEqual([])
    expect(s.controlEdit).toBeNull()
    expect(s.recipeView).toBeNull()
    // No project is not an error: a load on the welcome screen resolves.
    await expect(store.getState().load()).resolves.toBeUndefined()
    // Edits have nowhere to go.
    await store.getState().applyLocal([clip('c9', 0)])
    expect(srv.posts).toBe(0)
    srv.closed = false
    srv.dir = '/q'
    srv.reopen()
    await store.getState().whenIdle()
    expect(store.getState().project?.name).toBe('Other')
    expect(store.getState().dir).toBe('/q')
  })

  it('with no project open, nothing is asked that only a project can answer (each would stand in the console as an error)', async () => {
    fresh()
    const srv = new FakeServer()
    srv.closed = true
    const store = srv.client()
    const ofProject = () => srv.asked.filter((p) => p === '/api/project' || p === '/api/comments' || p.startsWith('/api/history') || p.startsWith('/api/sequence'))
    await store.getState().load()
    expect(store.getState().dir).toBeNull()
    expect(ofProject()).toEqual([])
    expect(srv.asked).toContain('/api/agents')
    // Opened, then closed again: only while it is open.
    srv.closed = false
    srv.reopen()
    await store.getState().whenIdle()
    expect(ofProject()).toEqual(expect.arrayContaining(['/api/project', '/api/comments', '/api/history?summary=1']))
    srv.asked = []
    // Its last lines can come before the word that it is closed.
    srv.closed = true
    store.getState().handleEvent({ type: 'history' })
    store.getState().handleEvent({ type: 'comments', sequence: 's' })
    srv.close()
    await store.getState().whenIdle()
    expect(store.getState().dir).toBeNull()
    expect(ofProject()).toEqual([])
  })

  it('a recording that waits for its closed project says so, with Open; when it is added later, that is said too', () => {
    fresh()
    const store = new FakeServer().client()
    const view = (phase: string, result: unknown) => ({
      id: 'r1', phase, by: { kind: 'human', name: 'user' }, note: null, sources: { screen: null, systemSound: true, webcam: null, mic: null },
      timeline: true, sequence: 's', dir: 'media/recordings/x', askedAt: 0, startedAt: 0, reason: null, error: null, utcOffsetMin: 0, result, elapsedMs: 0, at: 0,
    })
    const waiting = { assets: [], tracks: [], clips: [], skipped: [], waitingFor: 'C:\\work\\Intro', waitingForName: 'Intro' }
    store.getState().handleEvent({ type: 'recording', recording: view('saving', null), recorder: true })
    expect(store.getState().toast).toBeNull()
    store.getState().handleEvent({ type: 'recording', recording: view('done', waiting), recorder: true })
    expect(store.getState().toast).toBe("Recording kept in its project: Intro. It's added when you open Intro.")
    expect(store.getState().toastAbout).toEqual({ open: { dir: 'C:\\work\\Intro' } })
    // The same view again (a reconnect) does not say it twice.
    store.getState().dismissToast()
    store.getState().handleEvent({ type: 'recording', recording: view('done', waiting), recorder: true })
    expect(store.getState().toast).toBeNull()
    // A saved recording with its assets says nothing here (the recording bar shows it).
    store.getState().handleEvent({ type: 'recording', recording: { ...view('done', { assets: [] }), id: 'r2' }, recorder: true })
    expect(store.getState().toast).toBeNull()
    store.getState().handleEvent({ type: 'recording_added', id: 'r1', project: 'C:\\work\\Intro', projectName: 'Intro' })
    expect(store.getState().toast).toBe('Recording added: Intro')
    // No name known: the folder's.
    store.getState().handleEvent({ type: 'recording_added', id: 'r3', project: 'C:\\work\\Demo', projectName: null })
    expect(store.getState().toast).toBe('Recording added: Demo')
  })

  it('the playhead stays put while the control editor is open', async () => {
    fresh()
    const store = new FakeServer().client()
    store.getState().setPlayhead(10)
    store.setState({ controlEdit: { asset: 'm1' } })
    store.getState().setPlayhead(50)
    expect(store.getState().playhead).toBe(10)
    expect(store.getState().playLockHint).toBeGreaterThan(0)
    store.setState({ controlEdit: null })
    store.getState().setPlayhead(50)
    expect(store.getState().playhead).toBe(50)
  })
})

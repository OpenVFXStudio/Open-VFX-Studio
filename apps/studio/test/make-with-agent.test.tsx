// "Make with agent" (Transitions, Effects): the user says there what they want, and OVS hands the whole request over: to
// the agent here as a message, to one in its own app as a comment it reads (get_pending_edits), with a sentence to paste.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { createProject, type ClipItem } from '@ovs/project'
import { EMPTY_CHAT } from '../src/chat'
import { resetEffectCatalog } from '../src/effectCatalog'
import { ChatPanel } from '../src/panels/ChatPanel'
import { readDraftsAgain } from '../src/panels/agent/drafts'
import { TransitionsPanel } from '../src/panels/TransitionsPanel'
import { useStudio } from '../src/store'
import { EffectsLibrary } from '../src/workspace/EffectsLibrary'

const T = { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 }
const clip = (id: string, start: number): ClipItem => ({ id, type: 'clip', start, version: 1, asset: 'a', in: 100, out: 200, volumeDb: 0, transform: T })
const SETTINGS = { agent: 'claude', talk: 'here', customCommand: null, autoApproveOvsTools: true, claudeAuth: 'plan', keys: { anthropic: false, openai: false } }
const OUTSIDE = [{ id: 'a1', client: 'claude-code', connectedAt: '' }]
const SAY = 'Do the requests I left in OVS.'

let posts: { url: string; body: any }[]
let refuse: Record<string, { status: number; code: string }>
let settings: Record<string, unknown>
let release: (() => void) | null

async function open(extra: object = {}, clips = [clip('p', 0), clip('q', 100), clip('r', 400)]) {
  const p = createProject('T')
  const seq = { ...p.sequence, id: 's', tracks: [{ id: 'V1', kind: 'video' as const, name: 'V1', muted: false, items: clips }] }
  const a = { id: 'a', path: 'beach.mp4', kind: 'video' as const, durationFrames: 900, srcFps: 30, width: 16, height: 9, hasAudio: true, vfr: false, proxy: null, meta: {} }
  const project = { ...p.project, fps: 30, assets: { a }, sequenceIds: ['s'], mainSequence: 's' }
  vi.stubGlobal('fetch', async (url: string, init?: { method?: string; body?: string }) => {
    const u = String(url)
    const ok = (v: unknown) => new Response(JSON.stringify(v), { status: 200 })
    if (init?.method === 'POST') {
      posts.push({ url: u, body: JSON.parse(init.body ?? '{}') })
      if (release === null && u === '/api/comments' && refuse.wait) await new Promise<void>((r) => (release = r))
      const no = refuse[u]
      if (no) return new Response(JSON.stringify({ error: { code: no.code, message: no.code } }), { status: no.status })
      return ok({})
    }
    if (u === '/api/settings') return ok(settings)
    if (u === '/api/effects') return ok({ builtin: [], kept: [], project: [] })
    if (u === '/api/project') return ok({ dir: '/p', project, rev: 0 })
    if (u.startsWith('/api/sequence/')) return ok({ ...seq, rev: 0 })
    return ok({ jobs: [], comments: [], agents: [], entries: [], runs: [] })
  })
  await useStudio.getState().load()
  useStudio.setState({ lang: 'en', selection: [], cuts: [], playhead: 130, toast: null, agentSettings: null, agentDraft: null, handedRequest: null, agentOpen: false, chat: EMPTY_CHAT, comments: [], agents: [], ...extra })
}
const say = (words: string) => {
  fireEvent.click(screen.getByRole('button', { name: 'Make with agent' }))
  const line = screen.getByRole('textbox', { name: 'Tell the agent what it should do' })
  expect(document.activeElement).toBe(line)
  fireEvent.change(line, { target: { value: words } })
  return line
}
const send = () => fireEvent.click(screen.getByRole('button', { name: 'Send' }))
const done = () => waitFor(() => expect(screen.queryByRole('textbox', { name: 'Tell the agent what it should do' })).toBeNull())

beforeEach(() => {
  posts = []
  refuse = {}
  settings = { ...SETTINGS }
  release = null
  resetEffectCatalog()
  localStorage.clear()
  HTMLCanvasElement.prototype.getContext = (() => null) as never
})
afterEach(() => {
  cleanup()
  readDraftsAgain(true)
  vi.unstubAllGlobals()
})

describe('the agent here', () => {
  it('gets the whole request as a message at once: what, and which cut by its time', async () => {
    await open()
    render(<TransitionsPanel />)
    say('tears away like paper')
    send()
    await done()
    expect(posts).toEqual([{ url: '/api/chat/prompt', body: { text: 'Make a new transition page and put it on the cut at 00:00:03:10: tears away like paper' } }])
    expect(useStudio.getState()).toMatchObject({ agentOpen: true, agentDraft: null, handedRequest: null })
  })

  it('names every cut that is chosen', async () => {
    await open({ cuts: ['p', 'q'] }, [clip('p', 0), clip('q', 100), clip('r', 200)])
    render(<TransitionsPanel />)
    say('ink')
    send()
    await done()
    expect(posts[0]!.body.text).toBe('Make a new transition page and put it on the cut at 00:00:03:10, 00:00:06:20: ink')
  })

  it('that cannot start yet has the request in its message box, whole', async () => {
    settings = { ...SETTINGS, claudeAuth: 'apiKey' }
    await open()
    render(<TransitionsPanel />)
    say('ink')
    send()
    await done()
    expect(posts).toEqual([])
    expect(useStudio.getState().agentDraft).toBe('Make a new transition page and put it on the cut at 00:00:03:10: ink')
  })

  it('that did not take it leaves the request in the message box and says why', async () => {
    refuse['/api/chat/prompt'] = { status: 500, code: 'Internal' }
    await open()
    render(<TransitionsPanel />)
    say('ink')
    send()
    await waitFor(() => expect(useStudio.getState().agentDraft).toContain(': ink'))
    expect(useStudio.getState().toast).toBeTruthy()
  })
})

describe('an agent in its own app', () => {
  it('gets a comment on the cut, with its picture, and the window has the sentence to paste', async () => {
    await open({ agents: OUTSIDE })
    render(<TransitionsPanel />)
    say('tears away like paper')
    send()
    await done()
    expect(posts).toEqual([
      { url: '/api/comments', body: { sequence: 's', actor: expect.anything(), captureFrame: true, comment: { at: 100, text: 'Make a new transition page and put it on the cut at 00:00:03:10: tears away like paper', region: null, drawing: null, itemIds: ['p', 'q'] } } },
      { url: '/api/send-to-agent', body: { sequence: 's', mode: 'connected' } },
    ])
    expect(useStudio.getState()).toMatchObject({ agentOpen: true, handedRequest: SAY, toast: null })
  })

  it('has it waiting when none is connected at the moment', async () => {
    settings = { ...SETTINGS, talk: 'ownApp' }
    refuse['/api/send-to-agent'] = { status: 409, code: 'NoAgent' }
    await open()
    render(<TransitionsPanel />)
    say('ink')
    send()
    await done()
    expect(useStudio.getState()).toMatchObject({ handedRequest: SAY, toast: null })
  })

  it('a request that could not be left stays in the line, and it says so', async () => {
    refuse['/api/comments'] = { status: 500, code: 'Internal' }
    await open({ agents: OUTSIDE })
    render(<TransitionsPanel />)
    const line = say('ink') as HTMLInputElement
    send()
    await waitFor(() => expect(useStudio.getState().toast).toBeTruthy())
    expect(line.isConnected && line.value).toBe('ink')
    expect(useStudio.getState().handedRequest).toBeNull()
  })

  it('is asked once, however often Send is pressed', async () => {
    refuse.wait = { status: 0, code: '' }
    await open({ agents: OUTSIDE })
    render(<TransitionsPanel />)
    const line = say('ink')
    send()
    fireEvent.submit(line.closest('form')!)
    await waitFor(() => expect(release).not.toBeNull())
    release!()
    await done()
    expect(posts.filter((p) => p.url === '/api/comments')).toHaveLength(1)
  })

  it('the open window turns to the sentence, which goes away once every request is done', async () => {
    const comment = { id: 'c1', at: 0, text: 'x', region: null, drawing: null, itemIds: [], screenshot: null, author: 'you', status: 'sent', resolution: null, createdAt: '', sequence: 's' }
    await open({ agentSettings: SETTINGS, comments: [comment] })
    render(<ChatPanel />)
    expect(screen.queryByRole('region', { name: 'Your request' })).toBeNull()
    act(() => useStudio.setState({ handedRequest: SAY }))
    expect((await screen.findByRole('region', { name: 'Your request' })).textContent).toContain(SAY)
    act(() => useStudio.setState({ comments: [{ ...comment, status: 'resolved' }] as never }))
    expect(screen.queryByRole('region', { name: 'Your request' })).toBeNull()
  })
})

describe('the line', () => {
  it('opens and closes with its button, Escape closes it, and nothing empty is sent', async () => {
    await open()
    render(<TransitionsPanel />)
    const line = say('  ')
    expect((screen.getByRole('button', { name: 'Send' }) as HTMLButtonElement).disabled).toBe(true)
    fireEvent.submit(line.closest('form')!)
    fireEvent.keyDown(line, { key: 'Escape' })
    await done()
    expect(document.activeElement).toBe(screen.getByRole('button', { name: 'Make with agent' }))
    expect(posts).toEqual([])
  })

  it('without a cut says so instead', async () => {
    await open({}, [clip('p', 0)])
    render(<TransitionsPanel />)
    fireEvent.click(screen.getByRole('button', { name: 'Make with agent' }))
    expect(useStudio.getState().toast).toBe('No cut here. Two clips have to touch for a transition.')
    expect(screen.queryByRole('textbox')).toBeNull()
  })

  it('in Effects names the selected clip and is on it, wherever the playhead stands', async () => {
    await open({ agents: OUTSIDE, selection: ['q'], playhead: 5 })
    render(<EffectsLibrary />)
    say('old film')
    send()
    await done()
    expect(posts[0]!.body.comment).toMatchObject({ at: 100, itemIds: ['q'], text: 'Make a new effect for the clip "beach.mp4": old film' })
  })
})

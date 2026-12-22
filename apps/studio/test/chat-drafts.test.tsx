// What is written to the agent stays through everything the window does: closing, the list, another conversation, a new
// one, another project, a failure, a restart (panels/agent/drafts.ts).
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { EMPTY_CHAT, NO_CONVERSATIONS, type ChatStatus, type ConversationMeta } from '../src/chat'
import { AgentDock } from '../src/panels/AgentDock'
import { readDraftsAgain } from '../src/panels/agent/drafts'
import { useStudio } from '../src/store'

const status = (o: Partial<ChatStatus> = {}): ChatStatus => ({ state: 'ready', agent: 'Claude Code', authMethods: [], error: null, queued: 0, ...o })
const meta = (id: string): ConversationMeta => ({ id, title: `about ${id}`, createdAt: '', updatedAt: '', agent: 'claude', entries: 2 })
const list = (current: string | null, ...ids: string[]) => ({ current, conversations: ids.map(meta) })
let prompts: string[] = []
let answer: (() => Promise<Response>) | null = null

beforeEach(() => {
  prompts = []
  answer = null
  localStorage.clear()
  vi.stubGlobal('fetch', async (url: string, init?: { method?: string; body?: string }) => {
    const ok = (v: unknown) => new Response(JSON.stringify(v), { status: 200 })
    if (url === '/api/chat/prompt') {
      prompts.push(JSON.parse(init!.body!).text)
      return answer ? answer() : ok({})
    }
    if (url === '/api/settings') return ok({ agent: 'claude', talk: 'here', customCommand: null, autoApproveOvsTools: true, claudeAuth: 'plan', keys: {} })
    if (url === '/api/chat') return ok({ status: status(), entries: [] })
    return ok({})
  })
  useStudio.setState({ lang: 'en', dir: 'C:/work/A', chat: EMPTY_CHAT, agentOpen: true, agentDraft: null, handedRequest: null, conversations: list('c1', 'c1', 'c2'), toast: null })
})
afterEach(() => {
  cleanup()
  readDraftsAgain(true)
  useStudio.setState({ dir: null, conversations: NO_CONVERSATIONS, chat: EMPTY_CHAT, agentOpen: false })
  vi.unstubAllGlobals()
})

const box = () => screen.getByTestId('chat-input') as HTMLTextAreaElement
const type = (value: string) => fireEvent.change(box(), { target: { value } })
const enter = (o: object = {}) => fireEvent.keyDown(box(), { key: 'Enter', ...o })
/** The core says which conversation is open. */
const shows = (current: string | null, ...ids: string[]) => act(async () => useStudio.getState().handleEvent({ type: 'chat_conversations', ...list(current, ...(ids.length ? ids : ['c1', 'c2'])) }))
const now = (o: Partial<ChatStatus>, entries: { id: string; role: string; text: string }[] = []) => act(() => useStudio.setState({ chat: { status: status(o), entries: entries as never } }))

describe('the draft', () => {
  it('stays when the window closes and when the list is shown', async () => {
    render(<AgentDock />)
    type('a long request')
    fireEvent.keyDown(box(), { key: 'Escape' })
    await waitFor(() => expect(screen.queryByTestId('chat-input')).toBeNull())
    act(() => useStudio.getState().setAgentOpen(true))
    expect(box().value).toBe('a long request')
    fireEvent.click(screen.getByRole('button', { name: 'Conversations' }))
    expect(screen.queryByTestId('chat-input')).toBeNull()
    fireEvent.click(screen.getByRole('button', { name: 'Back to the conversation' }))
    expect(box().value).toBe('a long request')
  })

  it('is each conversation\'s own, a new one\'s too', async () => {
    render(<AgentDock />)
    type('for the first')
    await shows('c2')
    expect(box().value).toBe('')
    type('for the second')
    await shows(null)
    expect(box().value).toBe('')
    type('for a new one')
    await shows('c1')
    expect(box().value).toBe('for the first')
    await shows('c2')
    expect(box().value).toBe('for the second')
    await shows(null)
    expect(box().value).toBe('for a new one')
  })

  it('goes along when a new conversation gets its name with its first message', async () => {
    render(<AgentDock />)
    await shows(null)
    type('make a title')
    enter()
    expect(box().value).toBe('')
    type('and a second thing')
    await shows('c3', 'c3', 'c1', 'c2')
    expect(box().value).toBe('and a second thing')
  })

  it('goes from the welcome screen into the project that opens', async () => {
    useStudio.setState({ dir: null, conversations: list('d1', 'd1') })
    render(<AgentDock />)
    type('then cut the intro')
    act(() => useStudio.setState({ dir: 'C:/work/A' }))
    expect(box().value).toBe('then cut the intro')
    await shows('c2')
    expect(box().value).toBe('then cut the intro')
    // Not into the next project.
    act(() => useStudio.setState({ dir: 'C:/work/B' }))
    await shows('b1', 'b1')
    expect(box().value).toBe('')
  })

  it('is there after a restart; when there is no room for all, the newest are', async () => {
    render(<AgentDock />)
    type('x'.repeat(3000))
    await shows('c2')
    type('newest')
    cleanup()
    readDraftsAgain()
    render(<AgentDock />)
    expect(box().value).toBe('newest')
    type('y'.repeat(3000))
    cleanup()
    readDraftsAgain()
    render(<AgentDock />)
    expect(box().value).toBe('y'.repeat(3000))
    await shows('c1')
    expect(box().value).toBe('')
    expect(localStorage.getItem('ovs.agent.drafts')!.length).toBeLessThanOrEqual(4096)
  })
})

describe('a message sent', () => {
  it('leaves the box at once: a second Enter sends nothing, and what is typed meanwhile stays', async () => {
    let go = () => {}
    answer = () => new Promise((r) => (go = () => r(new Response('{}'))))
    render(<AgentDock />)
    type('one')
    enter()
    enter()
    type('two')
    await act(async () => go())
    expect(prompts).toEqual(['one'])
    expect(box().value).toBe('two')
  })

  it('comes back when it could not be sent, above what was typed since', async () => {
    answer = async () => new Response(JSON.stringify({ error: { code: 'Io', message: 'x' } }), { status: 500 })
    render(<AgentDock />)
    type('one')
    enter()
    type('two')
    await waitFor(() => expect(box().value).toBe('one\ntwo'))
  })

  it('comes back when the agent fails while the window is closed', async () => {
    render(<AgentDock />)
    type('one')
    enter()
    act(() => useStudio.getState().setAgentOpen(false))
    await waitFor(() => expect(screen.queryByTestId('chat-input')).toBeNull())
    now({ state: 'error', error: 'x' })
    now({ state: 'idle' })
    act(() => useStudio.getState().setAgentOpen(true))
    expect(box().value).toBe('one')
  })

  it('that waited comes back to its own conversation when another is opened; one the agent began does not', async () => {
    render(<AgentDock />)
    type('one')
    enter()
    now({ state: 'working' }, [{ id: 'e1', role: 'user', text: 'one' }])
    type('two')
    enter()
    await shows('c2')
    expect(box().value).toBe('')
    await shows('c1')
    expect(box().value).toBe('two')
  })

  it('is not sent by the Enter that ends a syllable', () => {
    render(<AgentDock />)
    type('안녕')
    enter({ isComposing: true })
    expect(prompts).toEqual([])
    enter()
    expect(prompts).toEqual(['안녕'])
  })
})

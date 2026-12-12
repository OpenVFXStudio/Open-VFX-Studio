import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { applyChat, EMPTY_CHAT, type ChatEntry, type ChatStatus } from '../src/chat'
import { ChatPanel } from '../src/panels/ChatPanel'

import { useStudio, type StudioComment } from '../src/store'


type Call = { method: string; url: string; body: any }

const SETTINGS = { agent: 'claude', customCommand: null, autoApproveOvsTools: true, claudeAuth: 'plan', keys: { anthropic: false, openai: false } }

/** Stubs fetch: records every call; `reply(method, url, body)` answers (default `{}`). */
function stub(reply: (method: string, url: string, body: any) => unknown = () => ({})) {
  const calls: Call[] = []
  vi.stubGlobal('fetch', async (url: string, init?: { method?: string; body?: string }) => {
    const method = init?.method ?? 'GET'
    const body = init?.body ? JSON.parse(init.body) : undefined
    calls.push({ method, url: String(url), body })
    let out = reply(method, String(url), body)
    if (out === undefined && method === 'GET' && String(url) === '/api/settings') out = SETTINGS
    return new Response(JSON.stringify(out ?? {}), { status: 200 })
  })
  return calls
}

const status = (o: Partial<ChatStatus> = {}): ChatStatus => ({ state: 'ready', agent: 'Claude Code', authMethods: [], error: null, queued: 0, ...o })
const entry = (o: Partial<ChatEntry>): ChatEntry => ({ id: 'e1', role: 'agent', text: '', tool: null, permission: null, at: '', ...o })

afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

describe('applyChat', () => {
  it('replaces an entry with the same id in place (streaming) and appends new ones in order', () => {
    let c = applyChat(EMPTY_CHAT, { type: 'chat', entry: entry({ id: 'e1', role: 'user', text: 'hi' }) })
    c = applyChat(c, { type: 'chat', entry: entry({ id: 'e2', text: 'Hel' }) })
    c = applyChat(c, { type: 'chat', entry: entry({ id: 'e2', text: 'Hello' }) })
    c = applyChat(c, { type: 'chat', status: status({ state: 'working' }) })
    expect(c.entries.map((e) => [e.id, e.text])).toEqual([
      ['e1', 'hi'],
      ['e2', 'Hello'],
    ])
    expect(c.status.state).toBe('working')
  })
})

describe('ChatPanel', () => {
  beforeEach(() => {
    useStudio.setState({ chat: EMPTY_CHAT, toast: null })
  })

  it('shows user, agent, tool and permission entries; a permission option posts its id', async () => {
    const calls = stub()
    useStudio.setState({
      chat: {
        status: status({ state: 'working' }),
        entries: [
          entry({ id: 'e1', role: 'user', text: 'make it red' }),
          entry({ id: 'e2', role: 'agent', text: 'On it.' }),
          entry({ id: 'e3', role: 'tool', tool: { title: 'Trim clip', kind: 'edit', status: 'completed' } }),
          entry({
            id: 'e4',
            role: 'permission',
            permission: { requestId: 'p9', title: 'rm -rf build', outcome: null, options: [{ id: 'allow', name: 'Allow', kind: 'allow_once' }, { id: 'reject', name: 'Reject', kind: 'reject_once' }] },
          }),
        ],
      },
    })
    render(<ChatPanel />)
    expect(screen.getByText('make it red')).toBeTruthy()
    expect(screen.getByText('On it.')).toBeTruthy()
    expect(screen.getByTestId('chat-tool').textContent).toContain('Trim clip')
    expect(screen.getByTestId('chat-tool').textContent).toContain('Done')
    const perm = screen.getByTestId('chat-permission')
    expect(perm.textContent).toContain('rm -rf build')
    fireEvent.click(within(perm).getByRole('button', { name: 'Reject' }))
    await waitFor(() => expect(calls.find((c) => c.url === '/api/chat/permission')?.body).toEqual({ requestId: 'p9', optionId: 'reject' }))
  })

  it('Enter sends the prompt; Shift+Enter does not', async () => {
    const calls = stub()
    render(<ChatPanel />)
    const box = screen.getByTestId('chat-input') as HTMLTextAreaElement
    fireEvent.change(box, { target: { value: 'line one' } })
    fireEvent.keyDown(box, { key: 'Enter', shiftKey: true })
    expect(calls.some((c) => c.url === '/api/chat/prompt')).toBe(false)
    fireEvent.keyDown(box, { key: 'Enter' })
    await waitFor(() => expect(calls.find((c) => c.url === '/api/chat/prompt')?.body).toEqual({ text: 'line one' }))
    await waitFor(() => expect(box.value).toBe(''))
  })

  it('Stop while working cancels the turn; the queue count shows', async () => {
    const calls = stub()
    useStudio.setState({ chat: { status: status({ state: 'working', queued: 1 }), entries: [] } })
    render(<ChatPanel />)
    expect(screen.getByTestId('chat-queued').textContent).toBe('1 message waiting')
    fireEvent.click(screen.getByRole('button', { name: 'Stop' }))
    await waitFor(() => expect(calls.some((c) => c.method === 'POST' && c.url === '/api/chat/cancel')).toBe(true))
  })

  it('needs sign-in: one button per method, posting its id', async () => {
    const calls = stub()
    useStudio.setState({
      chat: {
        status: status({
          state: 'needsSignIn',
          authMethods: [
            { id: 'claude-ai-login', name: 'Claude Subscription', description: null, kind: { type: 'terminal', command: 'node', args: [] } },
            { id: 'console-login', name: 'Anthropic Console', description: null, kind: { type: 'terminal', command: 'node', args: [] } },
          ],
        }),
        entries: [],
      },
    })
    render(<ChatPanel />)
    const card = screen.getByTestId('chat-sign-in')
    expect(card.textContent).toContain('Sign in to Claude Code')
    expect(card.textContent).toContain("you don't need an API key")
    fireEvent.click(within(card).getByRole('button', { name: 'Sign in with Claude' }))
    await waitFor(() => expect(calls.find((c) => c.url === '/api/chat/sign-in')?.body).toEqual({ methodId: 'claude-ai-login' }))
    await waitFor(() => expect(card.textContent).toContain('Finish signing in with your browser'))
    expect(within(card).getByRole('button', { name: 'Use an Anthropic Console account' })).toBeTruthy()
  })

  it('an API key is saved to the keychain route for the agent and not left on screen', async () => {
    const calls = stub()
    useStudio.setState({ chat: { status: status({ state: 'needsSignIn', authMethods: [] }), entries: [] } })
    render(<ChatPanel />)
    const card = screen.getByTestId('chat-sign-in')
    fireEvent.click(within(card).getByRole('button', { name: 'Use an API key instead' }))
    expect(card.textContent).toContain("Your key is kept in your system's keychain.")
    const input = within(card).getByLabelText('API key') as HTMLInputElement
    expect(input.type).toBe('password')
    fireEvent.change(input, { target: { value: 'sk-ant-secret' } })
    fireEvent.click(within(card).getByRole('button', { name: 'Save' }))
    await waitFor(() => expect(calls.find((c) => c.url === '/api/agent-keys/anthropic')).toMatchObject({ method: 'PUT', body: { key: 'sk-ant-secret' } }))
    await waitFor(() => expect(document.body.innerHTML).not.toContain('sk-ant-secret'))
  })

  it('an error shows the reason', () => {
    stub()
    useStudio.setState({ chat: { status: status({ state: 'error', error: 'fatal: crashed' }), entries: [] } })
    render(<ChatPanel />)
    expect(screen.getByTestId('chat-error').textContent).toContain('fatal: crashed')
  })

  it('the agent picker says how each choice is paid for and saves it', async () => {
    let current: Record<string, unknown> = { ...SETTINGS }
    const calls = stub((method, url, body) => {
      if (url !== '/api/settings') return undefined
      if (method === 'PUT') current = { ...current, ...body }
      return current
    })
    render(<ChatPanel />)
    const pick = (await screen.findByLabelText('Agent')) as HTMLSelectElement
    await waitFor(() => expect(pick.value).toBe('claude-plan'))
    // Only what OVS has been tried with is offered by name; any other agent connects over OVS's MCP server.
    expect([...pick.options].map((o) => o.textContent)).toEqual(['Claude Code', 'Claude Code desktop app', 'Another agent (MCP)'])
    expect(screen.getByTestId('chat-billing').textContent).toBe('Uses your Claude plan. No API charges.')

    fireEvent.change(pick, { target: { value: 'external' } })
    await waitFor(() => expect(calls.filter((c) => c.method === 'PUT').at(-1)?.body).toEqual({ agent: 'external' }))
    await waitFor(() => expect(screen.queryByTestId('chat-billing')).toBeNull())

    // Another agent over MCP is the same outside-agent mode; the picker remembers which of the two was picked.
    fireEvent.change(pick, { target: { value: 'mcp' } })
    await waitFor(() => expect(calls.filter((c) => c.method === 'PUT').at(-1)?.body).toEqual({ agent: 'external' }))
    await waitFor(() => expect(pick.value).toBe('mcp'))

    fireEvent.change(pick, { target: { value: 'claude-plan' } })
    await waitFor(() => expect(calls.filter((c) => c.method === 'PUT').at(-1)?.body).toEqual({ agent: 'claude', claudeAuth: 'plan' }))
    localStorage.removeItem('ovs.outsideAgent')
  })

  it('an agent saved before (Codex) stays shown as the current choice, though it is no longer offered', async () => {
    stub((method, url) => (method === 'GET' && url === '/api/settings' ? { ...SETTINGS, agent: 'codex' } : undefined))
    render(<ChatPanel />)
    const pick = (await screen.findByLabelText('Agent')) as HTMLSelectElement
    await waitFor(() => expect(pick.value).toBe('codex'))
    expect([...pick.options].map((o) => o.textContent)).toEqual(['Claude Code', 'Claude Code desktop app', 'Another agent (MCP)', 'Codex'])
  })

  it('with the desktop app picked, the state says whether an outside agent is connected (not the in-app one, which is off)', async () => {
    stub((method, url) => (method === 'GET' && url === '/api/settings' ? { ...SETTINGS, agent: 'external' } : undefined))
    useStudio.setState({ chat: { status: status({ state: 'idle' }), entries: [] }, agents: [] })
    render(<ChatPanel />)
    await waitFor(() => expect(screen.getByTestId('chat-state').textContent).toBe('Not connected'))
    useStudio.setState({ agents: [{ id: 'a1', client: 'claude-code', connectedAt: '' }] })
    await waitFor(() => expect(screen.getByTestId('chat-state').textContent).toBe('Connected'))
    expect(screen.getByTestId('chat-state').className).toContain('state-ready')
    useStudio.setState({ agents: [] })
  })

  it('with the desktop app picked and editing: no billing line, no banner, one line under the chip', async () => {
    stub((method, url) => {
      if (method === 'GET' && url === '/api/settings') return { ...SETTINGS, agent: 'external' }
      if (method === 'GET' && url === '/api/connect/claude') return { mcp: 'ok', skill: 'ok', cli: true }
      return undefined
    })
    useStudio.setState({
      lang: 'en',
      chat: { status: status({ state: 'idle' }), entries: [] },
      control: { owner: 'external', request: null },
      agents: [{ id: 'a1', client: 'claude-code', connectedAt: '' }],
    })
    const { container } = render(<ChatPanel />)
    await screen.findByText('Talk to Claude Code in the desktop app. It edits this project from there.')
    expect(screen.queryByTestId('chat-billing')).toBeNull()
    expect(screen.queryByTestId('control-banner')).toBeNull()
    expect(container.querySelectorAll('.chat-external p')).toHaveLength(1)
    useStudio.setState({ agents: [], control: { owner: 'none', request: null } })
  })

  it('warns that saving an API key moves Claude Code to pay-per-use billing', () => {
    stub()
    useStudio.setState({ chat: { status: status({ state: 'needsSignIn', authMethods: [] }), entries: [] } })
    render(<ChatPanel />)
    const card = screen.getByTestId('chat-sign-in')
    fireEvent.click(within(card).getByRole('button', { name: 'Use an API key instead' }))
    expect(card.textContent).toContain('Saving a key switches Claude Code to pay-per-use API billing.')
  })
})

describe('ChatPanel and open comments', () => {
  it('says the open review comments go along with the next message', () => {
    stub()
    const c = (id: string, status: StudioComment['status']): StudioComment => ({ id, at: 0, region: null, drawing: null, itemIds: [], text: 'x', screenshot: null, author: 'user', status, resolution: null, createdAt: '', sequence: 'q1' })
    useStudio.setState({ chat: EMPTY_CHAT, comments: [c('a', 'pending'), c('b', 'sent'), c('r', 'resolved')] })
    render(<ChatPanel />)
    expect(screen.getByTestId('chat-comments').textContent).toBe('2 comments from the preview will be included.')
  })

  it('shows nothing about comments when none are open', () => {
    stub()
    useStudio.setState({ chat: EMPTY_CHAT, comments: [] })
    render(<ChatPanel />)
    expect(screen.queryByTestId('chat-comments')).toBeNull()
  })
})

describe('ChatPanel in current Chromium', () => {
  // Chromium (Electron 45) returns a Promise from scrollIntoView. An effect that returned it handed React a
  // "cleanup" that is not a function, and the whole studio crashed to a blank window when the chat updated.
  it('keeps working when scrollIntoView returns a Promise', async () => {
    stub()
    const original = Element.prototype.scrollIntoView
    Element.prototype.scrollIntoView = function () {
      return Promise.resolve() as unknown as void
    }
    try {
      useStudio.setState({ chat: { status: status(), entries: [entry({ id: 'e1', role: 'user', text: 'one' })] }, comments: [] })
      render(<ChatPanel />)
      useStudio.setState({ chat: { status: status(), entries: [entry({ id: 'e1', role: 'user', text: 'one' }), entry({ id: 'e2', text: 'two' })] } })
      await waitFor(() => expect(screen.getByText('two')).toBeTruthy())
      useStudio.setState({ chat: { status: status(), entries: [entry({ id: 'e1', role: 'user', text: 'one' }), entry({ id: 'e2', text: 'two' }), entry({ id: 'e3', text: 'three' })] } })
      await waitFor(() => expect(screen.getByText('three')).toBeTruthy())
    } finally {
      Element.prototype.scrollIntoView = original
    }
  })

  /** Gives the chat log a size jsdom does not compute: `total` px of content in a 300 px view. */
  const sized = (log: HTMLElement, total: () => number) => {
    Object.defineProperty(log, 'clientHeight', { configurable: true, get: () => 300 })
    Object.defineProperty(log, 'scrollHeight', { configurable: true, get: total })
  }

  it('stays at the bottom while the agent writes, as the answer grows and as new lines come', async () => {
    stub()
    let total = 1000
    useStudio.setState({ chat: { status: status({ state: 'working' }), entries: [entry({ id: 'e1', role: 'user', text: 'go' }), entry({ id: 'e2', text: 'He' })] }, comments: [] })
    const { container } = render(<ChatPanel />)
    const log = container.querySelector('.chat-log') as HTMLElement
    sized(log, () => total)
    log.scrollTop = 700 // at the bottom
    fireEvent.scroll(log)
    // The same entry grows (streaming): the count of entries does not change.
    total = 1600
    act(() => useStudio.setState({ chat: { status: status({ state: 'working' }), entries: [entry({ id: 'e1', role: 'user', text: 'go' }), entry({ id: 'e2', text: 'Hello there, a long answer' })] } }))
    await waitFor(() => expect(log.scrollTop).toBe(1600))
    total = 2000
    act(() => useStudio.setState({ chat: { status: status({ state: 'working' }), entries: [entry({ id: 'e1', role: 'user', text: 'go' }), entry({ id: 'e2', text: 'Hello there, a long answer' }), entry({ id: 'e3', role: 'tool', tool: { title: 'Check', kind: 'read', status: 'in_progress' } })] } }))
    await waitFor(() => expect(log.scrollTop).toBe(2000))
  })

  it('leaves the reader where they are when they scrolled up to read', async () => {
    stub()
    let total = 1000
    useStudio.setState({ chat: { status: status({ state: 'working' }), entries: [entry({ id: 'e1', role: 'user', text: 'go' }), entry({ id: 'e2', text: 'He' })] }, comments: [] })
    const { container } = render(<ChatPanel />)
    const log = container.querySelector('.chat-log') as HTMLElement
    sized(log, () => total)
    log.scrollTop = 100 // reading earlier lines
    fireEvent.scroll(log)
    total = 1600
    act(() => useStudio.setState({ chat: { status: status({ state: 'working' }), entries: [entry({ id: 'e1', role: 'user', text: 'go' }), entry({ id: 'e2', text: 'Hello there, a long answer' })] } }))
    await new Promise((r) => setTimeout(r, 30))
    expect(log.scrollTop).toBe(100)
  })

  it('a web address in a reply is a link that opens outside the app; other schemes stay text', () => {
    stub()
    useStudio.setState({
      chat: {
        status: status(),
        entries: [entry({ id: 'e1', text: 'Open https://huggingface.co/black-forest-labs/flux-3-image-klein while signed in. See [the guide](https://example.com/guide). Not [this](javascript:alert(1)) nor javascript:alert(2).' })],
      },
      comments: [],
    })
    const { container } = render(<ChatPanel />)
    const links = [...container.querySelectorAll('.chat-log a')] as HTMLAnchorElement[]
    expect(links.map((a) => [a.textContent, a.getAttribute('href')])).toEqual([
      ['https://huggingface.co/black-forest-labs/flux-3-image-klein', 'https://huggingface.co/black-forest-labs/flux-3-image-klein'],
      ['the guide', 'https://example.com/guide'],
    ])
    expect(links.every((a) => a.target === '_blank' && a.rel.includes('noopener'))).toBe(true)
    expect(container.querySelector('.chat-log')!.textContent).toContain('javascript:alert(2)')
  })

  it('the empty chat no longer mentions a Send to agent button', () => {
    stub()
    useStudio.setState({ chat: EMPTY_CHAT, comments: [] })
    render(<ChatPanel />)
    expect(document.body.textContent).not.toContain('Send to agent')
  })
})

describe('agent replies', () => {
  it('render Markdown as formatting, not as raw ** and - characters, and never as HTML', () => {
    stub()
    const text = 'Two things:\n\n- **Change to red**: done.\n- Used `undo_run` once.\n\n1. first\n2. second\n\n<img src=x onerror=alert(1)>'
    useStudio.setState({ chat: { status: status(), entries: [entry({ id: 'e1', role: 'agent', text })] }, comments: [] })
    const { container } = render(<ChatPanel />)
    const msg = container.querySelector('.msg-agent')!
    expect(msg.textContent).not.toContain('**')
    expect(msg.querySelector('ul')!.querySelectorAll('li')).toHaveLength(2)
    expect(msg.querySelector('ol')!.querySelectorAll('li')).toHaveLength(2)
    expect(msg.querySelector('strong')!.textContent).toBe('Change to red')
    expect(msg.querySelector('code')!.textContent).toBe('undo_run')
    expect(msg.querySelector('img')).toBeNull()
    expect(msg.textContent).toContain('<img src=x onerror=alert(1)>')
  })
})

describe('agent replies, nested', () => {
  it('renders code inside bold text', () => {
    stub()
    useStudio.setState({ chat: { status: status(), entries: [entry({ id: 'e1', role: 'agent', text: '- **square (`scenes/square.tsx`)**: the only clip' })] }, comments: [] })
    const { container } = render(<ChatPanel />)
    const msg = container.querySelector('.msg-agent')!
    expect(msg.textContent).not.toContain('`')
    expect(msg.querySelector('strong code')!.textContent).toBe('scenes/square.tsx')
  })
})

describe('one editor at a time', () => {
  it('while the desktop app edits, the tab is the desktop app\'s (no banner, no message box); the picker switches back', async () => {
    const calls = stub()
    useStudio.setState({ chat: EMPTY_CHAT, comments: [], control: { owner: 'external', request: null }, agents: [] })
    render(<ChatPanel />)
    const pick = (await screen.findByLabelText('Agent')) as HTMLSelectElement
    await waitFor(() => expect(pick.value).toBe('external'))
    expect(screen.queryByTestId('control-banner')).toBeNull()
    expect(screen.queryByTestId('chat-input')).toBeNull()
    expect(screen.queryByTestId('chat-billing')).toBeNull()
    fireEvent.change(pick, { target: { value: 'claude-plan' } })
    await waitFor(() => expect(calls.find((c) => c.url === '/api/control')?.body).toEqual({ owner: 'inApp' }))
    await waitFor(() => expect(calls.filter((c) => c.method === 'PUT').at(-1)?.body).toEqual({ agent: 'claude', claudeAuth: 'plan' }))
    useStudio.setState({ control: { owner: 'none', request: null } })
  })

  it('when the desktop app asks to edit: hand over, or keep Claude in OVS', async () => {
    const calls = stub()
    useStudio.setState({ chat: EMPTY_CHAT, comments: [], control: { owner: 'inApp', request: { client: 'claude-code', at: '' } } })
    render(<ChatPanel />)
    const banner = screen.getByTestId('control-banner')
    expect(banner.textContent).toContain('The Claude Code desktop app wants to edit this project.')
    expect((screen.getByTestId('chat-input') as HTMLTextAreaElement).disabled).toBe(false)
    fireEvent.click(within(banner).getByRole('button', { name: 'Hand over to the desktop app' }))
    // Handing over picks the desktop app, so the picker and who edits agree (the core then gives it control).
    await waitFor(() => expect(calls.find((c) => c.method === 'PUT' && c.url === '/api/settings')?.body).toEqual({ agent: 'external' }))
    fireEvent.click(within(banner).getByRole('button', { name: 'Keep Claude in OVS' }))
    await waitFor(() => expect(calls.filter((c) => c.url === '/api/control').at(-1)?.body).toEqual({ owner: 'inApp' }))
  })

  it('no banner while nobody or Claude in OVS edits without a request', () => {
    stub()
    for (const owner of ['none', 'inApp'] as const) {
      useStudio.setState({ chat: EMPTY_CHAT, comments: [], control: { owner, request: null } })
      const { unmount } = render(<ChatPanel />)
      expect(screen.queryByTestId('control-banner')).toBeNull()
      unmount()
    }
  })

  it('the store follows control events', () => {
    useStudio.getState().handleEvent({ type: 'control', owner: 'external', request: null })
    expect(useStudio.getState().control).toEqual({ owner: 'external', request: null })
    useStudio.setState({ control: { owner: 'none', request: null } })
  })
})

describe('subagents in the Agent tab', () => {
  beforeEach(() => {
    useStudio.setState({ chat: EMPTY_CHAT, toast: null, lang: 'en' })
  })

  const tool = (id: string, title: string, status: string, o: Partial<ChatEntry> = {}, name: string | null = null) =>
    entry({ id, role: 'tool', tool: { title, kind: null, status, name }, ...o })

  it('shows each subagent as a card holding its own steps, newest few open and the rest folded', () => {
    stub()
    useStudio.setState({
      chat: {
        status: status({ state: 'working' }),
        entries: [
          entry({ id: 'u', role: 'user', text: 'titles and captions' }),
          tool('a1', 'Make the titles', 'in_progress', {}, 'Agent'),
          tool('a2', 'Write captions', 'completed', {}, 'Task'),
          tool('s1', 'ovs: write_scene', 'completed', { parent: 'a1' }),
          tool('s2', 'ovs: add_caption', 'completed', { parent: 'a2' }),
          tool('s3', 'ovs: add_scene', 'completed', { parent: 'a1' }),
          tool('s4', 'ovs: get_frame', 'completed', { parent: 'a1' }),
          tool('s5', 'ovs: get_timeline', 'in_progress', { parent: 'a1' }),
          tool('m1', 'ovs: get_project', 'completed'),
        ],
      },
    })
    render(<ChatPanel />)
    const cards = screen.getAllByTestId('chat-subagent')
    expect(cards.map((c) => c.querySelector('.subagent-title')!.textContent)).toEqual(['Make the titles', 'Write captions'])
    const state = (c: HTMLElement) => c.querySelector(':scope > .subagent-head .tool-status')!.textContent
    expect([state(cards[0]!), state(cards[1]!)]).toEqual(['Running', 'Done'])
    // The card holds its steps (in words); the newest three show, the rest are folded.
    const shown = [...cards[0]!.querySelectorAll(':scope > .subagent-steps > [data-testid=chat-tool] .tool-title')].map((e) => e.textContent)
    expect(shown).toEqual(['Add a scene', 'Look at a frame', 'Read the timeline'])
    expect(within(cards[0]!).getByText('1 earlier step')).toBeTruthy()
    expect(within(cards[1]!).getAllByTestId('chat-tool').map((e) => e.querySelector('.tool-title')!.textContent)).toEqual(['Add a caption'])
    // Steps of the agent itself stay in the main list; subagent steps are not repeated there.
    const top = [...document.querySelectorAll('.chat-log > [data-testid=chat-tool] .tool-title')].map((e) => e.textContent)
    expect(top).toEqual(['Read the project'])
    // How many are working right now.
    expect(screen.getByTestId('chat-subagents').textContent).toBe('1 subagent working')
  })
})

describe('the message box', () => {
  beforeEach(() => {
    useStudio.setState({ chat: EMPTY_CHAT, toast: null, lang: 'en', control: { owner: 'none', request: null } })
  })

  it('has one round button inside its bottom-right corner: an up arrow that sends', async () => {
    const calls = stub()
    render(<ChatPanel />)
    const box = screen.getByTestId('chat-input')
    const send = screen.getByRole('button', { name: 'Send' })
    // Inside the box, next to the text, drawn as an arrow (no word on it).
    expect(send.closest('.composer-box')).toBe(box.closest('.composer-box'))
    expect(send.querySelector('svg')).toBeTruthy()
    expect(send.textContent).toBe('')
    expect((send as HTMLButtonElement).disabled).toBe(true)
    fireEvent.change(box, { target: { value: 'go' } })
    fireEvent.click(send)
    await waitFor(() => expect(calls.find((c) => c.url === '/api/chat/prompt')?.body).toEqual({ text: 'go' }))
  })

  it('while the agent works and the box is empty, the same button stops it; typing turns it back into Send', async () => {
    const calls = stub()
    useStudio.setState({ chat: { status: status({ state: 'working' }), entries: [] } })
    render(<ChatPanel />)
    expect(screen.queryByRole('button', { name: 'Send' })).toBeNull()
    const stop = screen.getByRole('button', { name: 'Stop' })
    expect(stop.closest('.composer-box')).toBeTruthy()
    fireEvent.change(screen.getByTestId('chat-input'), { target: { value: 'also this' } })
    // A message typed while it works waits its turn (queued), so the button sends.
    expect(screen.queryByRole('button', { name: 'Stop' })).toBeNull()
    fireEvent.click(screen.getByRole('button', { name: 'Send' }))
    await waitFor(() => expect(calls.some((c) => c.url === '/api/chat/prompt')).toBe(true))
    expect(calls.some((c) => c.url === '/api/chat/cancel')).toBe(false)
  })
})

describe('a conversation handed over from the welcome screen', () => {
  it('folds what came before the divider, and unfolds it on click', async () => {
    stub()
    useStudio.setState({
      lang: 'en',
      chat: {
        status: status(),
        entries: [
          entry({ id: 'h1', role: 'user', text: 'old question', at: '2026-12-07T10:00:00Z' }),
          entry({ id: 'h2', role: 'agent', text: 'old answer', at: '2026-12-07T10:01:00Z' }),
          entry({ id: 'e3', role: 'divider', text: 'welcome' }),
          entry({ id: 'e4', role: 'user', text: 'new question' }),
        ],
      },
    })
    render(<ChatPanel />)
    expect(screen.queryByText('old question')).toBeNull()
    expect(screen.getByText('Continued from the welcome screen')).toBeTruthy()
    expect(screen.getByText('new question')).toBeTruthy()
    fireEvent.click(screen.getByRole('button', { name: /^Earlier conversation · 2 messages/ }))
    expect(screen.getByText('old question')).toBeTruthy()
  })
})

describe('a request handed to the agent (Ask the agent in the model library)', () => {
  beforeEach(() => {
    useStudio.setState({ chat: EMPTY_CHAT, toast: null, lang: 'en', control: { owner: 'none', request: null }, agentOpen: false, agentDraft: null })
  })

  it('askAgent opens the agent window and its message box starts with the request, once', async () => {
    stub()
    useStudio.getState().askAgent('Bring in acme/odd for this PC')
    expect(useStudio.getState().agentOpen).toBe(true)
    render(<ChatPanel />)
    const box = screen.getByTestId('chat-input') as HTMLTextAreaElement
    await waitFor(() => expect(box.value).toBe('Bring in acme/odd for this PC'))
    // Taken: the store's draft is cleared, so the box is not filled again on the next open.
    expect(useStudio.getState().agentDraft).toBeNull()
    fireEvent.change(box, { target: { value: 'something else' } })
    cleanup()
    render(<ChatPanel />)
    expect((screen.getByTestId('chat-input') as HTMLTextAreaElement).value).toBe('')
  })

  it('keeps what the user typed and adds the request under it', async () => {
    stub()
    render(<ChatPanel />)
    const box = screen.getByTestId('chat-input') as HTMLTextAreaElement
    fireEvent.change(box, { target: { value: 'first make the intro shorter' } })
    act(() => useStudio.getState().askAgent('Bring in acme/odd for this PC'))
    await waitFor(() => expect(box.value).toBe('first make the intro shorter\nBring in acme/odd for this PC'))
  })

  it('with the desktop app as the agent, shows the request to copy into it', async () => {
    stub((method, url) => (method === 'GET' && url === '/api/settings' ? { ...SETTINGS, agent: 'external' } : undefined))
    const writeText = vi.fn(async () => undefined)
    Object.defineProperty(navigator, 'clipboard', { value: { writeText }, configurable: true })
    useStudio.getState().askAgent('Bring in acme/odd for this PC')
    render(<ChatPanel />)
    const req = await screen.findByRole('region', { name: 'Your request' })
    expect(req.textContent).toContain('Bring in acme/odd for this PC')
    fireEvent.click(within(req).getByRole('button', { name: 'Copy' }))
    expect(writeText).toHaveBeenCalledWith('Bring in acme/odd for this PC')
    expect(await within(req).findByText('Copied. Paste it into your agent.')).toBeTruthy()
  })
})

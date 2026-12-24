// The agent window asks one thing: where do I talk to my agent? (spec: Open-VFX-Studio-dev
// specs/2026-12-22-agent-window-design.md) Two tabs, here and in the agent's own app; neither locks the project.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { appOf, clientName, otherApps } from '../src/agents'
import { EMPTY_CHAT, type ChatStatus } from '../src/chat'
import { en } from '../src/i18n/en'
import { ko } from '../src/i18n/ko'
import { ChatPanel } from '../src/panels/ChatPanel'
import { readDraftsAgain } from '../src/panels/agent/drafts'
import { usePrograms } from '../src/panels/agent/programs'
import { useStudio } from '../src/store'

type Call = { method: string; url: string; body: any }
const SETTINGS = { agent: 'claude', talk: 'here', customCommand: null, autoApproveOvsTools: true, claudeAuth: 'plan', claudeModel: null, codexModel: null, keys: { anthropic: false, openai: false } }
const status = (o: Partial<ChatStatus> = {}): ChatStatus => ({ state: 'ready', agent: 'Claude Code', authMethods: [], error: null, queued: 0, ...o })

let calls: Call[]
let settings: Record<string, any>
let setups: Record<string, any>
let models: Record<string, () => Response | Promise<Response>>
let connectReply: (app: string) => Response

const ok = (v: unknown) => new Response(JSON.stringify(v), { status: 200 })
const puts = () => calls.filter((c) => c.method === 'PUT' && c.url === '/api/settings').map((c) => c.body)
const tab = (name: RegExp | string) => screen.getByRole('tab', { name })
const session = (id: string, client: string, inApp?: boolean) => ({ id, client, connectedAt: '', ...(inApp ? { inApp } : {}) })

beforeEach(() => {
  calls = []
  settings = { ...SETTINGS }
  models = {}
  setups = {
    claude: { mcp: 'missing', skill: 'missing', cli: false, found: true },
    codex: { mcp: 'missing', skill: 'missing', cli: false, found: true },
  }
  connectReply = (app) => {
    setups[app] = { mcp: 'ok', skill: 'ok', cli: false, found: true }
    return ok({ state: setups[app] })
  }
  vi.stubGlobal('fetch', async (url: string, init?: { method?: string; body?: string }) => {
    const method = init?.method ?? 'GET'
    const body = init?.body ? JSON.parse(init.body) : undefined
    calls.push({ method, url: String(url), body })
    if (url === '/api/settings') {
      if (method === 'PUT') settings = { ...settings, ...body }
      return ok(settings)
    }
    const asked = /^\/api\/chat\/models\?agent=(\w+)$/.exec(String(url))?.[1]
    if (asked) return models[asked]?.() ?? ok({ models: [] })
    if (url === '/api/connect/other') return ok({ command: 'C:\\OVS\\ovs.exe', args: ['mcp'] })
    const app = /^\/api\/connect\/(\w+)$/.exec(String(url))?.[1]
    if (app) return method === 'POST' ? connectReply(app) : ok(setups[app])
    return ok({})
  })
  usePrograms.setState({ programs: {} })
  useStudio.setState({
    lang: 'en',
    chat: EMPTY_CHAT,
    comments: [],
    agents: [],
    agentSettings: null,
    agentDraft: null,
    handedRequest: null,
    toast: null,
    confirm: null,
    control: { owner: 'none', request: null },
    agentWork: { editing: [], stopped: null },
    history: { ...useStudio.getState().history, runs: [] },
  })
})
afterEach(() => {
  cleanup()
  readDraftsAgain(true)
  vi.unstubAllGlobals()
})

describe('the two tabs', () => {
  it('open on the chat here, and picking the other tab is kept in the settings', async () => {
    render(<ChatPanel />)
    await waitFor(() => expect(tab(/Chat here/).getAttribute('aria-selected')).toBe('true'))
    expect(screen.getByTestId('chat-input')).toBeTruthy()
    fireEvent.click(tab(/In your own app/))
    await waitFor(() => expect(puts()).toEqual([{ talk: 'ownApp' }]))
    expect(tab(/In your own app/).getAttribute('aria-selected')).toBe('true')
    expect(screen.queryByTestId('chat-input')).toBeNull()
    expect(await screen.findByText(en.agentWindow.own.intro)).toBeTruthy()
  })

  it('open on the tab used last', async () => {
    settings.talk = 'ownApp'
    render(<ChatPanel />)
    await waitFor(() => expect(tab(/In your own app/).getAttribute('aria-selected')).toBe('true'))
    expect(puts()).toEqual([])
  })

  it('are moved between with the arrow keys, and one stop with Tab', async () => {
    render(<ChatPanel />)
    await waitFor(() => expect(tab(/Chat here/).getAttribute('aria-selected')).toBe('true'))
    expect(tab(/In your own app/).tabIndex).toBe(-1)
    fireEvent.keyDown(tab(/Chat here/), { key: 'ArrowRight' })
    await waitFor(() => expect(tab(/In your own app/).getAttribute('aria-selected')).toBe('true'))
    expect(document.activeElement).toBe(tab(/In your own app/))
  })

  it('say which one is on the project: working here, or in the own app', async () => {
    useStudio.setState({ chat: { status: status({ state: 'working' }), entries: [] }, agents: [session('a', 'claude-code')] })
    render(<ChatPanel />)
    expect(screen.getByTestId('dot-here').className).toContain('is-working')
    expect(screen.getByTestId('dot-ownApp').className).toContain('is-ready')
    act(() =>
      useStudio.setState({
        chat: { status: status(), entries: [] },
        agentWork: { editing: [{ actor: 'claude-code', runId: 'r1', description: 'Trim', sinceSec: 0, side: 'external' }], stopped: null },
      }),
    )
    expect(screen.getByTestId('dot-here').className).toContain('is-ready')
    expect(screen.getByTestId('dot-ownApp').className).toContain('is-working')
  })

  it('the tools of the chat here are not an agent in its own app', () => {
    useStudio.setState({ agents: [session('a', 'claude-code', true)] })
    render(<ChatPanel />)
    expect(screen.queryByTestId('dot-ownApp')).toBeNull()
  })

  it('changing tab keeps what is typed', async () => {
    render(<ChatPanel />)
    fireEvent.change(screen.getByTestId('chat-input'), { target: { value: 'make it shorter' } })
    fireEvent.click(tab(/In your own app/))
    await waitFor(() => expect(screen.queryByTestId('chat-input')).toBeNull())
    fireEvent.click(tab(/Chat here/))
    expect(((await screen.findByTestId('chat-input')) as HTMLTextAreaElement).value).toBe('make it shorter')
  })
})

describe('Chat here: one line says the agent, its state and who pays', () => {
  const line = () => screen.getByTestId('chat-state').closest('button')!

  it('on the plan', async () => {
    useStudio.setState({ chat: { status: status(), entries: [] } })
    render(<ChatPanel />)
    await waitFor(() => expect(screen.getByTestId('chat-billing').textContent).toBe('your Claude plan'))
    expect(line().textContent).toContain('Claude Code')
    expect(screen.getByTestId('chat-state').textContent).toBe('Ready')
    expect(line().getAttribute('aria-expanded')).toBe('false')
  })

  it('a click opens the choice; paying by key is inside Claude Code, and Codex goes by its own plan', async () => {
    render(<ChatPanel />)
    await screen.findByTestId('chat-billing')
    fireEvent.click(line())
    const group = screen.getByRole('group', { name: en.agentWindow.choice })
    expect(within(group).getByRole('radio', { name: 'Claude Code' })).toBeTruthy()
    expect(within(group).getByRole('radio', { name: 'Another agent' })).toBeTruthy()
    expect(within(group).getByRole('radio', { name: 'Codex' })).toBeTruthy()
    fireEvent.click(within(group).getByRole('radio', { name: 'API key' }))
    await waitFor(() => expect(puts()).toEqual([{ claudeAuth: 'apiKey' }]))
    // No key yet: the line says so and the field for it is there.
    await waitFor(() => expect(screen.getByTestId('chat-state').textContent).toBe('Needs a key'))
    fireEvent.change(screen.getByLabelText('API key', { selector: 'input[type=password]' }), { target: { value: 'test-key' } })
    fireEvent.click(within(group).getByRole('button', { name: 'Save' }))
    await waitFor(() => expect(calls.find((c) => c.url === '/api/agent-keys/anthropic')?.body).toEqual({ key: 'test-key' }))
  })

  it('a refused program: the card says which file it was', async () => {
    const path = 'C:\\Users\\me\\bin\\claude.cmd'
    useStudio.setState({ chat: { status: status({ state: 'error', error: 'x', problem: { kind: 'refused', reason: 'notAProgram', path, agent: 'claude', installUrl: 'https://example.test/install' } }), entries: [] } })
    render(<ChatPanel />)
    expect(within(await screen.findByRole('region', { name: 'OVS did not start Claude Code' })).getByText(path)).toBeTruthy()
  })

  it.each([
    ['missing', 'Not installed', 'Claude Code is not on this computer'],
    ['refused', 'Not started', 'OVS did not start Claude Code'],
    ['tooOld', 'Too old', 'This Claude Code is too old for OVS'],
  ] as const)('a program that is %s: says so, with a button to its maker, and never that OVS installs it', async (kind, chip, title) => {
    const open = vi.fn()
    vi.stubGlobal('open', open)
    useStudio.setState({ chat: { status: status({ state: 'error', error: 'raw words of the core', problem: { kind, agent: 'claude', installUrl: 'https://example.test/install' } }), entries: [] } })
    render(<ChatPanel />)
    await screen.findByTestId('chat-billing')
    expect(screen.getByTestId('chat-state').textContent).toBe(chip)
    const card = screen.getByRole('region', { name: title })
    expect(screen.queryByTestId('chat-error')).toBeNull()
    fireEvent.click(within(card).getByRole('button', { name: kind === 'tooOld' ? 'Update' : 'Install' }))
    expect(open).toHaveBeenCalledWith('https://example.test/install', '_blank', 'noopener,noreferrer')
  })

  it('a message the agent never got to stands in the box again when the agent does not start', async () => {
    const box = () => screen.getByTestId('chat-input') as HTMLTextAreaElement
    const say = async (text: string) => {
      fireEvent.change(box(), { target: { value: text } })
      fireEvent.keyDown(box(), { key: 'Enter' })
      await waitFor(() => expect(box().value).toBe(''))
    }
    const now = (state: ChatStatus['state'], entries: Array<{ id: string; role: string; text: string }> = []) =>
      act(() => useStudio.setState({ chat: { status: status({ state, error: state === 'error' ? 'x' : null }), entries: entries as never } }))
    render(<ChatPanel />)
    await screen.findByTestId('chat-input')
    await say('make the title red')
    now('starting')
    expect(box().value).toBe('')
    now('error')
    expect(box().value).toBe('make the title red')
    // Sent again while the last failure still stands: not given back for that one, only for a new one. What was typed meanwhile stays.
    await say('make the title red')
    expect(box().value).toBe('')
    fireEvent.change(box(), { target: { value: 'and bigger' } })
    now('error')
    expect(box().value).toBe('make the title red\nand bigger')
    // One the agent began stands in the chat: it is not given back.
    await say('hello')
    now('working', [{ id: 'e1', role: 'user', text: 'hello' }])
    now('error', [{ id: 'e1', role: 'user', text: 'hello' }])
    expect(box().value).toBe('')
  })
  it('a failure that is quicker than the answer to the message leaves the message in the box', async () => {
    let answer = () => {}
    const fetchNow = globalThis.fetch
    vi.stubGlobal('fetch', async (url: string, init?: any) => {
      if (url === '/api/chat/prompt') await new Promise<void>((r) => (answer = r))
      return fetchNow(url, init)
    })
    render(<ChatPanel />)
    const box = (await screen.findByTestId('chat-input')) as HTMLTextAreaElement
    fireEvent.change(box, { target: { value: 'hello' } })
    fireEvent.keyDown(box, { key: 'Enter' })
    act(() => useStudio.setState({ chat: { status: status({ state: 'error', error: 'x' }), entries: [] } }))
    await act(async () => answer())
    await act(async () => new Promise((r) => setTimeout(r, 20)))
    expect(box.value).toBe('hello')
  })
  it('says before the first message that the program is not on this computer, and offers the other agent', async () => {
    usePrograms.setState({ programs: null })
    let tell = (_: unknown) => {}
    const fetchNow = globalThis.fetch
    vi.stubGlobal('fetch', async (url: string, init?: any) => (url === '/api/chat/programs' ? ok(await new Promise((r) => (tell = r))) : fetchNow(url, init)))
    useStudio.setState({ chat: { status: status({ state: 'idle' }), entries: [] } })
    render(<ChatPanel />)
    await screen.findByTestId('chat-billing')
    // Not known yet: not called ready.
    expect(screen.queryByTestId('chat-state')).toBeNull()
    await act(async () => tell({ claude: { state: 'missing', installUrl: 'https://example.test/install' }, codex: { state: 'ready' } }))
    expect(screen.getByTestId('chat-state').textContent).toBe('Not installed')
    const card = screen.getByRole('region', { name: 'Claude Code is not on this computer' })
    fireEvent.click(within(card).getByRole('button', { name: 'Use Codex' }))
    await waitFor(() => expect(puts()).toEqual([{ agent: 'codex' }]))
    // Codex is here: ready, and no card.
    await waitFor(() => expect(screen.getByTestId('chat-state').textContent).toBe('Ready'))
    expect(screen.queryByRole('region', { name: /not on this computer/ })).toBeNull()
  })
  it('offers no other agent that is not here either, and looks again when the window comes back', async () => {
    let here = false
    const fetchNow = globalThis.fetch
    vi.stubGlobal('fetch', async (url: string, init?: any) => (url === '/api/chat/programs' ? ok({ claude: { state: here ? 'ready' : 'missing', installUrl: '' }, codex: { state: 'missing', installUrl: '' } }) : fetchNow(url, init)))
    useStudio.setState({ chat: { status: status({ state: 'idle' }), entries: [] } })
    render(<ChatPanel />)
    const card = await screen.findByRole('region', { name: 'Claude Code is not on this computer' })
    expect(within(card).getAllByRole('button').map((b) => b.textContent)).toEqual(['Install'])
    here = true
    act(() => void window.dispatchEvent(new Event('focus')))
    await waitFor(() => expect(screen.getByTestId('chat-state').textContent).toBe('Ready'))
  })
  it('the choice marks an agent whose program is not on this computer', async () => {
    render(<ChatPanel />)
    await screen.findByTestId('chat-billing')
    vi.stubGlobal('fetch', async (url: string) => ok(url === '/api/chat/programs' ? { claude: { state: 'missing', installUrl: '' }, codex: { state: 'ready' } } : settings))
    fireEvent.click(line())
    expect((await screen.findAllByText('Not installed')).at(-1)!.closest('label')!.textContent).toContain('Claude Code')
    // And the line over it does not call it ready before the first message.
    act(() => useStudio.setState({ chat: { status: status({ state: 'idle' }), entries: [] } }))
    expect(screen.getByTestId('chat-state').textContent).toBe('Not installed')
    expect(screen.getByTestId('chat-billing').textContent).toBe('')
  })

  it('names the answers to a question by what they do, not by the agent\'s own words', async () => {
    const options = [
      { id: 'a', name: 'Yes, and do not ask again', kind: 'allow_always' },
      { id: 'b', name: 'Proceed', kind: 'allow_once' },
      { id: 'c', name: 'No', kind: 'reject_once' },
      { id: 'd', name: 'Something new', kind: 'other' },
    ]
    useStudio.setState({ chat: { status: status({ state: 'working' }), entries: [{ id: 'p', role: 'permission', text: '', tool: null, at: '', permission: { requestId: 'r', title: 'dir', options, outcome: null } }] } })
    render(<ChatPanel />)
    expect(within(screen.getByTestId('chat-permission')).getAllByRole('button').map((b) => b.textContent)).toEqual(['Always allow', 'Allow', 'Deny', 'Something new'])
  })

  it('a saved Codex shows as the one chosen', async () => {
    settings.agent = 'codex'
    render(<ChatPanel />)
    await waitFor(() => expect(screen.getByTestId('chat-billing').textContent).toBe('your ChatGPT plan'))
    fireEvent.click(line())
    expect((screen.getByRole('radio', { name: 'Codex' }) as HTMLInputElement).checked).toBe(true)
  })

  it('after a change the message box goes by the agent chosen, not by the last one that ran', async () => {
    const s = useStudio.getState()
    useStudio.setState({ chat: { ...s.chat, status: { ...s.chat.status, agent: 'gemini' } } })
    render(<ChatPanel />)
    expect(await screen.findByRole('button', { name: /^Claude Code/ })).toBeTruthy()
    expect(screen.getByRole('textbox', { name: 'Message Claude Code' })).toBeTruthy()
  })

  it('signing in says what the account must have: no free Claude account has Claude Code', async () => {
    const authMethods = [{ id: 'x', name: 'x', description: null, kind: { type: 'agent' } }] as unknown as ChatStatus['authMethods']
    useStudio.setState({ chat: { status: status({ state: 'needsSignIn', authMethods }), entries: [] } })
    render(<ChatPanel />)
    const card = await screen.findByTestId('chat-sign-in')
    expect(card.textContent).toContain('Claude Code needs a paid plan.')
    act(() => useStudio.setState({ chat: { status: status({ state: 'needsSignIn', agent: 'Codex', authMethods }), entries: [] } }))
    expect(card.textContent).toContain('How much you can use depends on your plan.')
    // An agent of the person's own: OVS knows nothing of its plans.
    settings.agent = 'custom'
    await act(async () => useStudio.getState().loadAgentSettings())
    act(() => useStudio.setState({ chat: { status: status({ state: 'needsSignIn', agent: 'mine', authMethods }), entries: [] } }))
    expect(card.textContent).not.toMatch(/plan/)
  })

  it('another agent without its command opens on the field for it', async () => {
    settings.agent = 'custom'
    render(<ChatPanel />)
    const field = (await screen.findByLabelText(en.agentWindow.command)) as HTMLInputElement
    expect(screen.getByTestId('chat-state').textContent).toBe('Needs a command')
    // No program is named as an example: which one works for whom changes with its maker's plans.
    expect(field.placeholder).toBe('')
    fireEvent.change(field, { target: { value: 'my-agent --acp' } })
    fireEvent.submit(field.closest('form')!)
    await waitFor(() => expect(puts()).toEqual([{ customCommand: 'my-agent --acp' }]))
  })

  it('changing the agent while it works asks first', async () => {
    useStudio.setState({ chat: { status: status({ state: 'working' }), entries: [] } })
    render(<ChatPanel />)
    await screen.findByTestId('chat-billing')
    fireEvent.click(line())
    fireEvent.click(screen.getByRole('radio', { name: 'Another agent' }))
    await waitFor(() => expect(useStudio.getState().confirm?.ok).toBe(en.agentWindow.stopAndChange))
    expect(puts()).toEqual([])
    await act(async () => useStudio.getState().confirm!.resolve(false))
    expect(puts()).toEqual([])
  })

  it('Escape closes the choice and not the window', async () => {
    const outer = vi.fn()
    render(
      <div onKeyDown={outer}>
        <ChatPanel />
      </div>,
    )
    await screen.findByTestId('chat-billing')
    fireEvent.click(line())
    fireEvent.keyDown(screen.getByRole('radio', { name: 'Claude Code' }), { key: 'Escape' })
    expect(line().getAttribute('aria-expanded')).toBe('false')
    expect(outer).not.toHaveBeenCalled()
  })
})

describe('The model of the agent here', () => {
  const line = () => screen.getByTestId('chat-billing').closest('button')!
  const select = () => screen.getByRole('combobox', { name: 'Model' }) as HTMLSelectElement
  const names = () => [...select().options].map((o) => o.text)
  const chosen = () => select().selectedOptions[0]?.text
  const asked = () => calls.filter((c) => c.url.startsWith('/api/chat/models')).map((c) => c.url)
  const PROGRAMS = { claude: { state: 'ready', signIn: 'signedIn' }, codex: { state: 'ready', signIn: 'signedIn' } }
  const CLAUDE = [
    { id: 'opus', name: 'Opus 5.6', model: 'claude-opus-5-6' },
    { id: 'haiku', name: 'Haiku 5.5', model: 'claude-haiku-5-5' },
  ]
  const CODEX = [{ id: 'gpt-6-luna', name: 'GPT-6 Luna', model: 'gpt-6-luna' }]
  let programs: Record<string, any>

  beforeEach(() => {
    programs = structuredClone(PROGRAMS)
    models = { claude: () => ok({ models: CLAUDE }), codex: () => ok({ models: CODEX }) }
    const fetchNow = globalThis.fetch
    vi.stubGlobal('fetch', async (url: string, init?: any) => (url === '/api/chat/programs' ? ok(programs) : fetchNow(url, init)))
  })
  const opened = async () => {
    render(<ChatPanel />)
    await screen.findByTestId('chat-billing')
    fireEvent.click(line())
  }

  it('is asked for only when the choice is open, and only of the agent chosen', async () => {
    render(<ChatPanel />)
    await waitFor(() => expect(usePrograms.getState().programs?.claude?.state).toBe('ready'))
    expect(asked()).toEqual([])
    fireEvent.click(line())
    await waitFor(() => expect(names()).toEqual(['Automatic', 'Opus 5.6', 'Haiku 5.5']))
    expect(asked()).toEqual(['/api/chat/models?agent=claude'])
    expect(chosen()).toBe('Automatic')
    fireEvent.click(screen.getByRole('radio', { name: 'Codex' }))
    await waitFor(() => expect(names()).toEqual(['Automatic', 'GPT-6 Luna']))
    // Opened anew: asked anew.
    fireEvent.click(line())
    fireEvent.click(line())
    await waitFor(() => expect(asked()).toEqual(['claude', 'codex', 'codex'].map((a) => `/api/chat/models?agent=${a}`)))
  })

  it('a pick is kept for that agent, and Automatic takes it back', async () => {
    await opened()
    await waitFor(() => expect(names()).toContain('Haiku 5.5'))
    fireEvent.change(select(), { target: { value: 'haiku' } })
    await waitFor(() => expect(puts()).toEqual([{ claudeModel: 'haiku' }]))
    await waitFor(() => expect(chosen()).toBe('Haiku 5.5'))
    fireEvent.change(select(), { target: { value: '' } })
    await waitFor(() => expect(puts().at(-1)).toEqual({ claudeModel: null }))
    fireEvent.click(screen.getByRole('radio', { name: 'Codex' }))
    await waitFor(() => expect(names()).toContain('GPT-6 Luna'))
    fireEvent.change(select(), { target: { value: 'gpt-6-luna' } })
    await waitFor(() => expect(puts().at(-1)).toEqual({ codexModel: 'gpt-6-luna' }))
  })

  it('Automatic says which one is in use, once it is', async () => {
    settings.agent = 'codex'
    useStudio.setState({ chat: { status: status({ agent: 'Codex', model: 'gpt-6-luna' }), entries: [] } })
    await opened()
    await waitFor(() => expect(names()).toEqual(['Automatic (GPT-6 Luna)', 'GPT-6 Luna']))
    // One the list does not name, as the program calls it.
    act(() => useStudio.setState({ chat: { status: status({ agent: 'Codex', model: 'gpt-9' }), entries: [] } }))
    expect(names()[0]).toBe('Automatic (gpt-9)')
    // Not that of an agent that ran before, nor of one that has stopped.
    act(() => useStudio.setState({ chat: { status: status({ agent: 'Claude Code', model: 'claude-opus-5-6' }), entries: [] } }))
    expect(names()[0]).toBe('Automatic')
    act(() => useStudio.setState({ chat: { status: status({ state: 'idle', agent: 'Codex', model: 'gpt-6-luna' }), entries: [] } }))
    expect(names()[0]).toBe('Automatic')
  })

  it('is found by its whole name too, and not said of Automatic when another is picked', async () => {
    useStudio.setState({ chat: { status: status({ model: 'claude-opus-5-6' }), entries: [] } })
    await opened()
    await waitFor(() => expect(names()[0]).toBe('Automatic (Opus 5.6)'))
    fireEvent.change(select(), { target: { value: 'haiku' } })
    await waitFor(() => expect(names()[0]).toBe('Automatic'))
  })

  it('a kept one stays chosen while the list is awaited, when it is not in it, and when there is none', async () => {
    settings.claudeModel = 'old-one'
    let tell = (_: Response) => {}
    models.claude = () => new Promise<Response>((r) => (tell = r))
    await opened()
    await waitFor(() => expect(asked()).toHaveLength(1))
    expect(names()).toEqual(['Automatic', 'old-one'])
    expect(chosen()).toBe('old-one')
    await act(async () => tell(ok({ models: CLAUDE })))
    await waitFor(() => expect(names()).toEqual(['Automatic', 'old-one', 'Opus 5.6', 'Haiku 5.5']))
    expect(chosen()).toBe('old-one')
    models.claude = () => new Response('{}', { status: 500 })
    cleanup()
    calls = []
    await opened()
    await waitFor(() => expect(asked()).toHaveLength(1))
    await act(async () => new Promise((r) => setTimeout(r, 20)))
    expect(names()).toEqual(['Automatic', 'old-one'])
    expect(useStudio.getState().toast).toBeNull()
  })

  it('a late list of the agent before does not come under the one chosen now', async () => {
    let tell = (_: Response) => {}
    models.claude = () => new Promise<Response>((r) => (tell = r))
    await opened()
    await waitFor(() => expect(asked()).toHaveLength(1))
    fireEvent.click(screen.getByRole('radio', { name: 'Codex' }))
    await waitFor(() => expect(names()).toEqual(['Automatic', 'GPT-6 Luna']))
    await act(async () => tell(ok({ models: CLAUDE })))
    expect(names()).toEqual(['Automatic', 'GPT-6 Luna'])
  })

  it('who pays may change what there is: asked again', async () => {
    settings.keys = { anthropic: true, openai: false }
    await opened()
    await waitFor(() => expect(asked()).toHaveLength(1))
    fireEvent.click(screen.getByRole('radio', { name: 'API key' }))
    await waitFor(() => expect(asked()).toHaveLength(2))
  })

  it('no program, nothing to ask; another agent has no choice of OVS', async () => {
    programs.claude = { state: 'missing', installUrl: '' }
    settings.customCommand = 'my-agent'
    await opened()
    await waitFor(() => expect(usePrograms.getState().programs?.claude?.state).toBe('missing'))
    expect(asked()).toEqual([])
    fireEvent.click(screen.getByRole('radio', { name: 'Another agent' }))
    await waitFor(() => expect(screen.queryByRole('combobox', { name: 'Model' })).toBeNull())
    expect(asked()).toEqual([])
  })

  it('changing it while the agent works asks first', async () => {
    useStudio.setState({ chat: { status: status({ state: 'working' }), entries: [] } })
    await opened()
    await waitFor(() => expect(names()).toContain('Haiku 5.5'))
    fireEvent.change(select(), { target: { value: 'haiku' } })
    await waitFor(() => expect(useStudio.getState().confirm?.ok).toBe(en.agentWindow.stopAndChange))
    await act(async () => useStudio.getState().confirm!.resolve(false))
    expect(puts()).toEqual([])
    expect(chosen()).toBe('Automatic')
  })

  it('signed out is said before the first message, and not who would pay', async () => {
    programs.claude = { state: 'ready', signIn: 'signedOut' }
    useStudio.setState({ chat: { status: status({ state: 'idle' }), entries: [] } })
    render(<ChatPanel />)
    await waitFor(() => expect(screen.getByTestId('chat-state').textContent).toBe('Sign-in needed'))
    expect(screen.getByTestId('chat-state').className).toContain('state-needsSignIn')
    expect(screen.getByTestId('chat-billing').textContent).toBe('')
    // Signed in meanwhile: it is known when the agent is ready, and still when it rests.
    programs.claude = { state: 'ready', signIn: 'signedIn' }
    act(() => useStudio.setState({ chat: { status: status(), entries: [] } }))
    await waitFor(() => expect(usePrograms.getState().programs?.claude?.signIn).toBe('signedIn'))
    act(() => useStudio.setState({ chat: { status: status({ state: 'idle' }), entries: [] } }))
    expect(screen.getByTestId('chat-state').textContent).toBe('Ready')
    expect(screen.getByTestId('chat-billing').textContent).toBe('your Claude plan')
  })

  it('by key the sign-in of the program does not count', async () => {
    settings.claudeAuth = 'apiKey'
    settings.keys = { anthropic: true, openai: false }
    programs.claude = { state: 'ready', signIn: 'signedOut' }
    useStudio.setState({ chat: { status: status({ state: 'idle' }), entries: [] } })
    render(<ChatPanel />)
    await waitFor(() => expect(screen.getByTestId('chat-billing').textContent).toBe('your API key'))
    await waitFor(() => expect(usePrograms.getState().programs?.claude?.signIn).toBe('signedOut'))
    expect(screen.getByTestId('chat-state').textContent).toBe('Ready')
  })
})

describe('In your own app', () => {
  beforeEach(() => {
    settings.talk = 'ownApp'
  })
  const row = (app: string) => screen.findByTestId(`app-${app}`)

  it('not set up: Connect does it, then the row says what to do next', async () => {
    render(<ChatPanel />)
    const claude = await row('claude')
    expect(await within(claude).findByText('Not set up')).toBeTruthy()
    fireEvent.click(within(claude).getByRole('button', { name: 'Connect Claude Code' }))
    expect(await within(claude).findByText('Set up')).toBeTruthy()
    expect(claude.textContent).toContain(en.agentWindow.own.startThere)
    expect(within(claude).queryByRole('button')).toBeNull()
    expect(calls.find((c) => c.method === 'POST')).toEqual({ method: 'POST', url: '/api/connect/claude', body: { actor: { kind: 'human', name: 'user' } } })
    // Codex is its own row and was not touched.
    expect(within(await row('codex')).getByRole('button', { name: 'Connect Codex' })).toBeTruthy()
  })

  it('a refused Connect says why and leaves the button', async () => {
    connectReply = () => new Response(JSON.stringify({ error: { code: 'Io', message: 'disk full' } }), { status: 500 })
    render(<ChatPanel />)
    const codex = await row('codex')
    fireEvent.click(await within(codex).findByRole('button', { name: 'Connect Codex' }))
    expect(await within(codex).findByRole('alert')).toBeTruthy()
    expect(codex.textContent).toContain('ovs connect codex --yes')
    expect((within(codex).getByRole('button', { name: 'Connect Codex' }) as HTMLButtonElement).disabled).toBe(false)
  })

  it('skills of an older OVS are updated with one button', async () => {
    setups.claude = { mcp: 'ok', skill: 'outdated', cli: false, found: true }
    render(<ChatPanel />)
    fireEvent.click(await within(await row('claude')).findByRole('button', { name: 'Update Claude Code' }))
    await waitFor(async () => expect(within(await row('claude')).queryByRole('button')).toBeNull())
  })

  it('an entry an older OVS wrote for Codex is updated with one button', async () => {
    setups.codex = { mcp: 'outdated', skill: 'ok', cli: false, found: true }
    render(<ChatPanel />)
    const codex = await row('codex')
    fireEvent.click(await within(codex).findByRole('button', { name: 'Update Codex' }))
    await waitFor(() => expect(within(codex).queryByRole('button')).toBeNull())
  })

  it('connected: how many sessions when more than one, and which one works', async () => {
    useStudio.setState({ agents: [session('a', 'claude-code'), session('b', 'codex-mcp-client'), session('c', 'claude-code', true)] })
    render(<ChatPanel />)
    const claude = await row('claude')
    expect(claude.textContent).toContain('Connected')
    expect(claude.textContent).not.toContain('session')
    expect((await row('codex')).textContent).toContain('Connected')
    act(() => useStudio.setState({ agentWork: { editing: [{ actor: 'codex-mcp-client', runId: 'r1', description: 'Titles', sinceSec: 3, side: 'external' }], stopped: null } }))
    expect((await row('codex')).textContent).toContain('Working')
    expect(claude.textContent).not.toContain('Working')
    act(() => useStudio.setState({ agents: [session('a', 'claude-code'), session('d', 'claude-code')] }))
    expect(claude.textContent).toContain('2 sessions')
  })

  it('another app: Connect shows the sentence to send with Copy, and its settings in a fold; connected ones go by name', async () => {
    const writeText = vi.fn(async () => undefined)
    Object.defineProperty(navigator, 'clipboard', { value: { writeText }, configurable: true })
    useStudio.setState({ agents: [session('a', 'antigravity-client')] })
    render(<ChatPanel />)
    const other = await row('other')
    expect(screen.getByRole('article', { name: 'Antigravity' }).textContent).toContain('Connected')
    expect(within(other).queryByText(en.agentWindow.own.sentence)).toBeNull()
    fireEvent.click(within(other).getByRole('button', { name: 'Connect another app' }))
    fireEvent.click(within(other).getByRole('button', { name: en.agentWindow.own.copySentence }))
    expect(writeText).toHaveBeenCalledWith(en.agentWindow.own.sentence)
    expect(await within(other).findByText('Copied')).toBeTruthy()
    expect(other.textContent).not.toContain('MCP')
    fireEvent.click(within(other).getByRole('button', { name: en.agentWindow.own.byHand }))
    expect(await within(other).findByText('C:\\OVS\\ovs.exe')).toBeTruthy()
    expect(other.textContent).toContain('MCP')
  })

  it('what it is doing: the open run with Stop, else the last ones, above the apps; nothing at all before the first', async () => {
    render(<ChatPanel />)
    await row('claude')
    expect(screen.queryByRole('heading', { name: 'What it is doing' })).toBeNull()
    const run = (id: string, side: 'external' | 'inApp', description: string, endedAt: string | null) => ({ id, side, description, endedAt, startedAt: '2026-12-22T01:00:00Z', actor: { kind: 'agent' as const, name: 'claude-code' } })
    act(() =>
      useStudio.setState({
        agentWork: { editing: [{ actor: 'claude-code', runId: 'r9', description: 'Cut the pauses', sinceSec: 3, side: 'external' }], stopped: null },
        history: {
          ...useStudio.getState().history,
          runs: [run('r1', 'external', 'Add titles', '2026-12-22T01:01:00Z'), run('r2', 'inApp', 'From the chat here', '2026-12-22T01:02:00Z'), run('r9', 'external', 'Cut the pauses', null)],
        },
      }),
    )
    const heading = screen.getByRole('heading', { name: 'What it is doing' })
    expect(heading.compareDocumentPosition(await row('claude')) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy()
    expect(screen.getAllByTestId('doing-now')).toHaveLength(1)
    expect(screen.getByTestId('doing-now').textContent).toContain('Claude Code')
    expect(screen.queryByTestId('doing-done')).toBeNull()
    fireEvent.click(within(screen.getByTestId('doing-now')).getByRole('button', { name: 'Stop' }))
    await waitFor(() => expect(calls.some((c) => c.url === '/api/agent-work/stop')).toBe(true))
    act(() => useStudio.setState({ agentWork: { editing: [], stopped: null } }))
    expect(screen.getByRole('heading', { name: 'What it did' })).toBeTruthy()
    expect(screen.getAllByTestId('doing-done').map((r) => r.querySelector('.doing-what')!.textContent)).toEqual(['Add titles'])
  })

  it('a request goes to the agent that is there: to Copy when one is connected from its own app and the one here has not started', async () => {
    settings = { ...settings, talk: 'here' }
    useStudio.setState({ agents: [session('a1', 'claude-code')] })
    useStudio.getState().askAgent('Make a new transition page: ')
    const { unmount } = render(<ChatPanel />)
    expect((await screen.findByRole('region', { name: 'Your request' })).textContent).toContain('Make a new transition page:')
    expect(tab(/In your own app/).getAttribute('aria-selected')).toBe('true')
    // OVS turned the tab, not the user: their own choice stays.
    expect(puts()).toEqual([])
    // The window opened again shows the request that waits.
    unmount()
    render(<ChatPanel />)
    expect(await screen.findByRole('region', { name: 'Your request' })).toBeTruthy()
  })

  it.each([
    ['only the chat here is connected', () => useStudio.setState({ agents: [session('a1', 'claude-code', true)] })],
    ['the agent here has started', () => useStudio.setState({ agents: [session('a1', 'claude-code')], chat: { ...EMPTY_CHAT, status: status() } })],
    ['the user is writing here', () => {
      useStudio.setState({ agents: [session('a1', 'claude-code')] })
      render(<ChatPanel />)
      fireEvent.change(screen.getByTestId('chat-input'), { target: { value: 'make it shorter' } })
      cleanup()
    }],
  ])('a request goes into the message box when %s', async (_, given) => {
    settings = { ...settings, talk: 'here' }
    given()
    useStudio.getState().askAgent('Make a new transition page: ')
    render(<ChatPanel />)
    await waitFor(() => expect((screen.getByTestId('chat-input') as HTMLTextAreaElement).value).toContain('Make a new transition page: '))
    expect(screen.queryByRole('region', { name: 'Your request' })).toBeNull()
  })

  it('a handed-over request stays with Copy until it is cleared, and goes to the chat when the user goes there', async () => {
    useStudio.getState().askAgent('Bring in acme/odd for this PC')
    const { unmount } = render(<ChatPanel />)
    expect((await screen.findByRole('region', { name: 'Your request' })).textContent).toContain('Bring in acme/odd for this PC')
    // Closing the window does not lose it.
    unmount()
    render(<ChatPanel />)
    await screen.findByRole('region', { name: 'Your request' })
    fireEvent.click(tab(/Chat here/))
    await waitFor(() => expect((screen.getByTestId('chat-input') as HTMLTextAreaElement).value).toBe('Bring in acme/odd for this PC'))
    fireEvent.click(tab(/In your own app/))
    expect(await screen.findByRole('region', { name: 'Your request' })).toBeTruthy()
    fireEvent.click(screen.getByRole('button', { name: 'Clear' }))
    expect(screen.queryByRole('region', { name: 'Your request' })).toBeNull()
  })
})

describe('who edits', () => {
  it('asks only when the core has a request, on either tab, and answers with a side', async () => {
    const { rerender } = render(<ChatPanel />)
    expect(screen.queryByTestId('edit-question')).toBeNull()
    act(() => useStudio.setState({ control: { owner: 'inApp', request: { client: 'claude-code', at: '' } } }))
    rerender(<ChatPanel />)
    const q = screen.getByTestId('edit-question')
    expect(q.textContent).toContain('Claude Code')
    fireEvent.click(within(q).getByRole('button', { name: 'Keep here' }))
    await waitFor(() => expect(calls.filter((c) => c.url === '/api/control').at(-1)?.body).toEqual({ owner: 'inApp' }))
    fireEvent.click(within(q).getByRole('button', { name: 'Hand over' }))
    await waitFor(() => expect(calls.filter((c) => c.url === '/api/control').at(-1)?.body).toEqual({ owner: 'external' }))
    // The question never moves the user to another tab.
    expect(puts()).toEqual([])
  })
})

describe('names and words', () => {
  it('puts a session in the row of its app by what it calls itself', () => {
    expect(['claude-code', 'codex-mcp-client', 'antigravity-client', 'claude-ai'].map(appOf)).toEqual(['claude', 'codex', 'other', 'other'])
    expect(['claude-code', 'codex-mcp-client', 'antigravity-client', 'my-tool'].map(clientName)).toEqual(['Claude Code', 'Codex', 'Antigravity', 'my-tool'])
    expect(otherApps([session('a', 'my-tool'), session('b', 'my-tool'), session('c', 'my-tool', true)])).toEqual([{ name: 'my-tool', sessions: 2 }])
  })

  it('never says ACP, MCP or "outside agent", but for the one line in the fold', () => {
    const words = (v: unknown): string[] => (typeof v === 'string' ? [v] : typeof v === 'function' ? [v('X', 'Y') as string] : v && typeof v === 'object' ? Object.values(v).flatMap(words) : [])
    for (const m of [en, ko]) {
      const said = words({ ...m.agentWindow, own: { ...m.agentWindow.own, addServer: '' } })
      expect(said.length).toBeGreaterThan(40)
      for (const w of said) expect(w).not.toMatch(/\b(ACP|MCP)\b|outside agent|외부 에이전트/i)
      expect(m.agentWindow.own.addServer).toContain('MCP')
    }
  })
})

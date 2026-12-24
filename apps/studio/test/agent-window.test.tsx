// The agent window asks one thing: where do I talk to my agent? (spec: Open-VFX-Studio-dev
// specs/2026-12-22-agent-window-design.md) Two tabs, here and in the agent's own app; neither locks the project.
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { appOf, clientName, otherApps } from '../src/agents'
import { EMPTY_CHAT, type ChatStatus } from '../src/chat'
import { en } from '../src/i18n/en'
import { ko } from '../src/i18n/ko'
import { AgentDock } from '../src/panels/AgentDock'
import { ChatPanel } from '../src/panels/ChatPanel'
import { readDraftsAgain } from '../src/panels/agent/drafts'
import { readModelsAgain, usePrograms } from '../src/panels/agent/programs'
import { useStudio } from '../src/store'

type Call = { method: string; url: string; body: any }
const SETTINGS = { agent: 'claude', talk: 'here', customCommand: null, autoApproveOvsTools: true, claudeAuth: 'plan', claudeModel: null, codexModel: null, claudeEffort: null, codexEffort: null, keys: { anthropic: false, openai: false } }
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
  usePrograms.setState({ programs: {}, models: {} })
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
    agentOpen: true,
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

/** The button at the window's top right, and the screen it turns the window to. */
const cog = () => screen.getByRole('button', { name: 'Agent settings', pressed: false })
const back = () => screen.getByRole('button', { name: 'Back to the conversation' })
const openSettings = async () => {
  render(<AgentDock />)
  await screen.findByTestId('chat-billing')
  fireEvent.click(cog())
}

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

describe('Chat here: one line says the agent, its model and its state', () => {
  const line = () => screen.getByTestId('chat-state').closest('button')!

  it('says the model that answers; before one does, the one picked, by its name once that is known', async () => {
    useStudio.setState({ chat: { status: status({ model: 'Opus 5.6' }), entries: [] } })
    render(<ChatPanel />)
    await waitFor(() => expect(screen.getByTestId('chat-model').textContent).toBe('Opus 5.6'))
    expect(line().textContent).toContain('Claude Code')
    expect(screen.getByTestId('chat-state').textContent).toBe('Ready')
    // At rest: the recommended one, once the program was asked which that is.
    act(() => useStudio.setState({ chat: { status: status({ state: 'idle', model: null }), entries: [] } }))
    expect(screen.getByTestId('chat-model').textContent).toBe('')
    act(() => usePrograms.setState({ models: { claude: [{ id: 'opus', name: 'Opus 5.6', model: 'claude-opus-5-6', recommended: true }] } }))
    expect(screen.getByTestId('chat-model').textContent).toBe('Opus 5.6')
    settings.claudeModel = 'haiku'
    await act(async () => useStudio.getState().loadAgentSettings())
    expect(screen.getByTestId('chat-model').textContent).toBe('haiku')
    act(() => usePrograms.setState({ models: { claude: [{ id: 'haiku', name: 'Haiku 5.5', model: 'claude-haiku-5-5' }] } }))
    expect(screen.getByTestId('chat-model').textContent).toBe('Haiku 5.5')
    // Another agent chosen since: not the model of the one that ran.
    settings.agent = 'codex'
    await act(async () => useStudio.getState().loadAgentSettings())
    act(() => useStudio.setState({ chat: { status: status({ model: 'Opus 5.6' }), entries: [] } }))
    expect(screen.getByTestId('chat-model').textContent).toBe('')
  })

  it('says who pays only when every message costs', async () => {
    useStudio.setState({ chat: { status: status(), entries: [] } })
    render(<ChatPanel />)
    await waitFor(() => expect(screen.getByTestId('chat-state').textContent).toBe('Ready'))
    expect(screen.getByTestId('chat-billing').textContent).toBe('')
    settings = { ...settings, claudeAuth: 'apiKey', keys: { anthropic: true, openai: false } }
    await act(async () => useStudio.getState().loadAgentSettings())
    expect(screen.getByTestId('chat-billing').textContent).toBe('your API key')
  })

  it('the button at the top right turns the window to the settings and back', async () => {
    await openSettings()
    const w = screen.getByRole('dialog')
    expect(within(w).getByText('Agent settings')).toBeTruthy()
    expect(screen.queryByTestId('chat-input')).toBeNull()
    fireEvent.click(back())
    expect(await screen.findByTestId('chat-input')).toBeTruthy()
    // From there to the list of conversations, without a stop at the chat.
    fireEvent.click(cog())
    fireEvent.click(screen.getByRole('button', { name: 'Conversations' }))
    expect(cog()).toBeTruthy()
    expect(screen.queryByRole('group', { name: en.agentWindow.choice })).toBeNull()
  })

  it('a click on the line opens them too, and the keyboard is on the button that goes back', async () => {
    render(<AgentDock />)
    await screen.findByTestId('chat-billing')
    fireEvent.click(line())
    expect(screen.getByRole('group', { name: en.agentWindow.choice })).toBeTruthy()
    expect(document.activeElement).toBe(back())
  })

  it('what an agent needs before it can work is said once it is picked, never in the row of agents', async () => {
    const programs = { claude: { state: 'ready', signIn: 'signedOut' }, codex: { state: 'missing', installUrl: '' } }
    const fetchNow = globalThis.fetch
    vi.stubGlobal('fetch', async (url: string, init?: any) => (url === '/api/chat/programs' ? ok(programs) : fetchNow(url, init)))
    await openSettings()
    const tiles = () => screen.getAllByRole('radio').slice(0, 4).map((r) => r.closest('label')!.textContent)
    const plain = ['Claude Code', 'Codex', 'Antigravity', 'Other']
    const needs = () => screen.queryByTestId('agent-needs')?.textContent
    await waitFor(() => expect(needs()).toBe('Sign-in needed'))
    expect(tiles()).toEqual(plain)
    fireEvent.click(screen.getByRole('radio', { name: 'Codex' }))
    await waitFor(() => expect(needs()).toBe('Not installed'))
    expect(tiles()).toEqual(plain)
    fireEvent.click(screen.getByRole('radio', { name: 'Other' }))
    await waitFor(() => expect(needs()).toBeUndefined())
  })

  it('Antigravity stands after Codex by its own name, with its models and the account that pays', async () => {
    settings.keys = { anthropic: false, openai: true }
    models.antigravity = () => ok({ models: [{ id: 'gemini-helium', name: 'Gemini Helium', model: 'gemini-helium', efforts: ['low', 'high', 'xhigh'], effort: 'high', recommended: true }] })
    const fetchNow = globalThis.fetch
    vi.stubGlobal('fetch', async (url: string, init?: any) => (url === '/api/chat/programs' ? ok({ antigravity: { state: 'ready', signIn: 'signedIn' } }) : fetchNow(url, init)))
    await openSettings()
    const group = screen.getByRole('group', { name: en.agentWindow.choice })
    expect(within(group).getAllByRole('radio').map((r) => r.closest('label')!.textContent)).toEqual(['Claude Code', 'Codex', 'Antigravity', 'Other'])
    fireEvent.click(within(group).getByRole('radio', { name: 'Antigravity' }))
    await waitFor(() => expect(puts()).toEqual([{ agent: 'antigravity' }]))
    const list = (of: string) => screen.getByRole('combobox', { name: of }) as HTMLSelectElement
    // The key kept for OpenAI is not its own: the recommended one is still said.
    await waitFor(() => expect([...list('Model').options].map((o) => o.textContent)).toEqual(['Auto (Gemini Helium)', 'Gemini Helium']))
    expect([...list('Effort').options].map((o) => o.textContent)).toEqual(['Recommended (High)', 'Low', 'High', 'Very high'])
    expect(screen.getByText('your Google account')).toBeTruthy()
    fireEvent.change(list('Model'), { target: { value: 'gemini-helium' } })
    await waitFor(() => expect(puts().at(-1)).toEqual({ antigravityModel: 'gemini-helium' }))
    fireEvent.change(list('Effort'), { target: { value: 'xhigh' } })
    await waitFor(() => expect(puts().at(-1)).toEqual({ antigravityEffort: 'xhigh' }))
  })

  it('without Antigravity the card says which program it is, for who has only the app', async () => {
    settings.agent = 'antigravity'
    const fetchNow = globalThis.fetch
    const missing = { state: 'missing', installUrl: 'https://example.test/cli' }
    vi.stubGlobal('fetch', async (url: string, init?: any) => (url === '/api/chat/programs' ? ok({ claude: missing, codex: { state: 'ready' }, antigravity: missing }) : fetchNow(url, init)))
    useStudio.setState({ chat: { status: status({ state: 'idle' }), entries: [] } })
    render(<ChatPanel />)
    const card = await screen.findByRole('region', { name: 'Antigravity is not on this computer' })
    expect(card.textContent).toContain('It needs Antigravity CLI. The Antigravity app alone is not enough.')
    expect(within(card).getAllByRole('button').map((b) => b.textContent)).toEqual(['Install', 'Use Codex'])
  })

  it('the agent offered in its place is one that is signed in, before one that still has to be', async () => {
    settings.agent = 'antigravity'
    const fetchNow = globalThis.fetch
    const missing = { state: 'missing', installUrl: 'https://example.test/cli' }
    let programs: any = { claude: { state: 'ready', signIn: 'signedOut' }, codex: { state: 'ready', signIn: 'signedIn' }, antigravity: missing }
    vi.stubGlobal('fetch', async (url: string, init?: any) => (url === '/api/chat/programs' ? ok(programs) : fetchNow(url, init)))
    useStudio.setState({ chat: { status: status({ state: 'idle' }), entries: [] } })
    render(<ChatPanel />)
    const offered = async () => within(await screen.findByRole('region', { name: 'Antigravity is not on this computer' })).getAllByRole('button').at(-1)!.textContent
    expect(await offered()).toBe('Use Codex')
    cleanup()
    // None is signed in: the first one here, where the sign-in follows.
    programs = { ...programs, codex: { state: 'ready', signIn: 'signedOut' } }
    usePrograms.setState({ programs: null })
    render(<ChatPanel />)
    expect(await offered()).toBe('Use Claude Code')
  })

  // Measured on a Mac, whose letters are wider: "Claude Code" broke in two in a quarter of the row, and its logo stood higher.
  it('no agent’s name breaks in two: a tile is never narrower than its name, and the logos start at one height', () => {
    const css = readFileSync(join(__dirname, '../src/styles/agent.css'), 'utf8').replace(/\r/g, '')
    const rule = (name: string) => new RegExp(`\\n\\.${name} \\{([\\s\\S]*?)\\n\\}`).exec(css)![1]
    expect(rule('agent-which')).toContain('repeat(4, minmax(max-content, 1fr))')
    expect(rule('agent-option')).toContain('white-space: nowrap')
    expect(rule('agent-option')).toContain('justify-content: flex-start')
  })

  it('paying by key is a choice of Claude Code; Codex says which account pays', async () => {
    await openSettings()
    const group = screen.getByRole('group', { name: en.agentWindow.choice })
    expect(within(group).getByRole('radio', { name: 'Claude Code' })).toBeTruthy()
    expect(within(group).getByRole('radio', { name: 'Other' })).toBeTruthy()
    expect(within(group).getByRole('radio', { name: 'Codex' })).toBeTruthy()
    fireEvent.click(screen.getByRole('radio', { name: 'API key' }))
    await waitFor(() => expect(puts()).toEqual([{ claudeAuth: 'apiKey' }]))
    // No key yet: the field for it is there.
    fireEvent.change(await screen.findByLabelText('API key', { selector: 'input[type=password]' }), { target: { value: 'test-key' } })
    fireEvent.click(screen.getByRole('button', { name: 'Save' }))
    await waitFor(() => expect(calls.find((c) => c.url === '/api/agent-keys/anthropic')?.body).toEqual({ key: 'test-key' }))
    fireEvent.click(within(group).getByRole('radio', { name: 'Codex' }))
    expect(await screen.findByText('your ChatGPT plan')).toBeTruthy()
    expect(screen.queryByRole('radio', { name: 'API key' })).toBeNull()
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
    await openSettings()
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
    const google = [{ id: 'oauth-personal', name: 'Continue with Google', description: null, kind: { type: 'agent' } }] as unknown as ChatStatus['authMethods']
    settings.agent = 'antigravity'
    await act(async () => useStudio.getState().loadAgentSettings())
    act(() => useStudio.setState({ chat: { status: status({ state: 'needsSignIn', agent: 'Antigravity', authMethods: google }), entries: [] } }))
    expect(card.textContent).toContain('Once, with your Google account. The free plan works too.')
    // No key of it is kept in OVS.
    expect(within(card).getAllByRole('button').map((b) => b.textContent)).toEqual(['Sign in'])
    // An agent of the person's own: OVS knows nothing of its plans.
    settings.agent = 'custom'
    await act(async () => useStudio.getState().loadAgentSettings())
    act(() => useStudio.setState({ chat: { status: status({ state: 'needsSignIn', agent: 'mine', authMethods }), entries: [] } }))
    expect(card.textContent).not.toMatch(/plan/)
  })

  it('another agent without its command: the chat leads to the field for it', async () => {
    settings.agent = 'custom'
    render(<AgentDock />)
    await waitFor(() => expect(screen.getByTestId('chat-state').textContent).toBe('Needs a command'))
    // The chat has the one step there is, not an empty page.
    act(() => useStudio.setState({ chat: { status: status({ state: 'idle' }), entries: [{ id: 'e1', role: 'agent', text: 'Done.', tool: null, permission: null, parent: null, at: '' }] as never } }))
    // After what was said before, where the eye is.
    expect(screen.getByText('Done.').compareDocumentPosition(screen.getByTestId('chat-lacks')) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy()
    fireEvent.click(within(screen.getByTestId('chat-lacks')).getByRole('button', { name: 'Agent settings' }))
    const field = (await screen.findByLabelText(en.agentWindow.command)) as HTMLInputElement
    // No program is named as an example: which one works for whom changes with its maker's plans.
    expect(field.placeholder).toBe('')
    fireEvent.change(field, { target: { value: 'my-agent --acp' } })
    fireEvent.submit(field.closest('form')!)
    await waitFor(() => expect(puts()).toEqual([{ customCommand: 'my-agent --acp' }]))
  })

  it('changing the agent while it works asks first', async () => {
    useStudio.setState({ chat: { status: status({ state: 'working' }), entries: [] } })
    await openSettings()
    fireEvent.click(screen.getByRole('radio', { name: 'Other' }))
    await waitFor(() => expect(useStudio.getState().confirm?.ok).toBe(en.agentWindow.stopAndChange))
    expect(puts()).toEqual([])
    await act(async () => useStudio.getState().confirm!.resolve(false))
    expect(puts()).toEqual([])
  })

  it('Escape goes back to the chat and not out of the window', async () => {
    await openSettings()
    fireEvent.keyDown(screen.getByRole('radio', { name: 'Claude Code' }), { key: 'Escape' })
    expect(await screen.findByTestId('chat-input')).toBeTruthy()
    expect(useStudio.getState().agentOpen).toBe(true)
  })
})

describe('The model of the agent here', () => {
  const list = (of = 'Model') => screen.getByRole('combobox', { name: of }) as HTMLSelectElement
  const names = (of?: string) => [...list(of).options].map((o) => o.textContent)
  const chosen = (of?: string) => list(of).selectedOptions[0]?.textContent
  const take = (name: string, of?: string) => fireEvent.change(list(of), { target: { value: [...list(of).options].find((o) => o.textContent === name)!.value } })
  const asked = () => calls.filter((c) => c.url.startsWith('/api/chat/models')).map((c) => c.url)
  const PROGRAMS = { claude: { state: 'ready', signIn: 'signedIn' }, codex: { state: 'ready', signIn: 'signedIn' } }
  const CLAUDE = [
    { id: 'opus', name: 'Opus 5.6', model: 'claude-opus-5-6', efforts: ['low', 'medium', 'high', 'xhigh', 'max'], effort: 'high', recommended: true },
    { id: 'haiku', name: 'Haiku 5.5', model: 'claude-haiku-5-5', efforts: ['low', 'high'], effort: 'high' },
    { id: 'old', name: 'Haiku 4.5', model: 'claude-haiku-4-5', efforts: [], older: true },
  ]
  const CODEX = [{ id: 'gpt-6-luna', name: 'GPT-6 Luna', model: 'gpt-6-luna', efforts: ['low', 'ultra'], effort: 'low', recommended: true }]
  let programs: Record<string, any>

  beforeEach(() => {
    programs = structuredClone(PROGRAMS)
    models = { claude: () => ok({ models: CLAUDE }), codex: () => ok({ models: CODEX }) }
    const fetchNow = globalThis.fetch
    vi.stubGlobal('fetch', async (url: string, init?: any) => (url === '/api/chat/programs' ? ok(programs) : fetchNow(url, init)))
  })
  const opened = openSettings

  it('is asked for only when the settings are open, and only of the agent chosen', async () => {
    render(<AgentDock />)
    await waitFor(() => expect(usePrograms.getState().programs?.claude?.state).toBe('ready'))
    expect(asked()).toEqual([])
    fireEvent.click(cog())
    await waitFor(() => expect(names()).toEqual(['Auto (Opus 5.6)', 'Opus 5.6', 'Haiku 5.5', 'Haiku 4.5']))
    expect(asked()).toEqual(['/api/chat/models?agent=claude'])
    expect(chosen()).toBe('Auto (Opus 5.6)')
    fireEvent.click(screen.getByRole('radio', { name: 'Codex' }))
    await waitFor(() => expect(names()).toEqual(['Auto (GPT-6 Luna)', 'GPT-6 Luna']))
    // Opened anew: asked anew, with the last answer there at once.
    fireEvent.click(back())
    fireEvent.click(cog())
    expect(names()).toEqual(['Auto (GPT-6 Luna)', 'GPT-6 Luna'])
    await waitFor(() => expect(asked()).toEqual(['claude', 'codex', 'codex'].map((a) => `/api/chat/models?agent=${a}`)))
  })

  it('a pick is kept for that agent, and Auto takes it back', async () => {
    await opened()
    await waitFor(() => expect(names()).toContain('Haiku 5.5'))
    take('Haiku 5.5')
    await waitFor(() => expect(puts()).toEqual([{ claudeModel: 'haiku' }]))
    await waitFor(() => expect(chosen()).toBe('Haiku 5.5'))
    take('Auto (Opus 5.6)')
    await waitFor(() => expect(puts().at(-1)).toEqual({ claudeModel: null }))
    fireEvent.click(screen.getByRole('radio', { name: 'Codex' }))
    await waitFor(() => expect(names()).toContain('GPT-6 Luna'))
    take('GPT-6 Luna')
    await waitFor(() => expect(puts().at(-1)).toEqual({ codexModel: 'gpt-6-luna' }))
  })

  it('Auto says which one that is, before a message and in use', async () => {
    settings.agent = 'codex'
    models.codex = () => ok({ models: [...CODEX, { id: 'gpt-6-terra', name: 'GPT-6 Terra', model: 'gpt-6-terra', efforts: ['high'], effort: 'high' }] })
    await opened()
    const now = () => names()[0]
    await waitFor(() => expect(now()).toBe('Auto (GPT-6 Luna)'))
    // One that answers says it itself: with a provider of the person's own it is another one.
    act(() => useStudio.setState({ chat: { status: status({ agent: 'Codex', model: 'llama' }), entries: [] } }))
    expect(now()).toBe('Auto (llama)')
    // Not that of an agent that ran before, nor of one that has stopped, nor when another is picked.
    act(() => useStudio.setState({ chat: { status: status({ agent: 'Claude Code', model: 'Opus 5.6' }), entries: [] } }))
    expect(now()).toBe('Auto (GPT-6 Luna)')
    act(() => useStudio.setState({ chat: { status: status({ state: 'idle', agent: 'Codex', model: 'llama' }), entries: [] } }))
    expect(now()).toBe('Auto (GPT-6 Luna)')
    take('GPT-6 Terra')
    await waitFor(() => expect(chosen()).toBe('GPT-6 Terra'))
    act(() => useStudio.setState({ chat: { status: status({ agent: 'Codex', model: 'GPT-6 Terra' }), entries: [] } }))
    expect(now()).toBe('Auto (GPT-6 Luna)')
    expect(names('Effort')).toEqual(['Recommended (High)', 'High'])
  })

  it('with an OpenAI key the list of the plan does not say what answers', async () => {
    settings.agent = 'codex'
    settings.keys = { anthropic: false, openai: true }
    await opened()
    await waitFor(() => expect(names()).toEqual(['Auto', 'GPT-6 Luna']))
    expect(names('Effort')[0]).toBe('Auto')
  })

  it('a kept one stays chosen while the list is awaited, when it is not in it, and when there is none', async () => {
    settings.claudeModel = 'old-one'
    let tell = (_: Response) => {}
    models.claude = () => new Promise<Response>((r) => (tell = r))
    await opened()
    await waitFor(() => expect(asked()).toHaveLength(1))
    expect(names()).toEqual(['Auto', 'old-one'])
    expect(chosen()).toBe('old-one')
    await act(async () => tell(ok({ models: CLAUDE })))
    await waitFor(() => expect(names()).toEqual(['Auto (Opus 5.6)', 'old-one', 'Opus 5.6', 'Haiku 5.5', 'Haiku 4.5']))
    expect(chosen()).toBe('old-one')
    models.claude = () => new Response('{}', { status: 500 })
    cleanup()
    calls = []
    usePrograms.setState({ models: {} })
    await opened()
    await waitFor(() => expect(asked()).toHaveLength(1))
    await act(async () => new Promise((r) => setTimeout(r, 20)))
    expect(names()).toEqual(['Auto', 'old-one'])
    expect(useStudio.getState().toast).toBeNull()
  })

  it('the names are known again the next time the app opens, before a program is asked', async () => {
    settings.claudeModel = 'haiku'
    await opened()
    await waitFor(() => expect(chosen()).toBe('Haiku 5.5'))
    usePrograms.setState({ models: {} })
    readModelsAgain()
    cleanup()
    render(<AgentDock />)
    await waitFor(() => expect(screen.getByTestId('chat-model').textContent).toBe('Haiku 5.5'))
    // What was kept there and cannot be read is as nothing.
    localStorage.setItem('ovs.agentModels', '{"claude": 3}')
    readModelsAgain()
    await waitFor(() => expect(screen.getByTestId('chat-model').textContent).toBe('haiku'))
    localStorage.removeItem('ovs.agentModels')
  })

  it('a late list of the agent before does not come under the one chosen now', async () => {
    let tell = (_: Response) => {}
    models.claude = () => new Promise<Response>((r) => (tell = r))
    await opened()
    await waitFor(() => expect(asked()).toHaveLength(1))
    fireEvent.click(screen.getByRole('radio', { name: 'Codex' }))
    await waitFor(() => expect(names()).toEqual(['Auto (GPT-6 Luna)', 'GPT-6 Luna']))
    await act(async () => tell(ok({ models: CLAUDE })))
    expect(names()).toEqual(['Auto (GPT-6 Luna)', 'GPT-6 Luna'])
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
    fireEvent.click(screen.getByRole('radio', { name: 'Other' }))
    await waitFor(() => expect(screen.queryByRole('combobox')).toBeNull())
    expect(asked()).toEqual([])
  })

  it('changing it while the agent works asks first', async () => {
    useStudio.setState({ chat: { status: status({ state: 'working' }), entries: [] } })
    await opened()
    await waitFor(() => expect(names()).toContain('Haiku 5.5'))
    take('Haiku 5.5')
    await waitFor(() => expect(useStudio.getState().confirm?.ok).toBe(en.agentWindow.stopAndChange))
    await act(async () => useStudio.getState().confirm!.resolve(false))
    expect(puts()).toEqual([])
    expect(chosen()).toBe('Auto (Opus 5.6)')
  })

  it('how much it thinks: what the model picked knows, in words of ours where there are some', async () => {
    await opened()
    await waitFor(() => expect(names('Effort')).toEqual(['Recommended (High)', 'Low', 'Medium', 'High', 'Very high', 'Max']))
    expect(chosen('Effort')).toBe('Recommended (High)')
    take('Max', 'Effort')
    await waitFor(() => expect(puts()).toEqual([{ claudeEffort: 'max' }]))
    await waitFor(() => expect(chosen('Effort')).toBe('Max'))
    // A model that does not know it takes it back, in the same step.
    take('Haiku 5.5')
    await waitFor(() => expect(puts().at(-1)).toEqual({ claudeModel: 'haiku', claudeEffort: null }))
    await waitFor(() => expect(names('Effort')).toEqual(['Recommended (High)', 'Low', 'High']))
    take('High', 'Effort')
    await waitFor(() => expect(chosen('Effort')).toBe('High'))
    take('Opus 5.6')
    await waitFor(() => expect(puts().at(-1)).toEqual({ claudeModel: 'opus' }))
    expect(chosen('Effort')).toBe('High')
    // One without a choice has no line for it.
    take('Haiku 4.5')
    await waitFor(() => expect(puts().at(-1)).toEqual({ claudeModel: 'old', claudeEffort: null }))
    await waitFor(() => expect(screen.queryByRole('combobox', { name: 'Effort' })).toBeNull())
    fireEvent.click(screen.getByRole('radio', { name: 'Codex' }))
    await waitFor(() => expect(names('Effort')).toEqual(['Auto (Low)', 'Low', 'Ultra']))
    take('Ultra', 'Effort')
    await waitFor(() => expect(puts().at(-1)).toEqual({ codexEffort: 'ultra' }))
  })

  it('an effort that was picked shows while the list is awaited', async () => {
    settings.claudeEffort = 'max'
    models.claude = () => new Promise<Response>(() => {})
    await opened()
    await waitFor(() => expect(asked()).toHaveLength(1))
    expect(names('Effort')).toEqual(['Auto', 'Max'])
    expect(chosen('Effort')).toBe('Max')
  })

  it('signed out is said before the first message', async () => {
    programs.claude = { state: 'ready', signIn: 'signedOut' }
    useStudio.setState({ chat: { status: status({ state: 'idle' }), entries: [] } })
    render(<ChatPanel />)
    await waitFor(() => expect(screen.getByTestId('chat-state').textContent).toBe('Sign-in needed'))
    expect(screen.getByTestId('chat-state').className).toContain('state-needsSignIn')
    // Signed in meanwhile: it is known when the agent is ready, and still when it rests.
    programs.claude = { state: 'ready', signIn: 'signedIn' }
    act(() => useStudio.setState({ chat: { status: status(), entries: [] } }))
    await waitFor(() => expect(usePrograms.getState().programs?.claude?.signIn).toBe('signedIn'))
    act(() => useStudio.setState({ chat: { status: status({ state: 'idle' }), entries: [] } }))
    expect(screen.getByTestId('chat-state').textContent).toBe('Ready')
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

// The agent floats (spec: 2026-12-08-floating-agent-design.md): an orb at the bottom right from the start (the welcome
// screen too), a chat window it opens, no Agent tab.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { Layout } from '../src/panels/Layout'
import { clampDock, clampWindowSize } from '../src/panels/AgentDock'
import { relativeWhen } from '../src/panels/ConversationList'
import { MESSAGES } from '../src/i18n/prefs'
import { useStudio } from '../src/store'
import { EMPTY_CHAT } from '../src/chat'
import { useOrb } from '../src/workspace/orbRoom'
import { buildFixture } from './fixtures'

// jsdom has no PointerEvent: without one, pointer events lose their button and coordinates.
if (!('PointerEvent' in globalThis)) {
  class PointerEventShim extends MouseEvent {
    pointerId: number
    constructor(type: string, init: PointerEventInit = {}) {
      super(type, init)
      this.pointerId = init.pointerId ?? 0
    }
  }
  ;(globalThis as { PointerEvent?: unknown }).PointerEvent = PointerEventShim
}

let served: ReturnType<typeof buildFixture> | null = null
let keptChat: unknown = null
beforeEach(() => {
  keptChat = null
  HTMLCanvasElement.prototype.getContext = (() => null) as never
  localStorage.clear()
  served = null
  vi.stubGlobal('fetch', async (url: string, init?: { method?: string }) => {
    const u = String(url)
    const ok = (v: unknown) => new Response(JSON.stringify(v), { status: 200 })
    if (u === '/api/recent') return ok({ projects: [] })
    if (u === '/api/chat' && keptChat) return ok(keptChat)
    if (u === '/api/settings') return ok({ agent: 'claude', customCommand: null, autoApproveOvsTools: true, claudeAuth: 'plan', developerMode: false, keys: {} })
    if (u === '/api/project' && served) return ok({ dir: 'C:/work/Fx', project: served.project, rev: 0 })
    if (u.startsWith('/api/sequence/') && served) return ok({ ...served.sequences.get(served.seqId), rev: 0 })
    if (u === '/api/project') return new Response(JSON.stringify({ error: { code: 'NoProject', message: 'no project is open' } }), { status: 400 })
    if (init?.method === 'POST') return ok({})
    return ok({ agents: [], jobs: [], comments: [], entries: [], runs: [] })
  })
  useStudio.setState({ lang: 'en', project: null, dir: null, agentOpen: false, chat: EMPTY_CHAT })
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

const orb = () => screen.getByRole('button', { name: 'Agent' })
const win = () => screen.queryByRole('dialog', { name: 'Agent' })

describe('the floating agent', () => {
  it('its place is still known to the panels under it when a project opens from the welcome screen', async () => {
    render(<Layout />)
    await waitFor(() => expect(orb()).toBeTruthy())
    const place = useOrb.getState().at
    expect(place).not.toBeNull()
    served = buildFixture()
    await act(async () => useStudio.getState().load())
    await waitFor(() => expect(document.querySelector('[data-testid="timeline"]')).toBeTruthy())
    expect(orb()).toBeTruthy()
    expect(useOrb.getState().at).toEqual(place)
    cleanup()
    expect(useOrb.getState().at).toBeNull()
  })

  it('has the mark on it, and a stop leaves no sign of work done', async () => {
    const chat = (state: string) => act(() => useStudio.getState().handleEvent({ type: 'chat', status: { ...useStudio.getState().chat.status, state } as never }))
    render(<Layout />)
    expect(orb().querySelector('.live-mark')).toBeTruthy()
    chat('working')
    fireEvent.click(orb())
    fireEvent.click(await screen.findByRole('button', { name: 'Stop' }))
    expect(useStudio.getState().chatStopped).toBe(true)
    chat('ready')
    // The next turn is a new one.
    chat('working')
    expect(useStudio.getState().chatStopped).toBe(false)
  })

  it('is an orb on the welcome screen too; it opens and closes the chat window', () => {
    render(<Layout />)
    expect(screen.getByTestId('welcome')).toBeTruthy()
    expect(win()).toBeNull()
    fireEvent.click(orb())
    expect(win()).toBeTruthy()
    fireEvent.keyDown(win()!, { key: 'Escape' })
    expect(win()).toBeNull()
    // The keyboard goes on from the orb, not from the top of the page.
    expect(document.activeElement).toBe(orb())
  })

  it('Ctrl+J opens and closes it from anywhere', () => {
    render(<Layout />)
    fireEvent.keyDown(document.body, { key: 'j', ctrlKey: true })
    expect(win()).toBeTruthy()
    fireEvent.keyDown(document.body, { key: 'j', ctrlKey: true })
    expect(win()).toBeNull()
  })

  it('there is no Agent tab any more', async () => {
    served = buildFixture()
    await useStudio.getState().load()
    render(<Layout />)
    expect(screen.queryByTestId('tab-chat')).toBeNull()
    expect(orb()).toBeTruthy()
  })

  it('marks a reply that came while closed, and shows when the agent works', () => {
    render(<Layout />)
    expect(orb().dataset.unread).toBeUndefined()
    act(() => useStudio.getState().handleEvent({ type: 'chat', status: { ...useStudio.getState().chat.status, state: 'working' } }))
    expect(orb().classList.contains('working')).toBe(true)
    expect(orb().dataset.unread).toBeUndefined()
    act(() => useStudio.getState().handleEvent({ type: 'chat', entry: { id: 'e1', role: 'agent', text: 'Done.', at: '' } as never }))
    expect(orb().dataset.unread).toBe('true')
    fireEvent.click(orb())
    expect(orb().dataset.unread).toBeUndefined()
    // A reply that comes while the window is open is read.
    act(() => useStudio.getState().handleEvent({ type: 'chat', entry: { id: 'e2', role: 'agent', text: 'More.', at: '' } as never }))
    fireEvent.click(orb())
    expect(orb().dataset.unread).toBeUndefined()
  })

  it('a conversation that was already there when the app opened is not new', async () => {
    keptChat = { status: { state: 'idle', agent: null, authMethods: [], error: null, queued: 0 }, entries: [{ id: 'old', role: 'agent', text: 'Earlier.', at: '' }] }
    render(<Layout />)
    // A project opens (or the page reloads with one): the kept transcript loads whole, after the orb is on screen.
    served = buildFixture()
    await act(() => useStudio.getState().load())
    await waitFor(() => expect(useStudio.getState().chat.entries.length).toBe(1))
    expect(orb().dataset.unread).toBeUndefined()
  })
})

const dock = () => document.querySelector<HTMLElement>('.agent-dock')!
const place = () => ({ right: parseFloat(dock().style.right), bottom: parseFloat(dock().style.bottom) })

describe('dragging it', () => {
  it('the browser never picks up the logo picture as a file (that stopped the drag)', () => {
    render(<Layout />)
    for (const img of orb().querySelectorAll('img')) expect(img.getAttribute('draggable')).toBe('false')
    // A native drag that starts anyway is refused.
    expect(fireEvent.dragStart(orb())).toBe(false)
  })

  it('follows the pointer, does not open on the drop, and stays where it was put', () => {
    render(<Layout />)
    expect(place()).toEqual({ right: 20, bottom: 20 })
    fireEvent.pointerDown(orb(), { button: 0, pointerId: 1, clientX: 900, clientY: 700 })
    fireEvent.pointerMove(orb(), { pointerId: 1, clientX: 700, clientY: 500 })
    fireEvent.pointerUp(orb(), { pointerId: 1, clientX: 700, clientY: 500 })
    fireEvent.click(orb())
    expect(place()).toEqual({ right: 220, bottom: 220 })
    expect(win()).toBeNull()
    expect(JSON.parse(localStorage.getItem('ovs.agentDock')!)).toEqual({ right: 220, bottom: 220 })
  })

  it('moves smoothly: while held it glides by transform (no re-layout of the chat), lifted; it settles on the drop', async () => {
    render(<Layout />)
    fireEvent.pointerDown(orb(), { button: 0, pointerId: 1, clientX: 900, clientY: 700 })
    fireEvent.pointerMove(orb(), { pointerId: 1, clientX: 700, clientY: 500 })
    expect(dock().classList.contains('dragging')).toBe(true)
    expect(place()).toEqual({ right: 20, bottom: 20 }) // its place changes once, on the drop
    // It eases toward the pointer over a few frames and arrives there.
    await waitFor(() => expect(dock().style.transform).toBe('translate3d(-200px, -200px, 0px)'))
    fireEvent.pointerUp(orb(), { pointerId: 1, clientX: 700, clientY: 500 })
    expect(dock().classList.contains('dragging')).toBe(false)
    expect(place()).toEqual({ right: 220, bottom: 220 })
    await waitFor(() => expect(dock().style.transform).toBe(''))
  })

  it('a cancelled drag lets go: later moves do not carry the orb', () => {
    render(<Layout />)
    fireEvent.pointerDown(orb(), { button: 0, pointerId: 1, clientX: 900, clientY: 700 })
    fireEvent.pointerMove(orb(), { pointerId: 1, clientX: 800, clientY: 700 })
    fireEvent.pointerCancel(orb(), { pointerId: 1 })
    fireEvent.pointerMove(orb(), { pointerId: 1, clientX: 300, clientY: 300 })
    expect(place()).toEqual({ right: 120, bottom: 20 })
    // The next click still opens it.
    fireEvent.click(orb())
    expect(win()).toBeTruthy()
  })

  it('opened high up or at the left edge, the chat window stays on screen; closed, the orb goes back to its place', () => {
    localStorage.setItem('ovs.agentDock', JSON.stringify({ right: 2000, bottom: 2000 }))
    render(<Layout />)
    const closed = place()
    fireEvent.click(orb())
    const open = place()
    // The window is 1600 × 768 (test/setup.ts): the window (380 wide, min(560, 768 - 140) tall) and the orb under it fit.
    expect(open.right).toBeLessThanOrEqual(1600 - 380 - 8)
    expect(open.bottom).toBeLessThanOrEqual(768 - (560 + 12 + 56) - 8)
    fireEvent.click(orb())
    expect(place()).toEqual(closed)
  })
})

describe('conversations in the window', () => {
  const ago = (min: number) => new Date(Date.now() - min * 60_000).toISOString()
  const list = {
    current: 'c1',
    conversations: [
      { id: 'c1', title: 'Add a title to the intro', createdAt: ago(10), updatedAt: ago(2), agent: 'claude', entries: 12 },
      { id: 'c2', title: '', createdAt: ago(3000), updatedAt: ago(1500), agent: 'antigravity', entries: 40 },
    ],
  }

  it('the header has Conversations and New conversation', () => {
    render(<Layout />)
    fireEvent.click(orb())
    const w = win()!
    expect(screen.getByRole('button', { name: 'Conversations' }).closest('[role=dialog]')).toBe(w)
    expect(screen.getByRole('button', { name: 'New conversation' }).closest('[role=dialog]')).toBe(w)
  })

  it('the list shows title, agent, when and count, newest first, and marks the open one', () => {
    useStudio.setState({ conversations: list })
    render(<Layout />)
    fireEvent.click(orb())
    fireEvent.click(screen.getByRole('button', { name: 'Conversations' }))
    const rows = screen.getAllByTestId('conversation-row')
    expect(rows.map((r) => r.querySelector('.conversation-title')!.textContent)).toEqual(['Add a title to the intro', 'New conversation'])
    expect(rows[0]!.textContent).toContain('Claude Code')
    expect(rows[0]!.textContent).toContain('2 min ago')
    expect(rows[0]!.textContent).toContain('12 messages')
    expect(rows[1]!.textContent).toContain('Antigravity')
    expect(rows[1]!.textContent).toContain('Yesterday')
    expect(rows[0]!.querySelector('[aria-current=true]')).toBeTruthy()
    expect(rows[1]!.querySelector('[aria-current=true]')).toBeNull()
  })

  it('picking one opens it and returns to the chat', async () => {
    const posts: { url: string; body: unknown }[] = []
    const prev = globalThis.fetch
    vi.stubGlobal('fetch', async (url: string, init?: { method?: string; body?: string }) => {
      if (init?.method === 'POST') posts.push({ url: String(url), body: JSON.parse(init.body ?? '{}') })
      return prev(url, init as never)
    })
    useStudio.setState({ conversations: list })
    render(<Layout />)
    fireEvent.click(orb())
    fireEvent.click(screen.getByRole('button', { name: 'Conversations' }))
    fireEvent.click(screen.getAllByTestId('conversation-open')[1]!)
    await waitFor(() => expect(posts).toContainEqual({ url: '/api/chat/open', body: { id: 'c2' } }))
    await waitFor(() => expect(screen.queryByTestId('conversation-row')).toBeNull())
  })

  it('Escape in the list goes back, a second Escape closes the window', () => {
    useStudio.setState({ conversations: list })
    render(<Layout />)
    fireEvent.click(orb())
    fireEvent.click(screen.getByRole('button', { name: 'Conversations' }))
    fireEvent.keyDown(screen.getAllByTestId('conversation-row')[0]!, { key: 'Escape' })
    expect(screen.queryByTestId('conversation-row')).toBeNull()
    expect(win()).toBeTruthy()
    fireEvent.keyDown(win()!, { key: 'Escape' })
    expect(win()).toBeNull()
  })

  it('Escape goes back from the list wherever the focus is (the header button, an empty list)', () => {
    useStudio.setState({ conversations: { current: null, conversations: [] } })
    render(<Layout />)
    fireEvent.click(orb())
    const listButton = screen.getByRole('button', { name: 'Conversations' })
    fireEvent.click(listButton)
    fireEvent.keyDown(screen.getByRole('button', { name: 'Back to the conversation' }), { key: 'Escape' })
    expect(win()).toBeTruthy()
    expect(screen.getByRole('button', { name: 'Conversations' })).toBeTruthy()
  })

  it('relativeWhen: just now, minutes, hours, yesterday, then the date', () => {
    const m = MESSAGES.en
    const now = new Date('2026-12-08T12:00:00Z')
    const at = (ms: number) => new Date(now.getTime() - ms).toISOString()
    expect(relativeWhen(at(20_000), now, m)).toBe('Just now')
    expect(relativeWhen(at(5 * 60_000), now, m)).toBe('5 min ago')
    expect(relativeWhen(at(3 * 3_600_000), now, m)).toBe('3 h ago')
    expect(relativeWhen(at(30 * 3_600_000), now, m)).toBe('Yesterday')
    expect(relativeWhen(at(5 * 86_400_000), now, m)).toMatch(/Dec|12/)
  })
})

describe('sizing the window', () => {
  const box = () => screen.getByRole('dialog', { name: 'Agent' })
  const sizeOf = () => ({ w: parseFloat(box().style.width), h: parseFloat(box().style.height) })
  const grip = (edge: string) => box().querySelector<HTMLElement>(`.agent-resize.is-${edge}`)!

  it('starts at 380 × min(560, height - 140)', () => {
    render(<Layout />)
    fireEvent.click(orb())
    expect(sizeOf()).toEqual({ w: 380, h: 560 })
  })

  it('the top-left corner grows it up and left (it sits above the orb), and the size is kept', () => {
    const { unmount } = render(<Layout />)
    fireEvent.click(orb())
    fireEvent.pointerDown(grip('corner'), { button: 0, pointerId: 1, clientX: 600, clientY: 200 })
    fireEvent.pointerMove(grip('corner'), { pointerId: 1, clientX: 500, clientY: 120 })
    fireEvent.pointerUp(grip('corner'), { pointerId: 1, clientX: 500, clientY: 120 })
    expect(sizeOf()).toEqual({ w: 480, h: 640 })
    expect(place()).toEqual({ right: 20, bottom: 20 }) // the bottom-right stays put
    expect(JSON.parse(localStorage.getItem('ovs.agentWindow')!)).toEqual({ w: 480, h: 640 })
    unmount()
    useStudio.setState({ agentOpen: false })
    render(<Layout />)
    fireEvent.click(orb())
    expect(sizeOf()).toEqual({ w: 480, h: 640 })
  })

  it('the left edge changes only the width, the top edge only the height', () => {
    render(<Layout />)
    fireEvent.click(orb())
    fireEvent.pointerDown(grip('left'), { button: 0, pointerId: 1, clientX: 600, clientY: 400 })
    fireEvent.pointerMove(grip('left'), { pointerId: 1, clientX: 560, clientY: 300 })
    fireEvent.pointerUp(grip('left'), { pointerId: 1 })
    expect(sizeOf()).toEqual({ w: 420, h: 560 })
    fireEvent.pointerDown(grip('top'), { button: 0, pointerId: 1, clientX: 600, clientY: 200 })
    fireEvent.pointerMove(grip('top'), { pointerId: 1, clientX: 300, clientY: 260 })
    fireEvent.pointerUp(grip('top'), { pointerId: 1 })
    expect(sizeOf()).toEqual({ w: 420, h: 500 })
  })

  it('double-clicking the corner goes back to the first size', () => {
    localStorage.setItem('ovs.agentWindow', JSON.stringify({ w: 600, h: 600 }))
    render(<Layout />)
    fireEvent.click(orb())
    expect(sizeOf()).toEqual({ w: 600, h: 600 })
    fireEvent.doubleClick(grip('corner'))
    expect(sizeOf()).toEqual({ w: 380, h: 560 })
    expect(localStorage.getItem('ovs.agentWindow')).toBeNull()
  })

  it('never smaller than 320 × 360, never bigger than the window (the orb under it included)', () => {
    const view = { w: 1440, h: 900 }
    expect(clampWindowSize({ w: 100, h: 100 }, view)).toEqual({ w: 320, h: 360 })
    expect(clampWindowSize({ w: 5000, h: 5000 }, view)).toEqual({ w: 1440 - 16, h: 900 - 12 - 56 - 16 })
    expect(clampWindowSize({ w: 500, h: 600 }, view)).toEqual({ w: 500, h: 600 })
  })
})

describe('placing it', () => {
  it('stays inside the window, however far it is dragged', () => {
    const view = { w: 1440, h: 900 }
    expect(clampDock({ right: 20, bottom: 20 }, { w: 380, h: 560 }, view)).toEqual({ right: 20, bottom: 20 })
    expect(clampDock({ right: -50, bottom: 2000 }, { w: 380, h: 560 }, view)).toEqual({ right: 8, bottom: 900 - 560 - 8 })
    expect(clampDock({ right: 5000, bottom: -9 }, { w: 56, h: 56 }, view)).toEqual({ right: 1440 - 56 - 8, bottom: 8 })
  })
})

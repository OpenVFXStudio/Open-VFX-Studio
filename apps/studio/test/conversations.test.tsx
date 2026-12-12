// Agent conversations in the studio (spec: 2026-12-08-agent-conversations-design.md): the list comes as an event, a
// switch while the agent works asks first, delete asks first, and the confirm dialog behaves like every dialog.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { deleteConversation, newConversation, openConversation } from '../src/conversations'
import { askConfirm, ConfirmDialog } from '../src/ui/ConfirmDialog'
import { useStudio } from '../src/store'
import { EMPTY_CHAT, NO_CONVERSATIONS } from '../src/chat'

type Call = { method: string; url: string; body: any }
let calls: Call[] = []
let working = false

beforeEach(() => {
  calls = []
  working = false
  vi.stubGlobal('fetch', async (url: string, init?: { method?: string; body?: string }) => {
    const u = String(url)
    const method = init?.method ?? 'GET'
    const body = init?.body ? JSON.parse(init.body) : undefined
    calls.push({ method, url: u, body })
    const ok = (v: unknown) => new Response(JSON.stringify(v), { status: 200 })
    if (u === '/api/chat') return ok({ status: { ...EMPTY_CHAT.status, state: 'ready' }, entries: [{ id: 'e1', role: 'user', text: 'reopened', tool: null, permission: null, at: '' }] })
    const switching = (u === '/api/chat/new' || u === '/api/chat/open' || u.startsWith('/api/chat/conversations/')) && method !== 'GET'
    if (switching && working && !body?.force) return new Response(JSON.stringify({ error: { code: 'AgentWorking', message: 'The agent is working.' } }), { status: 409 })
    return ok({ current: null, conversations: [] })
  })
  useStudio.setState({ lang: 'en', chat: EMPTY_CHAT, conversations: NO_CONVERSATIONS, confirm: null })
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

const posted = (url: string) => calls.filter((c) => c.url === url && c.method !== 'GET')

describe('conversations', () => {
  it('a chat_conversations event replaces the list and a new current reloads the transcript', async () => {
    const list = [{ id: 'c2', title: 'Cut the intro', createdAt: '', updatedAt: '', agent: 'claude', entries: 4 }]
    act(() => useStudio.getState().handleEvent({ type: 'chat_conversations', current: 'c2', conversations: list }))
    expect(useStudio.getState().conversations).toEqual({ current: 'c2', conversations: list })
    await waitFor(() => expect(useStudio.getState().chat.entries[0]?.text).toBe('reopened'))
    // The same current again: no reload.
    const before = calls.filter((c) => c.url === '/api/chat').length
    act(() => useStudio.getState().handleEvent({ type: 'chat_conversations', current: 'c2', conversations: list }))
    expect(calls.filter((c) => c.url === '/api/chat').length).toBe(before)
  })

  it('New conversation while the agent works asks, and Stop and switch sends force', async () => {
    working = true
    render(<ConfirmDialog />)
    const done = newConversation()
    const dlg = await screen.findByRole('dialog')
    expect(dlg.textContent).toContain('The agent is working. Stop it and switch conversations?')
    fireEvent.click(screen.getByRole('button', { name: 'Stop and switch' }))
    await done
    expect(posted('/api/chat/new').map((c) => c.body)).toEqual([{}, { force: true }])
    expect(screen.queryByRole('dialog')).toBeNull()
  })

  it('Cancel sends nothing more', async () => {
    working = true
    render(<ConfirmDialog />)
    const done = openConversation('c1')
    fireEvent.click(await screen.findByRole('button', { name: 'Cancel' }))
    await done
    expect(posted('/api/chat/open')).toHaveLength(1)
  })

  it('with the agent idle it switches without asking', async () => {
    render(<ConfirmDialog />)
    await newConversation()
    expect(screen.queryByRole('dialog')).toBeNull()
    expect(posted('/api/chat/new')).toHaveLength(1)
  })

  it('delete asks first', async () => {
    render(<ConfirmDialog />)
    const no = deleteConversation('c1')
    expect((await screen.findByRole('dialog')).textContent).toContain("Delete this conversation? This can't be undone.")
    fireEvent.click(screen.getByRole('button', { name: 'Cancel' }))
    await no
    expect(calls.filter((c) => c.method === 'DELETE')).toHaveLength(0)
    const yes = deleteConversation('c1')
    fireEvent.click(await screen.findByRole('button', { name: 'Delete' }))
    await yes
    expect(calls.filter((c) => c.method === 'DELETE').map((c) => c.url)).toEqual(['/api/chat/conversations/c1'])
  })

  it('the confirm dialog: Escape is no, and focus goes back', async () => {
    render(
      <>
        <button type="button">before</button>
        <ConfirmDialog />
      </>,
    )
    const before = screen.getByRole('button', { name: 'before' })
    before.focus()
    let answer: boolean | undefined
    act(() => {
      void askConfirm('Sure?', 'Yes').then((a) => (answer = a))
    })
    const dlg = await screen.findByRole('dialog')
    // Focus starts on Cancel: Enter right away never deletes or stops anything.
    await waitFor(() => expect(document.activeElement).toBe(screen.getByRole('button', { name: 'Cancel' })))
    fireEvent.keyDown(dlg, { key: 'Escape' })
    await waitFor(() => expect(answer).toBe(false))
    expect(screen.queryByRole('dialog')).toBeNull()
    expect(document.activeElement).toBe(before)
  })
})

// Opening a project from the welcome screen while the agent there works asks first (spec:
// 2026-12-08-agent-conversations-design.md, goal 5): otherwise the agent's remaining steps would edit the project the
// user opened.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { createProject, perform } from '../src/actions'
import { EMPTY_CHAT } from '../src/chat'
import { useStudio } from '../src/store'
import { ConfirmDialog } from '../src/ui/ConfirmDialog'

let posts: string[] = []

beforeEach(() => {
  posts = []
  vi.stubGlobal('fetch', async (url: string, init?: { method?: string }) => {
    if (init?.method === 'POST') posts.push(String(url))
    // The project stays closed for these tests: only the order of calls matters.
    if (String(url) === '/api/project') return new Response(JSON.stringify({ error: { code: 'NoProject', message: 'no project' } }), { status: 400 })
    return new Response(JSON.stringify({}), { status: 200 })
  })
  useStudio.setState({ lang: 'en', project: null, chat: { ...EMPTY_CHAT, status: { ...EMPTY_CHAT.status, state: 'working' } }, confirm: null, toast: null })
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
  useStudio.setState({ chat: EMPTY_CHAT })
})

describe('opening a project while the welcome agent works', () => {
  it('asks; yes stops the agent, then opens', async () => {
    render(<ConfirmDialog />)
    const done = perform('open', ['C:/work/내 프로젝트'])
    expect((await screen.findByRole('dialog')).textContent).toContain('The agent is working. Stop it and open the project?')
    expect(posts).toEqual([])
    fireEvent.click(screen.getByRole('button', { name: 'Stop and open' }))
    await done
    expect(posts.slice(0, 2)).toEqual(['/api/chat/stop', '/api/project/open'])
  })

  it('no leaves everything as it was', async () => {
    render(<ConfirmDialog />)
    const done = createProject({ dir: 'C:/work/새 프로젝트', name: 'New', fps: 30, width: 1920, height: 1080 })
    fireEvent.click(await screen.findByRole('button', { name: 'Cancel' }))
    expect(await done).toBe(false)
    expect(posts).toEqual([])
    expect(useStudio.getState().toast).toBeNull()
  })

  it('with the agent idle it opens at once', async () => {
    useStudio.setState({ chat: EMPTY_CHAT })
    render(<ConfirmDialog />)
    await perform('open', ['C:/work/내 프로젝트'])
    expect(screen.queryByRole('dialog')).toBeNull()
    await waitFor(() => expect(posts[0]).toBe('/api/project/open'))
  })
})

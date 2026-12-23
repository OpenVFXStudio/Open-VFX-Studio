// Opening a project from the welcome screen while the agent there works asks first (spec:
// 2026-12-08-agent-conversations-design.md, goal 5): otherwise the agent's remaining steps would edit the project the
// user opened.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { closeProject, createProject, perform } from '../src/actions'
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
    return new Response(JSON.stringify(String(url) === '/api/jobs' ? { jobs: [] } : {}), { status: 200 })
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
    expect((await screen.findByRole('dialog')).textContent).toContain('The agent will stop.')
    expect(posts).toEqual([])
    fireEvent.click(screen.getByRole('button', { name: 'Open' }))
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

  it('from an open project: one question names the pose edits, the jobs that stop, and the agent', async () => {
    const job = (id: string, kind: string, state: string) => ({ id, kind, label: id, subject: id, state, progress: 0, etaSec: null, error: null, result: null, log: [] })
    const open = () => useStudio.setState({ project: { id: 'p', assets: {} } as never, controlEdit: { asset: 'm', dirty: true } as never, jobs: [job('Titles', 'chain', 'running'), job('a.mp4', 'vfx-mask', 'running'), job('b.mp4', 'render', 'running'), job('SAM', 'install-model', 'running'), job('c.mp4', 'vfx-mask', 'done')] })
    render(<ConfirmDialog />)
    open()
    const kept = perform('open', ['C:/work/other'])
    expect((await screen.findByRole('dialog')).textContent).toContain('Your pose changes will be lost. Stops halfway: Chain: Titles. The agent will stop.')
    fireEvent.click(screen.getByRole('button', { name: 'Cancel' }))
    expect(await kept).toBe(false)
    expect(posts).toEqual([])
    expect(useStudio.getState().controlEdit).toBeTruthy()
    const made = createProject({ dir: 'C:/work/new', name: 'New', fps: 30, width: 1920, height: 1080 })
    fireEvent.click(await screen.findByRole('button', { name: 'Create' }))
    await made
    expect(posts[0]).toBe('/api/project/create')
    useStudio.setState({ jobs: [], controlEdit: null })
  })

  it('closing stops the agent once that is agreed to, for the core refuses while it works', async () => {
    useStudio.setState({ project: { id: 'p', assets: {} } as never })
    render(<ConfirmDialog />)
    const done = closeProject()
    fireEvent.click(await screen.findByRole('button', { name: 'Close' }))
    expect(await done).toBe(true)
    expect(posts.slice(0, 2)).toEqual(['/api/chat/stop', '/api/project/close'])
  })

  it('a recording that starts or is being saved holds the project, before any question; one that records does not', async () => {
    const rec = (phase: string) => useStudio.setState({ recording: { id: 'r', phase } as never })
    render(<ConfirmDialog />)
    rec('saving')
    expect(await perform('open', ['C:/work/other'])).toBe(false)
    expect(useStudio.getState().toast).toBe('A recording is starting or being saved. Try again in a moment.')
    expect(posts).toEqual([])
    rec('recording')
    useStudio.setState({ chat: EMPTY_CHAT })
    await perform('open', ['C:/work/other'])
    expect(posts[0]).toBe('/api/project/open')
    useStudio.setState({ recording: null })
  })

  it('with the agent idle it opens at once; a mask being made ends in its own project, so nothing is asked', async () => {
    const mask = { id: 'm', kind: 'vfx-mask', label: 'Mask: a.mp4', state: 'running', progress: 0, etaSec: null, error: null, result: null, log: [] }
    useStudio.setState({ chat: EMPTY_CHAT, project: { id: 'p', assets: {} } as never, jobs: [mask] as never })
    render(<ConfirmDialog />)
    await perform('open', ['C:/work/내 프로젝트'])
    expect(screen.queryByRole('dialog')).toBeNull()
    await waitFor(() => expect(posts[0]).toBe('/api/project/open'))
  })
})

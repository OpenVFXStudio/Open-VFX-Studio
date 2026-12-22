// Picking the Claude Code desktop app connects it (spec: 2026-12-08-desktop-app-connect-design.md): the Agent tab asks
// once, then OVS registers itself and installs its skill.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { askConnectAgain, ConnectDesktop } from '../src/panels/ChatPanel'
import { useStudio } from '../src/store'

let state: unknown
let posts: { url: string; body: any }[] = []
let postReply: () => Response

beforeEach(() => {
  posts = []
  state = { mcp: 'missing', skill: 'missing', cli: false }
  postReply = () =>
    new Response(JSON.stringify({ how: 'added to Claude Code\'s user config', state: { mcp: 'ok', skill: 'ok', cli: false } }), { status: 200 })
  vi.stubGlobal('fetch', async (url: string, init?: { method?: string; body?: string }) => {
    if (init?.method === 'POST') {
      posts.push({ url: String(url), body: init.body ? JSON.parse(init.body) : undefined })
      return postReply()
    }
    return new Response(JSON.stringify(state), { status: 200 })
  })
  useStudio.setState({ lang: 'en', agents: [] })
  askConnectAgain()
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

describe('ConnectDesktop', () => {
  it('asks once when OVS is not connected, connects, and says to start a new session', async () => {
    render(<ConnectDesktop />)
    const box = await screen.findByRole('region', { name: 'Connect the Claude Code desktop app' })
    expect(box.textContent).toContain('adds itself to Claude Code')
    fireEvent.click(screen.getByRole('button', { name: 'Connect' }))
    await waitFor(() => expect(posts[0]?.url).toBe('/api/connect/claude'))
    expect(posts[0]!.body).toEqual({ actor: { kind: 'human', name: 'user' } })
    expect(await screen.findByText('Start a new session in the Claude Code desktop app to connect.')).toBeTruthy()
    expect(screen.queryByRole('region', { name: 'Connect the Claude Code desktop app' })).toBeNull()
  })

  it('Not now hides it', async () => {
    render(<ConnectDesktop />)
    await screen.findByRole('region', { name: 'Connect the Claude Code desktop app' })
    fireEvent.click(screen.getByRole('button', { name: 'Not now' }))
    expect(screen.queryByRole('region', { name: 'Connect the Claude Code desktop app' })).toBeNull()
    expect(posts).toEqual([])
  })

  it('Not now lasts until the desktop app is picked again', async () => {
    render(<ConnectDesktop />)
    await screen.findByRole('region', { name: 'Connect the Claude Code desktop app' })
    fireEvent.click(screen.getByRole('button', { name: 'Not now' }))
    cleanup()
    render(<ConnectDesktop />)
    await new Promise((r) => setTimeout(r, 20))
    expect(screen.queryByRole('region', { name: 'Connect the Claude Code desktop app' })).toBeNull()
    cleanup()
    askConnectAgain()
    render(<ConnectDesktop />)
    expect(await screen.findByRole('region', { name: 'Connect the Claude Code desktop app' })).toBeTruthy()
  })

  it('set up but no session attached yet: one line, to start a new session', async () => {
    state = { mcp: 'ok', skill: 'ok', cli: true }
    render(<ConnectDesktop />)
    expect(await screen.findByText('Start a new session in the Claude Code desktop app to connect.')).toBeTruthy()
    expect(screen.queryByRole('button', { name: 'Connect' })).toBeNull()
  })

  it('a session attached: one line, to talk to it there (the line follows the connection)', async () => {
    state = { mcp: 'ok', skill: 'ok', cli: true }
    useStudio.setState({ agents: [{ id: 'a1', client: 'claude-code', connectedAt: '' }] })
    render(<ConnectDesktop />)
    expect(await screen.findByText('Talk to Claude Code in the desktop app. It edits this project from there.')).toBeTruthy()
    act(() => useStudio.setState({ agents: [] }))
    expect(await screen.findByText('Start a new session in the Claude Code desktop app to connect.')).toBeTruthy()
  })

  it('a failure says what failed and the terminal command to try', async () => {
    postReply = () => new Response(JSON.stringify({ error: { code: 'Invalid', message: '~/.claude.json could not be read' } }), { status: 400 })
    render(<ConnectDesktop />)
    await screen.findByRole('region', { name: 'Connect the Claude Code desktop app' })
    fireEvent.click(screen.getByRole('button', { name: 'Connect' }))
    expect(await screen.findByText(/OVS cannot do it this way/)).toBeTruthy()
    fireEvent.click(screen.getByRole('button', { name: 'Details' }))
    expect(screen.getByText(/could not be read/)).toBeTruthy()
    expect(screen.getByText(/ovs connect claude --yes/)).toBeTruthy()
  })
})

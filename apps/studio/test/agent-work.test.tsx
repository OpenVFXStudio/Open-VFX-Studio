// While an agent works the user waits or presses Stop (spec: Open-VFX-Studio-dev specs/2026-12-07-agent-chains-design.md).
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { AgentWorkBar } from '../src/panels/AgentWorkBar'
import { JobsPanel } from '../src/panels/JobsPanel'
import { useStudio, type AgentWork } from '../src/store'
import { Toolbar } from '../src/timeline/Toolbar'
import { buildFixture } from './fixtures'

type Call = { method: string; url: string; body: any }
let calls: Call[] = []
let opsReply: () => Response

const working: AgentWork = { editing: [{ actor: 'claude-code', runId: 'r1', description: 'Cut the intro', sinceSec: 30 }], stopped: null }
const idle: AgentWork = { editing: [], stopped: null }

beforeEach(() => {
  calls = []
  opsReply = () => new Response(JSON.stringify({ rev: 1 }), { status: 200 })
  vi.stubGlobal('fetch', async (url: string, init?: { method?: string; body?: string }) => {
    const u = String(url)
    const method = init?.method ?? 'GET'
    calls.push({ method, url: u, body: init?.body ? JSON.parse(init.body) : null })
    if (u === '/api/ops') return opsReply()
    if (u === '/api/agent-work') return new Response(JSON.stringify(working), { status: 200 })
    return new Response(JSON.stringify({}), { status: 200 })
  })
  const fx = buildFixture()
  useStudio.setState({ project: fx.project, sequences: fx.sequences, currentSequence: fx.seqId, agentWork: idle, toast: null, jobs: [] })
})

afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

describe('agent at work', () => {
  it('the bar comes in the place of the timeline\'s hint, so nothing moves', () => {
    const tv = { view: { startFrame: 0, framesPerPx: 1, scrollY: 0 }, size: { w: 800, h: 300 }, zoomTo: () => undefined }
    const { container } = render(<Toolbar tv={tv as never} tracks={[]} fps={30} onDone={() => undefined} />)
    const bar = screen.getByRole('toolbar')
    const shape = () => [container.children.length, ...[...bar.children].map((c) => c.className)]
    const before = shape()
    expect(bar.textContent).toContain('Drag a clip')
    act(() => useStudio.setState({ agentWork: working }))
    expect(bar.textContent).toContain('Claude Code is editing · Cut the intro')
    expect(bar.textContent).not.toContain('Drag a clip')
    expect(within(bar).getByRole('button', { name: 'Stop' })).toBeTruthy()
    expect(shape()).toEqual(before)
  })

  it('shows the bar and holds the user\'s edits while an agent works', async () => {
    useStudio.setState({ agentWork: working })
    render(<AgentWorkBar />)
    expect(screen.getByText('Claude Code is editing · Cut the intro')).toBeTruthy()
    expect(screen.getByRole('button', { name: 'Stop' })).toBeTruthy()
  })

  it('Stop posts stop and the bar turns to letting agents edit again', async () => {
    useStudio.setState({ agentWork: working })
    render(<AgentWorkBar />)
    fireEvent.click(screen.getByRole('button', { name: 'Stop' }))
    await waitFor(() => expect(calls.some((c) => c.method === 'POST' && c.url === '/api/agent-work/stop')).toBe(true))
    useStudio.getState().handleEvent({ type: 'agent_work', editing: [], stopped: { by: 'user', at: 1, runs: ['r1'] } })
    expect(await screen.findByText('Stopped · agents wait for you')).toBeTruthy()
    fireEvent.click(screen.getByRole('button', { name: 'Allow again' }))
    await waitFor(() => expect(calls.some((c) => c.method === 'POST' && c.url === '/api/agent-work/resume')).toBe(true))
  })

  it('a run open for long says so', () => {
    useStudio.setState({ agentWork: { editing: [{ ...working.editing[0]!, sinceSec: 25 * 60 }], stopped: null } })
    render(<AgentWorkBar />)
    expect(screen.getByText(/open for 25 min/)).toBeTruthy()
  })

  it('the minutes a run has been open keep counting', () => {
    vi.useFakeTimers()
    try {
      useStudio.getState().handleEvent({ type: 'agent_work', editing: [{ ...working.editing[0]!, sinceSec: 5 * 60 }], stopped: null })
      render(<AgentWorkBar />)
      expect(screen.queryByText(/open for/)).toBeNull()
      act(() => {
        vi.advanceTimersByTime(6 * 60 * 1000)
      })
      expect(screen.getByText(/open for 11 min/)).toBeTruthy()
    } finally {
      vi.useRealTimers()
    }
  })

  it('a long description is one line, and its full text is on hover', () => {
    const long = 'Make the intro title bigger, add a lower third with the speaker\x27s name, and fade the music out at the end'
    useStudio.setState({ agentWork: { editing: [{ ...working.editing[0]!, description: long }], stopped: null } })
    render(<AgentWorkBar />)
    const text = screen.getByText(`Claude Code is editing · ${long}`)
    expect(text.getAttribute('title')).toBe(`Claude Code is editing · ${long}`)
    expect(text.className).toContain('agent-bar-text')
  })

  it('shows nothing when no agent works', () => {
    const { container } = render(<AgentWorkBar />)
    expect(container.textContent).toBe('')
  })

  it('says it in Korean', () => {
    useStudio.setState({ agentWork: working, language: 'ko', lang: 'ko' })
    render(<AgentWorkBar />)
    expect(screen.getByText('Claude Code 편집 중 · Cut the intro')).toBeTruthy()
    expect(screen.getByRole('button', { name: '정지' })).toBeTruthy()
    useStudio.setState({ language: 'en', lang: 'en' })
  })
})

describe('chains in Jobs', () => {
  const chain = {
    id: 'c1', kind: 'chain', label: 'Chain: title behind', state: 'running', progress: 0.4, etaSec: null, error: null, log: [],
    result: {
      runId: 'r1', etaSec: 380, guess: true,
      steps: [
        { tool: 'make_mask', state: 'done' },
        { tool: 'subject_on_top', state: 'running', jobId: 'j9' },
        { tool: 'render', state: 'waiting' },
      ],
    },
  }

  it('a chain shows its steps, the running one with its job\'s progress, and a guessed time says about', () => {
    useStudio.setState({
      jobs: [chain, { id: 'j9', kind: 'vfx-mask', label: 'Mask: a.mp4', state: 'running', progress: 0.5, etaSec: 20, error: null, result: null, log: [] }],
    })
    render(<JobsPanel />)
    const row = screen.getAllByTestId('job-row').find((r) => r.textContent?.includes('Chain: title behind'))!
    expect(row.textContent).toContain('about 6 min')
    const steps = screen.getAllByTestId('chain-step')
    expect(steps.map((s) => s.textContent)).toEqual(['Make a mask · Done', 'Put the subject on top · Running · 50%', 'Export the video · Waiting'])
  })
})

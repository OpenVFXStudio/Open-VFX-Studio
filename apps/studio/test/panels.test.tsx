import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { EditsPanel } from '../src/panels/EditsPanel'
import { HistoryPanel } from '../src/panels/HistoryPanel'
import { JobsPanel } from '../src/panels/JobsPanel'
import { useStudio, type StudioComment } from '../src/store'
import { Layout } from '../src/panels/Layout'
import { buildFixture } from './fixtures'

afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

type Post = { url: string; body: any }

function stubApi(reply: (url: string, body: any) => unknown) {
  const posts: Post[] = []
  vi.stubGlobal('fetch', async (url: string, init?: { method?: string; body?: string }) => {
    const u = String(url)
    const ok = (v: unknown) => new Response(JSON.stringify(v), { status: 200 })
    if (init?.method === 'POST') {
      const body = JSON.parse(init.body ?? '{}')
      posts.push({ url: u, body })
      return ok(reply(u, body))
    }
    if (u === '/api/history?summary=1') return ok(useStudio.getState().history)
    if (u === '/api/comments') return ok({ comments: useStudio.getState().comments })
    if (u === '/api/jobs') return ok({ jobs: useStudio.getState().jobs })
    return ok({ agents: [] })
  })
  return posts
}

const human = { kind: 'human' as const, name: 'user' }
const claude = { kind: 'agent' as const, name: 'claude-code' }
const mkComment = (o: Partial<StudioComment>): StudioComment => ({
  id: 'c1', at: 30, region: null, drawing: null, itemIds: [], text: 'tighten this', screenshot: null, author: 'user', status: 'pending', resolution: null, createdAt: '', sequence: 'q1', ...o,
})

describe('HistoryPanel', () => {
  beforeEach(() => {
    const fx = buildFixture()
    useStudio.setState({
      project: fx.project, sequences: fx.sequences, currentSequence: fx.seqId,
      history: {
        runs: [
          { id: 'r1', actor: claude, description: 'Tighten intro', startedAt: '2026-01-01T10:00:00Z', endedAt: '2026-01-01T10:01:00Z' },
          { id: 'r2', actor: claude, description: 'Add captions', startedAt: '2026-01-01T11:00:00Z', endedAt: '2026-01-01T11:01:00Z' },
          { id: 'rs', actor: { kind: 'agent', name: 'ovs-core' }, description: 'Proxy ready', startedAt: '2026-01-01T12:00:00Z', endedAt: null },
        ],
        entries: [
          { id: 'e1', actor: claude, runId: 'r1', description: 'trim', at: '2026-01-01T10:00:30Z', undone: false },
          { id: 'e2', actor: claude, runId: 'r2', description: 'caption', at: '2026-01-01T11:00:30Z', undone: false },
          { id: 'e3', actor: human, runId: null, description: 'Move clip', at: '2026-01-01T09:00:00Z', undone: false },
          { id: 'e4', actor: { kind: 'agent', name: 'ovs-core' }, runId: null, description: 'Proxy ready: a', at: '2026-01-01T12:00:00Z', undone: false },
        ],
      },
    })
  })

  it('while a newly opened project’s history is on its way, History shows its rows’ shape, not the old rows or "no edits"', async () => {
    useStudio.setState({ historyWaiting: true })
    const { container } = render(<HistoryPanel />)
    expect(screen.queryAllByTestId('history-row')).toEqual([])
    expect(container.querySelector('.empty-state')).toBeNull()
    await waitFor(() => expect(container.querySelector('.skel')).not.toBeNull())
    act(() => useStudio.setState({ historyWaiting: false }))
    expect(screen.getAllByTestId('history-row').length).toBe(3)
    expect(container.querySelector('.skel')).toBeNull()
  })

  it('lists runs newest first as "Agent run #n (client): description [Undo]" and hides ovs-core', () => {
    render(<HistoryPanel />)
    const rows = screen.getAllByTestId('history-row')
    expect(rows.map((r) => r.querySelector('.row-text')!.textContent)).toEqual([
      'Agent run #2 (Claude Code): Add captions',
      'Agent run #1 (Claude Code): Tighten intro',
      'You: Move clip',
    ])
    expect(within(rows[0]!).getByRole('button', { name: 'Undo' })).toBeTruthy()
    expect(screen.queryByText(/Proxy ready/)).toBeNull()
  })

  it('a run that changed nothing has no Undo (there is nothing to undo)', () => {
    const h = useStudio.getState().history
    useStudio.setState({ history: { ...h, runs: [...h.runs, { id: 'r0', actor: { kind: 'agent', name: 'claude-code' }, description: 'Look around', startedAt: '2026-01-01T13:00:00Z', endedAt: null }] } })
    render(<HistoryPanel />)
    const row = screen.getAllByTestId('history-row')[0]!
    expect(row.querySelector('.row-text')!.textContent).toBe('Agent run #3 (Claude Code): Look around')
    expect(row.textContent).toContain('0 edits')
    expect(within(row).queryByRole('button', { name: 'Undo' })).toBeNull()
  })

  it('Undo waits while an agent works', () => {
    useStudio.setState({ agentWork: { editing: [{ actor: 'Claude', runId: 'r9', description: 'Cut', sinceSec: 1 }], stopped: null } })
    render(<HistoryPanel />)
    const b = within(screen.getAllByTestId('history-row')[0]!).getByRole('button', { name: 'Undo' }) as HTMLButtonElement
    expect(b.disabled).toBe(true)
    useStudio.setState({ agentWork: { editing: [], stopped: null } })
  })

  it('opens the conflict dialog when undo reports conflicts, and Undo the rest sends force:true', async () => {
    const posts = stubApi((_u, body) => (body.force ? { undone: 1, conflicts: ['clipA'] } : { undone: 0, conflicts: ['clipA'] }))
    render(<HistoryPanel />)
    fireEvent.click(within(screen.getAllByTestId('history-row')[0]!).getByRole('button', { name: 'Undo' }))
    const dlg = await screen.findByRole('dialog')
    expect(posts[0]!.body).toMatchObject({ runId: 'r2', actor: human })
    expect(posts[0]!.body.force).toBeUndefined()
    // By its file's name, not by an id.
    expect(dlg.textContent).toContain('a.mp4')
    expect(dlg.textContent).not.toContain('clipA')
    expect(within(dlg).getByRole('button', { name: 'Cancel' })).toBeTruthy()
    fireEvent.click(within(dlg).getByRole('button', { name: 'Undo rest' }))
    await waitFor(() => expect(posts).toHaveLength(2))
    expect(posts[1]!.body).toMatchObject({ runId: 'r2', force: true })
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull())
  })

  it('the conflict dialog is drawn over the whole window, not inside the side panel, and its list scrolls', async () => {
    stubApi(() => ({ undone: 0, conflicts: ['clipA', 'clipB'] }))
    const { container } = render(<HistoryPanel />)
    const undoButton = within(screen.getAllByTestId('history-row')[0]!).getByRole('button', { name: 'Undo' })
    undoButton.focus()
    fireEvent.click(undoButton)
    const dlg = await screen.findByRole('dialog')
    // The side panel's backdrop-filter would hold a fixed dialog inside it and clip it.
    expect(container.contains(dlg)).toBe(false)
    expect(dlg.closest('.dialog-backdrop')).toBeTruthy()
    const list = dlg.querySelector('.dialog-body.scroll-area')!
    expect([...list.querySelectorAll('li')].map((x) => x.textContent)).toEqual(['a.mp4', '한 글.mp4'])
    expect(within(list as HTMLElement).queryByRole('button')).toBeNull()
    // A question: focus starts on Cancel, Escape answers it, and focus goes back to the row's Undo.
    expect(document.activeElement).toBe(within(dlg).getByRole('button', { name: 'Cancel' }))
    fireEvent.keyDown(dlg, { key: 'Escape' })
    expect(screen.queryByRole('dialog')).toBeNull()
    expect(document.activeElement).toBe(undoButton)
  })

  it('Cancel closes the dialog without a second request; a clean undo opens no dialog', async () => {
    const posts = stubApi((_u, body) => (body.entryId === 'e3' ? { undone: 1, conflicts: [] } : { undone: 0, conflicts: ['clipB'] }))
    render(<HistoryPanel />)
    fireEvent.click(within(screen.getAllByTestId('history-row')[1]!).getByRole('button', { name: 'Undo' }))
    fireEvent.click(within(await screen.findByRole('dialog')).getByRole('button', { name: 'Cancel' }))
    expect(screen.queryByRole('dialog')).toBeNull()
    expect(posts).toHaveLength(1)
    fireEvent.click(within(screen.getAllByTestId('history-row')[2]!).getByRole('button', { name: 'Undo' }))
    await waitFor(() => expect(posts).toHaveLength(2))
    expect(posts[1]!.body).toMatchObject({ entryId: 'e3' })
    expect(screen.queryByRole('dialog')).toBeNull()
  })
})

describe('EditsPanel', () => {
  beforeEach(() => {
    const fx = buildFixture()
    useStudio.setState({
      project: fx.project, sequences: fx.sequences, currentSequence: fx.seqId, playhead: 0, jobs: [],
      comments: [mkComment({ id: 'c1', sequence: fx.seqId, at: 30 }), mkComment({ id: 'c2', sequence: fx.seqId, at: 90, status: 'resolved', resolution: 'Trimmed 2s', text: 'too long' })],
    })
  })

  it('lists comments, seeks on click, shows the agent note on resolved ones', () => {
    render(<EditsPanel />)
    expect(screen.getAllByTestId('edit-row')).toHaveLength(2)
    fireEvent.click(screen.getAllByTestId('edit-row')[1]!)
    expect(useStudio.getState().playhead).toBe(90)
    expect(screen.getByText(/Trimmed 2s/)).toBeTruthy()
  })

  it('says where each comment stands in plain words, under a tab named Comments', () => {
    const seq = useStudio.getState().currentSequence!
    useStudio.setState({ tab: 'edits', comments: [mkComment({ id: 'a', sequence: seq, at: 1 }), mkComment({ id: 'b', sequence: seq, at: 2, status: 'sent' }), mkComment({ id: 'c', sequence: seq, at: 3, status: 'resolved' })] })
    render(<Layout />)
    expect(screen.getByTestId('tab-edits').textContent).toBe('Comments')
    const rows = screen.getAllByTestId('edit-row').map((r) => r.textContent ?? '')
    expect(rows[0]).toContain('Open')
    expect(rows[1]).toContain('With the agent')
    expect(rows[2]).toContain('Done')
  })

  it('has no Send button: it says the agent reads the open comments with your next message, and opens the agent', () => {
    useStudio.setState({ tab: 'edits' })
    render(<EditsPanel />)
    expect(screen.queryByRole('button', { name: 'Send to agent' })).toBeNull()
    const hint = screen.getByTestId('edits-hint')
    expect(hint.textContent).toContain('1 open comment')
    expect(hint.textContent).toContain('your next message')
    fireEvent.click(within(hint).getByRole('button', { name: 'Open agent' }))
    expect(useStudio.getState().agentOpen).toBe(true)
  })

  it('counts sent (not yet resolved) comments as open too, and says when nothing is open', () => {
    const seq = useStudio.getState().currentSequence!
    useStudio.setState({ comments: [mkComment({ id: 'a', sequence: seq, status: 'sent' }), mkComment({ id: 'b', sequence: seq })] })
    const { unmount } = render(<EditsPanel />)
    expect(screen.getByTestId('edits-hint').textContent).toContain('2 open comments')
    unmount()
    useStudio.setState({ comments: [mkComment({ id: 'c', sequence: seq, status: 'resolved' })] })
    render(<EditsPanel />)
    expect(screen.queryByTestId('edits-hint')).toBeNull()
  })
})

describe('JobsPanel', () => {
  it('shows progress, ETA and cancels a running job', async () => {
    const posts = stubApi(() => ({}))
    useStudio.setState({
      jobs: [
        { id: 'j2', kind: 'proxy', label: 'Proxy a.mp4', state: 'done', progress: 1, etaSec: null, error: null, result: null, log: [] },
        { id: 'j1', kind: 'render', label: 'Render youtube', state: 'running', progress: 0.5, etaSec: 42, error: null, result: null, log: [] },
      ],
    })
    render(<JobsPanel />)
    const rows = screen.getAllByTestId('job-row')
    // The copy made for playback is not one of them.
    expect(rows).toHaveLength(1)
    expect(rows[0]!.textContent).toContain('Render youtube')
    expect(rows[0]!.textContent).toContain('50%')
    expect(rows[0]!.textContent).toContain('42s left')
    fireEvent.click(within(rows[0]!).getByRole('button', { name: 'Cancel: Render youtube' }))
    await waitFor(() => expect(posts[0]!.url).toBe('/api/jobs/j1/cancel'))
  })

  it("is only the jobs: no 'This PC' box, and it does not read the PC's usage (the user's call, 2026-12-08)", async () => {
    const asked: string[] = []
    vi.stubGlobal('fetch', async (url: string) => {
      asked.push(String(url))
      return new Response(JSON.stringify({ agents: [] }), { status: 200 })
    })
    useStudio.setState({ jobs: [] })
    render(<JobsPanel />)
    await new Promise((r) => setTimeout(r, 20))
    expect(screen.queryByRole('region', { name: 'This PC' })).toBeNull()
    expect(screen.queryByText('This PC')).toBeNull()
    expect(asked).not.toContain('/api/system/usage')
  })

  it('says each job in the user language from its kind and subject; the core label otherwise', () => {
    stubApi(() => ({}))
    useStudio.setState({
      lang: 'ko',
      jobs: [
        { id: 'j1', kind: 'waveform', label: 'Waveform: a.mp4', subject: 'a.mp4', state: 'running', progress: 0.5, etaSec: null, error: null, result: null, log: [] },
        { id: 'j2', kind: 'install-model', label: 'Install LaMa (0.2 GB)', subject: 'LaMa', state: 'running', progress: 0.3, etaSec: null, error: null, result: null, log: [] },
        { id: 'j3', kind: 'render', label: 'Render Main (youtube) → out.mp4', state: 'running', progress: 0.1, etaSec: null, error: null, result: null, log: [] },
        { id: 'j4', kind: 'install-scene-package', label: 'Install three@latest', subject: 'three@latest', state: 'running', progress: 0, etaSec: null, error: null, result: null, log: [] },
        { id: 'j5', kind: 'install', label: 'Download ffmpeg', subject: 'ffmpeg', state: 'running', progress: 0, etaSec: null, error: null, result: null, log: [] },
        { id: 'j6', kind: 'chain', label: 'Chain: Title behind me', subject: 'Title behind me', state: 'running', progress: 0, etaSec: null, error: null, result: null, log: [] },
        { id: 'j7', kind: 'export-otio', label: 'Export Main → cut.otio', subject: 'cut.otio', state: 'running', progress: 0, etaSec: null, error: null, result: null, log: [] },
        { id: 'j8', kind: 'vfx-find', label: 'Find: logo', subject: 'logo', state: 'running', progress: 0, etaSec: null, error: null, result: null, log: [] },
        { id: 'j9', kind: 'vfx-preview', label: 'Masked preview k1', subject: 'clip.mp4', state: 'running', progress: 0, etaSec: null, error: null, result: null, log: [] },
        { id: 'j10', kind: 'install-addon', label: 'Install add-on hf--o--moody', subject: 'moody', state: 'running', progress: 0, etaSec: null, error: null, result: null, log: [] },
        { id: 'j11', kind: 'install-addon', label: 'Install add-on hf--o--plain', state: 'running', progress: 0, etaSec: null, error: null, result: null, log: [] },
      ],
    })
    render(<JobsPanel />)
    const names = screen.getAllByTestId('job-row').map((r) => r.querySelector('.job-name')!.textContent)
    expect([...names].sort()).toEqual(
      ['Render Main (youtube) → out.mp4', '설치: LaMa', '패키지 설치: three@latest', '다운로드: ffmpeg', '작업 묶음: Title behind me', 'OTIO 내보내기: cut.otio', '찾기: logo', '애드온 설치: moody', '애드온 설치: hf--o--plain'].sort(),
    )
    expect(document.querySelector('.jobs-readying')!.textContent).toBe('재생 준비 중: 파일 2개')
    useStudio.setState({ lang: 'en' })
  })

  it('puts a long name on one line with Cancel (cut, full name on hover) and the progress and time below it', () => {
    stubApi(() => ({}))
    const label = 'Make MiniMax Music 3 work with a very long model name that would not fit'
    useStudio.setState({
      jobs: [{ id: 'j1', kind: 'agent-model', label, state: 'running', progress: 0.56, etaSec: 120, error: null, result: null, log: [] }],
    })
    render(<JobsPanel />)
    const row = screen.getByTestId('job-row')
    const head = row.querySelector('.job-head')!
    const name = head.querySelector('.job-name')!
    expect(name.textContent).toBe(label)
    expect(name.getAttribute('title')).toBe(label)
    expect(within(head as HTMLElement).getByRole('button', { name: `Cancel: ${label}` })).toBeTruthy()
    expect(head.querySelector('progress')).toBeNull()
    expect(row.querySelector('progress')).toBeTruthy()
    expect(row.querySelector('.job-notes')!.textContent).toBe('56% · 2m left')
  })

  it('a finished render says where the video is and, in the desktop app, shows it in its folder', () => {
    stubApi(() => ({}))
    const reveal = vi.fn(async () => undefined)
    ;(window as any).ovsDesktop = { shell: 'electron', pick: async () => [], reveal }
    useStudio.setState({
      jobs: [{ id: 'j1', kind: 'render', label: 'Render Main', state: 'done', progress: 1, etaSec: null, error: null, result: { outFile: 'C:\\out\\My video.mp4' }, log: [] }],
    })
    render(<JobsPanel />)
    const row = screen.getByTestId('job-row')
    expect(row.querySelector('.job-name')!.getAttribute('title')).toBe('C:\\out\\My video.mp4')
    fireEvent.click(within(row).getByRole('button', { name: 'Open folder: Render Main' }))
    expect(reveal).toHaveBeenCalledWith('C:\\out\\My video.mp4')
    delete (window as any).ovsDesktop
  })
})

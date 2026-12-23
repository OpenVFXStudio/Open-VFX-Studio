// The "closed unexpectedly" notice: what a crash left, and one click to resume, keep, undo or dismiss it.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { RecoveryNotice } from '../src/panels/RecoveryNotice'
import { useStudio } from '../src/store'
import { ConfirmDialog } from '../src/ui/ConfirmDialog'

type Call = { method: string; url: string; body: any }
let calls: Call[] = []
let recovery: any

beforeEach(() => {
  calls = []
  recovery = { crashes: [], renders: [], runs: [] }
  vi.stubGlobal('fetch', async (url: string, init?: { method?: string; body?: string }) => {
    const u = String(url)
    const method = init?.method ?? 'GET'
    calls.push({ method, url: u, body: init?.body ? JSON.parse(init.body) : undefined })
    const ok = (v: unknown) => new Response(JSON.stringify(v), { status: 200 })
    if (u === '/api/recovery') return ok(recovery)
    if (u.endsWith('/resume')) return ok({ id: 'j9', kind: 'render' })
    if (u === '/api/undo') return ok({ undone: 2, conflicts: [] })
    return ok({ ok: true })
  })
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
  delete (window as any).ovsDesktop
  useStudio.setState({ tab: 'media' })
})
const posts = () => calls.filter((c) => c.method === 'POST').map((c) => c.url)

const crash = { id: 'c1', kind: 'unclean-exit', message: 'core closed', at: '2026-12-07T10:00:00Z', file: 'C:\\home\\crashes\\c1.json' }
const renderEntry = { jobId: 'old1', sequence: 'q', preset: 'youtube', outFile: 'C:\\out\\My video.mp4', startedAt: '', progress: 0.6 }
const run = { id: 'r1', description: 'Tighten the intro', actor: { kind: 'agent', name: 'claude-code' }, startedAt: '', steps: ['Trim', 'Move'] }

/** The notice, opened: its rows (what to pick up) are under Show more. */
const opened = async () => {
  const n = await screen.findByRole('region', { name: 'Recovery' })
  const more = within(n).queryByRole('button', { name: 'Show more' })
  if (more?.getAttribute('aria-expanded') === 'false') fireEvent.click(more)
  return n
}

describe('RecoveryNotice', () => {
  it('starts open when work stopped, so what to pick up shows at once; with nothing to pick up it is one line', async () => {
    recovery = { crashes: [crash], renders: [renderEntry], runs: [] }
    const v = render(<RecoveryNotice />)
    expect(await screen.findByRole('button', { name: 'Resume' })).toBeTruthy()
    expect(screen.getByRole('button', { name: 'Show less' }).getAttribute('aria-expanded')).toBe('true')
    v.unmount()
    recovery = { crashes: [crash], renders: [], runs: [] }
    render(<RecoveryNotice />)
    const n = await screen.findByRole('region', { name: 'Recovery' })
    expect(n.querySelector('.notice-text')?.textContent).toBe('OVS closed unexpectedly. Your edits are saved.')
    expect(screen.queryByRole('button', { name: 'Show more' })).toBeNull()
  })

  it('shows nothing when a crash left nothing', async () => {
    render(<RecoveryNotice />)
    await waitFor(() => expect(calls.some((c) => c.url === '/api/recovery')).toBe(true))
    expect(screen.queryByRole('region', { name: 'Recovery' })).toBeNull()
  })

  it('says the app closed unexpectedly and the work is saved, and lists what to pick up', async () => {
    recovery = { crashes: [crash], renders: [renderEntry], runs: [run] }
    render(<RecoveryNotice />)
    const n = await opened()
    expect(n.querySelector('.notice-text')?.textContent).toBe('OVS closed unexpectedly. Your edits are saved.')
    expect(n.textContent).toContain('My video.mp4 stopped at 60%')
    expect(n.textContent).toContain('“Tighten the intro” was interrupted after 2 steps')
  })

  it('says which project file was damaged and put back, how far, and lets go of it once read', async () => {
    const kept = 'C:\\p\\sequences\\q1.json.damaged-1'
    recovery = { crashes: [crash], renders: [], runs: [], restored: [{ file: 'C:\\p\\sequences\\q1.json', kept, to: 'lastSave' }, { file: 'C:\\p\\project.json', kept: 'k2', to: 'lastOpened' }] }
    render(<RecoveryNotice />)
    const n = await opened()
    expect(n.querySelector('.notice-text')?.textContent).toBe('A damaged project file was put back.')
    const rows = within(n).getAllByRole('listitem').map((x) => x.textContent)
    expect(rows[0]).toContain('q1.json was damaged')
    expect(rows[0]).toContain('with every edit')
    expect(rows[1]).toContain('project.json was damaged')
    expect(rows[1]).toContain('later edits are lost')
    fireEvent.click(within(n).getByRole('button', { name: 'Dismiss' }))
    await waitFor(() => expect(posts()).toContain('/api/recovery/restored/seen'))
  })

  it('says that a save was cut off when OVS could not finish it', async () => {
    recovery = { crashes: [crash], renders: [], runs: [], restored: [{ file: 'C:\\p\\history\\saving.json', kept: 'k', to: 'asItIs' }] }
    render(<RecoveryNotice />)
    const n = await opened()
    expect(n.querySelector('.notice-text')?.textContent).toBe('A save was cut off.')
    const rows = within(n).getAllByRole('listitem').map((x) => x.textContent)
    expect(rows).toEqual(['Check your last edits: some may be missing.'])
  })

  it('has one main button at most, whatever a crash left', async () => {
    const rec = (id: string) => ({ id, dir: `C:\\rec\\${id}`, startedAt: 1765000000000, sources: ['screen'], bytes: 1 })
    const main = async () => [...(await opened()).querySelectorAll('button.primary')].map((b) => b.textContent)
    for (const [left, buttons] of [
      [{ renders: [renderEntry], recordings: [rec('a'), rec('b')] }, ['Resume']],
      [{ renders: [renderEntry, { ...renderEntry, jobId: 'old2' }], recordings: [rec('a')] }, ['Resume all']],
      [{ renders: [], recordings: [rec('a')] }, ['Add']],
      [{ renders: [], recordings: [rec('a'), rec('b')] }, []],
    ] as const) {
      recovery = { crashes: [crash], runs: [run], ...left }
      const v = render(<RecoveryNotice />)
      expect(await main()).toEqual(buttons)
      v.unmount()
    }
  })

  it('a whole queue goes on in its order with one press', async () => {
    recovery = { crashes: [], renders: [renderEntry, { ...renderEntry, jobId: 'old2', outFile: 'b.gif', progress: 0 }], runs: [] }
    render(<RecoveryNotice />)
    const n = await opened()
    expect(n.textContent).toContain('Export of b.gif had not started.')
    fireEvent.click(await screen.findByRole('button', { name: 'Resume all' }))
    await waitFor(() => expect(posts()).toEqual(['/api/recovery/renders/old1/resume', '/api/recovery/renders/old2/resume']))
    await waitFor(() => expect(screen.queryByRole('region', { name: 'Recovery' })).toBeNull())
  })

  it('resumes a render and shows Jobs', async () => {
    recovery = { crashes: [], renders: [renderEntry], runs: [] }
    render(<RecoveryNotice />)
    await opened()
    fireEvent.click(await screen.findByRole('button', { name: 'Resume' }))
    await waitFor(() => expect(posts()).toContain('/api/recovery/renders/old1/resume'))
    await waitFor(() => expect(useStudio.getState().tab).toBe('jobs'))
  })

  it('keeps or undoes an interrupted agent run', async () => {
    recovery = { crashes: [], renders: [], runs: [run, { ...run, id: 'r2', description: 'Add captions' }] }
    render(<RecoveryNotice />)
    const n = await opened()
    const rows = within(n).getAllByRole('listitem')
    fireEvent.click(within(rows[0]!).getByRole('button', { name: 'Keep' }))
    await waitFor(() => expect(posts()).toContain('/api/runs/r1/end'))
    fireEvent.click(within(rows[1]!).getByRole('button', { name: 'Undo' }))
    await waitFor(() => expect(calls.find((c) => c.url === '/api/undo')?.body).toMatchObject({ runId: 'r2' }))
  })

  it('a run interrupted before it changed anything says so, and only offers to dismiss it', async () => {
    recovery = { crashes: [], renders: [], runs: [{ ...run, steps: [] }] }
    render(<RecoveryNotice />)
    const n = await opened()
    expect(n.textContent).toContain('“Tighten the intro” was interrupted before it changed anything')
    expect(n.textContent).not.toContain('0 steps')
    expect(within(n).queryByRole('button', { name: 'Keep' })).toBeNull()
    expect(within(n).queryByRole('button', { name: 'Undo' })).toBeNull()
    fireEvent.click(within(within(n).getByRole('listitem')).getByRole('button', { name: 'Dismiss' }))
    await waitFor(() => expect(posts()).toContain('/api/runs/r1/end'))
  })

  it('an undo blocked by later edits keeps the run listed and says where to finish it', async () => {
    recovery = { crashes: [], renders: [], runs: [run] }
    vi.stubGlobal('fetch', async (url: string, init?: { method?: string; body?: string }) => {
      calls.push({ method: init?.method ?? 'GET', url: String(url), body: init?.body ? JSON.parse(init.body) : undefined })
      const body = String(url) === '/api/recovery' ? recovery : String(url) === '/api/undo' ? { undone: 0, conflicts: ['clipA'] } : { ok: true }
      return new Response(JSON.stringify(body), { status: 200 })
    })
    render(<RecoveryNotice />)
    await opened()
    fireEvent.click(await screen.findByRole('button', { name: 'Undo' }))
    await waitFor(() => expect(useStudio.getState().toast).toContain('History'))
    expect(posts()).not.toContain('/api/runs/r1/end')
    expect(screen.getByRole('button', { name: 'Undo' })).toBeTruthy()
    useStudio.getState().dismissToast()
  })

  it('shows the crash report in its folder (desktop) and Dismiss marks reports seen and hides the notice', async () => {
    const reveal = vi.fn(async () => undefined)
    ;(window as any).ovsDesktop = { shell: 'electron', pick: async () => [], reveal }
    recovery = { crashes: [crash], renders: [], runs: [] }
    render(<RecoveryNotice />)
    fireEvent.click(await screen.findByRole('button', { name: 'Crash report' }))
    expect(reveal).toHaveBeenCalledWith('C:\\home\\crashes\\c1.json')
    fireEvent.click(screen.getByRole('button', { name: 'Dismiss' }))
    await waitFor(() => expect(posts()).toContain('/api/crashes/c1/seen'))
    expect(screen.queryByRole('region', { name: 'Recovery' })).toBeNull()
  })
})

describe('RecoveryNotice: interrupted recordings', () => {
  const startedAt = new Date(2026, 11, 9, 14, 30).getTime()
  const rec = { id: '2026-12-09_14-30-00', dir: 'media/recordings/2026-12-09_14-30-00', startedAt, sources: ['screen', 'mic'], bytes: 1000 }
  const when = new Date(startedAt).toLocaleString('en', { dateStyle: 'medium', timeStyle: 'short' })

  it('lists each one with when it started', async () => {
    recovery = { crashes: [], renders: [], runs: [], recordings: [rec] }
    render(<RecoveryNotice />)
    const n = await opened()
    expect(n.textContent).toContain(`A recording from ${when} was not finished.`)
  })

  it('Put it on the timeline places it', async () => {
    recovery = { crashes: [], renders: [], runs: [], recordings: [rec] }
    render(<RecoveryNotice />)
    await opened()
    fireEvent.click(await screen.findByRole('button', { name: 'Add' }))
    await waitFor(() => expect(posts()).toContain('/api/recovery/recordings/2026-12-09_14-30-00/place'))
    await waitFor(() => expect(screen.queryByRole('region', { name: 'Recovery' })).toBeNull())
  })

  it('Put it on the timeline places it on the sequence the studio shows', async () => {
    recovery = { crashes: [], renders: [], runs: [], recordings: [rec] }
    const before = useStudio.getState().currentSequence
    useStudio.setState({ currentSequence: 'seq 2' })
    try {
      render(<RecoveryNotice />)
      await opened()
      fireEvent.click(await screen.findByRole('button', { name: 'Add' }))
      await waitFor(() => expect(calls.find((c) => c.url.endsWith('/place'))?.body).toEqual({ sequence: 'seq 2' }))
    } finally {
      useStudio.setState({ currentSequence: before })
    }
  })

  it('Delete it asks first, with focus on Cancel', async () => {
    recovery = { crashes: [], renders: [], runs: [], recordings: [rec] }
    render(
      <>
        <RecoveryNotice />
        <ConfirmDialog />
      </>,
    )
    await opened()
    fireEvent.click(await screen.findByRole('button', { name: 'Delete' }))
    const ask = await screen.findByRole('dialog')
    expect(ask.textContent).toContain('Delete this recording? This cannot be undone.')
    expect(document.activeElement?.textContent).toBe('Cancel')
    fireEvent.click(within(ask).getByRole('button', { name: 'Cancel' }))
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull())
    expect(posts()).not.toContain('/api/recovery/recordings/2026-12-09_14-30-00/delete')
    fireEvent.click(screen.getByRole('button', { name: 'Delete' }))
    fireEvent.click(within(await screen.findByRole('dialog')).getByRole('button', { name: 'Delete' }))
    await waitFor(() => expect(posts()).toContain('/api/recovery/recordings/2026-12-09_14-30-00/delete'))
  })

  it('offers a recording that just failed at once, without reopening the project (the recorder window crashed)', async () => {
    render(<RecoveryNotice />)
    await waitFor(() => expect(calls.filter((c) => c.url === '/api/recovery').length).toBe(1))
    expect(screen.queryByRole('region', { name: 'Recovery' })).toBeNull()
    recovery = { crashes: [], renders: [], runs: [], recordings: [rec] }
    const view = { id: 'r1', phase: 'failed', error: { code: 'RecorderCrashed', message: 'The recording window stopped.' } }
    act(() => useStudio.setState({ recording: view as never }))
    const n = await opened()
    expect(n.textContent).toContain(`A recording from ${when} was not finished.`)
    // The same failed view again (another event) does not read it again.
    act(() => useStudio.setState({ recording: { ...view } as never }))
    expect(calls.filter((c) => c.url === '/api/recovery').length).toBe(2)
    act(() => useStudio.setState({ recording: null }))
  })
})

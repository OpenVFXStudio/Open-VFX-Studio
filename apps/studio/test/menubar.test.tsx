// The title bar: logo, File / Help dropdowns, the project name and Export.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { ProjectBar, Toast } from '../src/panels/Layout'
import { ConfirmDialog } from '../src/ui/ConfirmDialog'
import { buildMenus } from '../src/panels/MenuBar'
import { clearShown, useSource } from '../src/source/shown'
import { COMMANDS, shortcutOf } from '../src/timeline/commands'
import { MESSAGES } from '../src/i18n/prefs'
import { Timeline } from '../src/timeline/Timeline'
import { useStudio } from '../src/store'
import { buildFixture } from './fixtures'

type Call = { method: string; url: string; body: any }
let calls: Call[] = []
const posts = (url: string) => calls.filter((c) => c.method === 'POST' && c.url === url)
/** The core refuses Close project with this (409), when set. */
let closeRefusal: { code: string; message: string } | null = null
/** The core has no project open (after a Close project it accepted). */
let closed = false

beforeEach(() => {
  calls = []
  closeRefusal = null
  closed = false
  vi.stubGlobal('fetch', async (url: string, init?: { method?: string; body?: string }) => {
    const u = String(url)
    const method = init?.method ?? 'GET'
    calls.push({ method, url: u, body: init?.body ? JSON.parse(init.body) : undefined })
    const ok = (v: unknown) => new Response(JSON.stringify(v), { status: 200 })
    if (u === '/api/project/close') {
      if (closeRefusal) return new Response(JSON.stringify({ error: closeRefusal }), { status: 409 })
      closed = true
      return ok({ closed: true })
    }
    if (u === '/api/project' && closed) return new Response(JSON.stringify({ error: { code: 'NoProject', message: 'no project is open' } }), { status: 400 })
    if (u === '/api/recent') return ok({ projects: [{ dir: 'C:/work/Trailer', name: 'Trailer', openedAt: '', exists: true }] })
    if (u === '/api/history?summary=1') return ok({ entries: [{ id: 'h1', actor: { kind: 'human', name: 'user' }, runId: null, description: 'Move', at: '', undone: false }], runs: [] })
    if (u === '/api/jobs') return ok({ jobs: [] })
    if (u === '/api/undo') return ok({ undone: 1, conflicts: [] })
    return ok({})
  })
  ;(window as any).ovsDesktop = { shell: 'electron', pick: vi.fn(async () => []) }
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
  delete (window as any).ovsDesktop
  useStudio.setState({ project: null, dir: null, sequences: new Map(), currentSequence: null, selection: [], tab: 'media' })
})

function withProject() {
  const fx = buildFixture()
  useStudio.setState({ project: fx.project, dir: 'C:/work/Fx', sequences: fx.sequences, currentSequence: fx.seqId, selection: [], playhead: 150 })
  return fx
}
const openMenu = (name: string) => fireEvent.click(screen.getByRole('menuitem', { name }))
const item = (name: RegExp | string) => screen.getByRole('menuitem', { name })

describe('title bar', () => {
  it('shows the logo, the menus, the project name with its folder as a tooltip, and Export', () => {
    withProject()
    render(<ProjectBar />)
    const bar = screen.getByTestId('project-bar')
    expect(bar.querySelector('.app-mark')).toBeTruthy()
    // The name stands beside the logo only until a project is open.
    expect(within(bar).queryByText('Open VFX Studio')).toBeNull()
    expect(within(bar).getAllByRole('menuitem').map((m) => m.textContent)).toEqual(['File', 'Edit', 'Clip', 'Playback', 'View', 'Help'])
    expect(within(bar).getByTitle('C:/work/Fx').textContent).toBe('Fx')
    expect(within(bar).getByRole('button', { name: 'Export' })).toBeTruthy()
  })

  it('File opens a dropdown with the project actions and recent projects; Escape closes it', async () => {
    withProject()
    render(<ProjectBar />)
    openMenu('File')
    const menu = screen.getByRole('menu')
    expect(within(menu).getByRole('menuitem', { name: /New project/ }).textContent).toContain('Ctrl+N')
    expect(await within(menu).findByRole('menuitem', { name: /Trailer/ })).toBeTruthy()
    // Export… is here too, with its key: a menu holds everything one can do.
    expect(within(menu).getByRole('menuitem', { name: /Export/ }).textContent).toContain('Ctrl+E')
    fireEvent.keyDown(menu, { key: 'Escape' })
    expect(screen.queryByRole('menu')).toBeNull()
  })

  it('a menu item runs its action and closes the menu', async () => {
    withProject()
    render(<ProjectBar />)
    openMenu('File')
    fireEvent.click(item(/Import media/))
    await waitFor(() => expect((window as any).ovsDesktop.pick).toHaveBeenCalledWith({ kind: 'importMedia', lang: 'en' }))
    expect(screen.queryByRole('menu')).toBeNull()
  })

  it('without a project, only New, Open and recent projects are available', () => {
    render(<ProjectBar />)
    expect(screen.queryByRole('button', { name: 'Export' })).toBeNull()
    openMenu('File')
    expect(item(/New project/).getAttribute('aria-disabled')).toBe('false')
    expect(item(/Import media/).getAttribute('aria-disabled')).toBe('true')
    fireEvent.click(item(/Import media/))
    expect((window as any).ovsDesktop.pick).not.toHaveBeenCalled()
  })

  it('Ctrl+Z undoes the last edit from anywhere (also where no timeline shows)', async () => {
    withProject()
    render(<ProjectBar />)
    fireEvent.keyDown(window, { key: 'z', ctrlKey: true })
    await waitFor(() => expect(posts('/api/undo')).toHaveLength(1))
  })

  it('moving to another menu while one is open opens that one', () => {
    withProject()
    render(<ProjectBar />)
    openMenu('File')
    fireEvent.mouseEnter(screen.getByRole('menuitem', { name: 'Help' }))
    expect(within(screen.getByRole('menu')).getByRole('menuitem', { name: /Keyboard shortcuts/ })).toBeTruthy()
  })

  it('an open menu keeps the entry the arrows reached while the project changes under it', () => {
    const fx = withProject()
    const id = [...fx.sequences.values()][0]!.tracks.flatMap((t) => t.items)[0]!.id
    useStudio.setState({ selection: [id], clipboard: null, agentWork: { editing: [], stopped: null } })
    render(<ProjectBar />)
    openMenu('Edit')
    const first = document.activeElement
    for (let i = 0; i < 3; i++) fireEvent.keyDown(screen.getByRole('menu'), { key: 'ArrowDown' })
    const reached = document.activeElement
    expect(reached).not.toBe(first)
    act(() => useStudio.setState({ jobs: [] }))
    act(() => useStudio.getState().showToast('x'))
    expect(document.activeElement).toBe(reached)
  })

  it('Ctrl+I imports, Ctrl+E renders, from anywhere but a text field', async () => {
    withProject()
    render(<ProjectBar />)
    fireEvent.keyDown(window, { key: 'i', ctrlKey: true })
    await waitFor(() => expect((window as any).ovsDesktop.pick).toHaveBeenCalledWith({ kind: 'importMedia', lang: 'en' }))
    // Ctrl+E opens the Export video dialog (size, quality, where), which picks the file itself.
    fireEvent.keyDown(window, { key: 'e', ctrlKey: true })
    await waitFor(() => expect(useStudio.getState().renderOpen).toBe(true))
    useStudio.setState({ renderOpen: false })
    const input = document.createElement('input')
    document.body.appendChild(input)
    ;(window as any).ovsDesktop.pick.mockClear()
    fireEvent.keyDown(input, { key: 'i', ctrlKey: true })
    expect((window as any).ovsDesktop.pick).not.toHaveBeenCalled()
    input.remove()
  })

  it('Ctrl+Z in the timeline undoes once (the timeline handles it; the app-wide shortcut stays out)', async () => {
    withProject()
    HTMLCanvasElement.prototype.getContext = (() => null) as never
    render(
      <>
        <ProjectBar />
        <Timeline />
      </>,
    )
    fireEvent.keyDown(screen.getByTestId('timeline'), { key: 'z', ctrlKey: true })
    await waitFor(() => expect(posts('/api/undo')).toHaveLength(1))
    await new Promise((r) => setTimeout(r, 50))
    expect(posts('/api/undo')).toHaveLength(1)
  })

  it('Help > Keyboard shortcuts lists them', () => {
    withProject()
    render(<ProjectBar />)
    openMenu('Help')
    fireEvent.click(item(/Keyboard shortcuts/))
    const d = screen.getByRole('dialog', { name: 'Keyboard shortcuts' })
    expect(d.textContent).toContain('Split at playhead')
    expect(d.textContent).toContain('Space')
    expect(d.textContent).toContain('Open or close the agent')
    expect(d.textContent).toContain('Ctrl+J')
  })
})

describe('File › Close project', () => {
  afterEach(() => useStudio.setState({ toast: null, jobs: [] }))

  it('sits after the recent projects with Ctrl+W, enabled only with a project open', async () => {
    withProject()
    render(<ProjectBar />)
    openMenu('File')
    const menu = screen.getByRole('menu')
    await within(menu).findByRole('menuitem', { name: /Trailer/ })
    const labels = within(menu)
      .getAllByRole('menuitem')
      .map((m) => m.textContent ?? '')
    // A line between, or Save a copy reads as one more recent project.
    expect(item(/Trailer/).nextElementSibling?.getAttribute('role')).toBe('separator')
    const at = labels.findIndex((l) => l.startsWith('Close project'))
    expect(labels[at]).toContain('Ctrl+W')
    expect(at).toBeGreaterThan(labels.findIndex((l) => l.startsWith('Trailer')))
    expect(at).toBeLessThan(labels.findIndex((l) => l.startsWith('Import media')))
    expect(item(/Close project/).getAttribute('aria-disabled')).toBe('false')
  })

  it('without a project it is there but does nothing', () => {
    render(<ProjectBar />)
    openMenu('File')
    expect(item(/Close project/).getAttribute('aria-disabled')).toBe('true')
    fireEvent.click(item(/Close project/))
    expect(posts('/api/project/close')).toHaveLength(0)
  })

  it('closes the project: the welcome screen shows (no project, no name in the title bar)', async () => {
    withProject()
    render(<ProjectBar />)
    openMenu('File')
    fireEvent.click(item(/Close project/))
    await waitFor(() => expect(posts('/api/project/close')).toHaveLength(1))
    await waitFor(() => expect(useStudio.getState().project).toBeNull())
    expect(useStudio.getState().dir).toBeNull()
    expect(screen.queryByTitle('C:/work/Fx')).toBeNull()
  })

  it('Ctrl+W closes it from anywhere but a text field', async () => {
    withProject()
    render(<ProjectBar />)
    const input = document.createElement('input')
    document.body.appendChild(input)
    fireEvent.keyDown(input, { key: 'w', ctrlKey: true })
    expect(posts('/api/project/close')).toHaveLength(0)
    input.remove()
    fireEvent.keyDown(window, { key: 'w', ctrlKey: true })
    await waitFor(() => expect(posts('/api/project/close')).toHaveLength(1))
  })

  it('a refusal says which of the project’s jobs still run, in a toast; the project stays open', async () => {
    withProject()
    const job = { id: 'j1', kind: 'render', label: 'Render Main (youtube) → Fx.mp4', subject: 'Fx.mp4', state: 'running', progress: 0.4, etaSec: 30, error: null, result: null, log: [] }
    const install = { ...job, id: 'j2', kind: 'install-model', label: 'Install FLUX.2', subject: 'FLUX.2' }
    useStudio.setState({ jobs: [job, install] })
    closeRefusal = { code: 'JobsRunning', message: "This project's jobs are still running: Render Main (youtube) → Fx.mp4." }
    render(<ProjectBar />)
    openMenu('File')
    fireEvent.click(item(/Close project/))
    await waitFor(() => expect(useStudio.getState().toast).toContain('Export Fx.mp4'))
    expect(useStudio.getState().toast).not.toContain('FLUX.2')
    expect(useStudio.getState().project).not.toBeNull()
  })

  it('asks first when the control editor has changes not kept; No keeps the project open', async () => {
    withProject()
    useStudio.setState({ controlEdit: { asset: 'm1', model: 'sdxl', key: 'g1', dirty: true } as never })
    render(
      <>
        <ProjectBar />
        <ConfirmDialog />
      </>,
    )
    openMenu('File')
    fireEvent.click(item(/Close project/))
    expect((await screen.findByRole('dialog')).textContent).toContain('Your pose changes will be lost.')
    fireEvent.click(screen.getByRole('button', { name: 'Cancel' }))
    await new Promise((r) => setTimeout(r, 20))
    expect(posts('/api/project/close')).toHaveLength(0)
    openMenu('File')
    fireEvent.click(item(/Close project/))
    fireEvent.click(await screen.findByRole('button', { name: 'Close' }))
    await waitFor(() => expect(posts('/api/project/close')).toHaveLength(1))
    useStudio.setState({ controlEdit: null })
  })

  it('Ctrl+W does nothing while a modal dialog is open', async () => {
    withProject()
    render(<ProjectBar />)
    const dialog = document.createElement('div')
    dialog.setAttribute('role', 'dialog')
    dialog.setAttribute('aria-modal', 'true')
    document.body.appendChild(dialog)
    fireEvent.keyDown(window, { key: 'w', ctrlKey: true })
    await new Promise((r) => setTimeout(r, 20))
    expect(posts('/api/project/close')).toHaveLength(0)
    dialog.remove()
  })

  it("a recording waiting for its project: the toast's Open opens that project", async () => {
    useStudio.getState().showToast('Recording kept', { open: { dir: 'C:/work/Intro' } })
    render(<Toast />)
    fireEvent.click(screen.getByRole('button', { name: 'Open' }))
    await waitFor(() => expect(posts('/api/project/open')).toHaveLength(1))
    expect(posts('/api/project/open')[0]!.body).toEqual({ dir: 'C:/work/Intro' })
  })

  it('the shortcuts list has it', () => {
    withProject()
    render(<ProjectBar />)
    openMenu('Help')
    fireEvent.click(item(/Keyboard shortcuts/))
    const d = screen.getByRole('dialog', { name: 'Keyboard shortcuts' })
    expect(d.textContent).toContain('Close project')
    expect(d.textContent).toContain('Ctrl+W')
  })
})

it('an open menu keeps the focus where the arrows put it while the project changes', () => {
  withProject()
  render(<ProjectBar />)
  openMenu('File')
  const menu = screen.getByRole('menu')
  const first = document.activeElement
  expect(menu.contains(first)).toBe(true)
  fireEvent.keyDown(menu, { key: 'ArrowDown' })
  const second = document.activeElement
  expect(second).not.toBe(first)
  // An agent works on, a job reports: the bar draws again.
  act(() => useStudio.setState({ selection: ['clipB'] }))
  act(() => useStudio.setState({ selection: [] }))
  expect(document.activeElement).toBe(second)
})

describe('the window has no full screen of its own; the picture has (View, F)', () => {
  afterEach(() => void delete (document as any).fullscreenEnabled)

  it('File has no Full screen item, and F11 is nobody’s', () => {
    ;(document as any).fullscreenEnabled = true
    render(<ProjectBar />)
    openMenu('File')
    expect(screen.queryByRole('menuitemcheckbox')).toBeNull()
    expect(screen.queryByRole('menuitem', { name: /Full screen/ })).toBeNull()
    fireEvent.keyDown(screen.getByRole('menu'), { key: 'Escape' })
    openMenu('Help')
    fireEvent.click(item(/Keyboard shortcuts/))
    const d = screen.getByRole('dialog', { name: 'Keyboard shortcuts' })
    expect(d.textContent).not.toContain('F11')
  })

  it('the panels under the timeline and the usual transition are in the menus with their keys', () => {
    withProject()
    render(<ProjectBar />)
    openMenu('View')
    const tick = (name: RegExp) => screen.getByRole('menuitemcheckbox', { name })
    expect(tick(/Keyframe graph/).textContent).toBe('Keyframe graphG')
    expect(tick(/Mixer/).textContent).toBe('MixerShift+M')
    fireEvent.keyDown(screen.getByRole('menu'), { key: 'Escape' })
    openMenu('Clip')
    expect(item(/transition/).textContent).toMatch(/Ctrl\+T$/)
  })

  it('every command is in a menu with its key; only what has no place in one is not', () => {
    withProject()
    // The keys of the panel that has them, the agent's own button, the wheel, and what records without the app's recorder.
    const without = ['back', 'shuttle', 'frames', 'tenFrames', 'agent', 'wheelZoom', 'record', 'recordVoice']
    const shownNow = () => buildMenus(useStudio.getState(), []).flatMap((m) => m.entries).flatMap((e) => (e === 'separator' || 'heading' in e ? [] : [`${e.label.replace('…', '')} ${e.shortcut ?? ''}`]))
    // With a file in the viewer, its commands stand where those with the same keys do.
    const shown = shownNow()
    useSource.setState({ asset: 'a' })
    shown.push(...shownNow())
    clearShown()
    const missing = COMMANDS.filter((c) => !without.includes(c.id) && !shown.some((s) => s === `${c.title(MESSAGES.en).replace('…', '')} ${shortcutOf(c.id) ?? ''}` || (shortcutOf(c.id) && s.endsWith(` ${shortcutOf(c.id)}`))))
    expect(missing.map((c) => c.id)).toEqual([])
  })

  it('a voice is recorded from the Playback menu, with the app’s recorder', () => {
    withProject()
    const has = () => buildMenus(useStudio.getState(), []).some((m) => m.name === 'Playback' && m.entries.some((e) => e !== 'separator' && 'label' in e && e.shortcut === 'Shift+R'))
    expect(has()).toBe(false)
    ;(window as any).ovsDesktop.recorder = {}
    useStudio.setState({ recorderAvailable: true })
    expect(has()).toBe(true)
    useStudio.setState({ recorderAvailable: false })
  })

  it('no menu is longer than the smallest window is high', () => {
    withProject()
    for (const m of buildMenus(useStudio.getState(), Array.from({ length: 9 }, (_, i) => ({ dir: `C:/p${i}`, name: `p${i}`, exists: true }))))
      expect(m.entries.reduce((h, e) => h + (e === 'separator' ? 9 : 28), 8 + 38), m.name).toBeLessThan(640)
  })

  it('Play or pause in the Playback menu plays, and pauses again', async () => {
    withProject()
    const played: string[] = []
    render(
      <>
        <ProjectBar />
        <div data-testid="preview" onKeyDown={(e) => played.push(e.key)} />
      </>,
    )
    openMenu('Playback')
    fireEvent.click(item(/^Play \/ pause/))
    expect(played).toEqual([' '])
  })

  it('the list of shortcuts is searched by what a key does or by the key itself', () => {
    withProject()
    render(<ProjectBar />)
    openMenu('Help')
    fireEvent.click(item(/Keyboard shortcuts/))
    const d = screen.getByRole('dialog', { name: 'Keyboard shortcuts' })
    const box = within(d).getByRole('searchbox', { name: 'Search shortcuts' })
    const rows = () => [...d.querySelectorAll('dt')].map((t) => t.textContent)
    fireEvent.change(box, { target: { value: 'full screen' } })
    expect(rows()).toEqual(['Full screen'])
    fireEvent.change(box, { target: { value: 'ctrl z' } })
    expect(rows()).toContain('Undo')
    fireEvent.change(box, { target: { value: 'zzzz' } })
    expect(within(d).getByText('Nothing matches.')).toBeTruthy()
  })
})

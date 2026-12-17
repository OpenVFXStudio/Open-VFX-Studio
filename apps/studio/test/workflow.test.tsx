// First-run workflow: welcome screen, system pickers (desktop), the Media tab and putting media on the timeline.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, createEvent, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { Layout } from '../src/panels/Layout'
import { useStudio } from '../src/store'
import { buildFixture } from './fixtures'
import { RULER_H, TRACK_H } from '../src/timeline/hitTest'

type Call = { method: string; url: string; body: any }
let calls: Call[] = []
let recent: unknown[] = []
let served: ReturnType<typeof buildFixture> | null = null

function stubFetch() {
  calls = []
  vi.stubGlobal('fetch', async (url: string, init?: { method?: string; body?: string }) => {
    const u = String(url)
    const method = init?.method ?? 'GET'
    const body = init?.body ? JSON.parse(init.body) : undefined
    calls.push({ method, url: u, body })
    const ok = (v: unknown) => new Response(JSON.stringify(v), { status: 200 })
    if (u === '/api/recent') return ok({ projects: recent })
    if (method === 'POST' && u === '/api/ops') return ok({ rev: 99 })
    if (method === 'POST' && u === '/api/render') return ok({ jobId: 'j1' })
    if (method === 'POST') return ok({})
    if (u === '/api/history?summary=1') return ok({ entries: [], runs: [] })
    if (u === '/api/comments') return ok({ comments: [] })
    if (u === '/api/jobs') return ok({ jobs: [] })
    if (u === '/api/project' && served) return ok({ dir: 'C:/work/Fx', project: served.project, rev: 0 })
    if (u.startsWith('/api/sequence/') && served) return ok({ ...served.sequences.get(served.seqId), rev: 0 })
    if (u === '/api/project') return new Response(JSON.stringify({ code: 'NoProject', message: 'No project is open' }), { status: 409 })
    return ok({ agents: [] })
  })
}
const posts = (url: string) => calls.filter((c) => c.method === 'POST' && c.url === url)

async function withProject(fx = buildFixture()) {
  served = fx
  await useStudio.getState().load()
  useStudio.setState({ tab: 'edits' })
  calls = []
  return fx
}

beforeEach(() => {
  HTMLCanvasElement.prototype.getContext = (() => null) as never
  stubFetch()
  recent = []
  served = null
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
  delete (window as any).ovsDesktop
  useStudio.setState({ project: null, dir: null, sequences: new Map(), currentSequence: null })
})

describe('glass lens', () => {
  it('puts one refraction filter in the page for the floating glass to bend what is behind it', () => {
    render(<Layout />)
    const lens = document.querySelectorAll('filter#lg-lens')
    expect(lens.length).toBe(1)
    expect(lens[0]!.querySelector('feDisplacementMap')).toBeTruthy()
    expect(lens[0]!.closest('svg')!.getAttribute('aria-hidden')).toBe('true')
  })
})

describe('side panel tabs', () => {
  it('a glass highlight sits under the chosen tab and slides to the next one', async () => {
    // jsdom has no layout: each tab says where it is from its index (80 px wide, side by side).
    const left = Object.getOwnPropertyDescriptor(HTMLElement.prototype, 'offsetLeft')
    const width = Object.getOwnPropertyDescriptor(HTMLElement.prototype, 'offsetWidth')
    const index = (el: HTMLElement) => (el.getAttribute('role') === 'tab' ? [...el.parentElement!.querySelectorAll('[role=tab]')].indexOf(el) : 0)
    Object.defineProperty(HTMLElement.prototype, 'offsetLeft', { configurable: true, get() { return index(this) * 80 + 4 } })
    Object.defineProperty(HTMLElement.prototype, 'offsetWidth', { configurable: true, get() { return 80 } })
    try {
      await withProject()
      render(<Layout />)
      const thumb = screen.getByRole('tablist').querySelector('.tab-thumb') as HTMLElement
      expect(thumb.getAttribute('aria-hidden')).toBe('true')
      act(() => useStudio.getState().setTab('media'))
      expect(thumb.style.getPropertyValue('--x')).toBe('4px')
      expect(thumb.style.getPropertyValue('--w')).toBe('80px')
      fireEvent.click(screen.getByTestId('tab-vfx'))
      expect(thumb.style.getPropertyValue('--x')).toBe(`${3 * 80 + 4}px`) // Media, Properties, Generate, VFX
    } finally {
      if (left) Object.defineProperty(HTMLElement.prototype, 'offsetLeft', left)
      if (width) Object.defineProperty(HTMLElement.prototype, 'offsetWidth', width)
    }
  })
})

describe('welcome screen', () => {
  it('opens on the logo: its loop plays (muted, looping, hidden from screen readers) over a soft brand light', () => {
    render(<Layout />)
    const w = screen.getByTestId('welcome')
    const hero = w.querySelector('.welcome-hero')!
    const v = hero.querySelector('video')!
    expect(v.getAttribute('src')).toMatch(/brand-loop/)
    expect(v.autoplay && v.loop && v.muted).toBe(true)
    expect(hero.getAttribute('aria-hidden')).toBe('true')
    expect(w.querySelector('.welcome-aurora')).toBeTruthy()
  })

  it('shows New project, Open project and the recent projects when nothing is open', async () => {
    recent = [
      { dir: 'C:/work/Trailer', name: 'Trailer', openedAt: '2026-12-06T10:00:00Z', exists: true },
      { dir: 'D:/old/Gone', name: 'Gone', openedAt: '2026-12-01T10:00:00Z', exists: false },
    ]
    render(<Layout />)
    const w = screen.getByTestId('welcome')
    expect(within(w).getByRole('button', { name: 'New project…' })).toBeTruthy()
    expect(within(w).getByRole('button', { name: 'Open project…' })).toBeTruthy()
    const trailer = await within(w).findByRole('button', { name: /Trailer/ })
    expect((within(w).getByRole('button', { name: /Gone/ }) as HTMLButtonElement).disabled).toBe(true)
    expect(w.textContent).toContain('Moved or deleted')
    fireEvent.click(trailer)
    await waitFor(() => expect(posts('/api/project/open')).toEqual([{ method: 'POST', url: '/api/project/open', body: { dir: 'C:/work/Trailer' } }]))
  })

  it('New project asks for a name, folder, format and frame rate; Choose… uses the system folder picker', async () => {
    const pick = vi.fn(async () => ['C:/work/My film'])
    ;(window as any).ovsDesktop = { shell: 'electron', pick }
    render(<Layout />)
    fireEvent.click(within(screen.getByTestId('welcome')).getByRole('button', { name: 'New project…' }))
    const d = screen.getByRole('dialog', { name: 'New project' })
    const create = within(d).getByRole('button', { name: 'Create' }) as HTMLButtonElement
    expect(create.disabled).toBe(true)
    fireEvent.click(within(d).getByRole('button', { name: 'Choose…' }))
    await waitFor(() => expect((within(d).getByLabelText('Folder') as HTMLInputElement).value).toBe('C:/work/My film'))
    expect(pick).toHaveBeenCalledWith({ kind: 'newProject', lang: 'en' })
    expect((within(d).getByLabelText('Name') as HTMLInputElement).value).toBe('My film')
    // Short fixed sets are radio pills, every option visible (DESIGN.md §5).
    expect(within(within(d).getByRole('radiogroup', { name: 'Format' })).getAllByRole('radio')).toHaveLength(5)
    expect(within(within(d).getByRole('radiogroup', { name: 'Frame rate' })).getAllByRole('radio')).toHaveLength(5)
    expect(within(d).queryByRole('combobox')).toBeNull()
    fireEvent.click(within(d).getByRole('radio', { name: /^Vertical/ }))
    fireEvent.click(within(d).getByRole('radio', { name: '60 fps' }))
    served = buildFixture() // the core now has the new project open
    fireEvent.click(create)
    await waitFor(() =>
      expect(posts('/api/project/create')[0]?.body).toEqual({ dir: 'C:/work/My film', name: 'My film', fps: 60, width: 1080, height: 1920 }),
    )
    await waitFor(() => expect(screen.queryByRole('dialog', { name: 'New project' })).toBeNull())
  })

  it('New project outside the desktop app: a typed folder, a custom size, 30 fps by default; Escape closes it', async () => {
    render(<Layout />)
    fireEvent.click(within(screen.getByTestId('welcome')).getByRole('button', { name: 'New project…' }))
    let d = screen.getByRole('dialog', { name: 'New project' })
    expect(within(d).queryByRole('button', { name: 'Choose…' })).toBeNull()
    fireEvent.keyDown(d, { key: 'Escape' })
    expect(screen.queryByRole('dialog', { name: 'New project' })).toBeNull()
    fireEvent.click(within(screen.getByTestId('welcome')).getByRole('button', { name: 'New project…' }))
    d = screen.getByRole('dialog', { name: 'New project' })
    fireEvent.change(within(d).getByLabelText('Folder'), { target: { value: 'D:/영상/Promo' } })
    expect((within(d).getByLabelText('Name') as HTMLInputElement).value).toBe('Promo')
    fireEvent.click(within(d).getByRole('radio', { name: 'Custom' }))
    fireEvent.change(within(d).getByLabelText('Width'), { target: { value: '1280' } })
    fireEvent.change(within(d).getByLabelText('Height'), { target: { value: '720' } })
    fireEvent.click(within(d).getByRole('button', { name: 'Create' }))
    await waitFor(() =>
      expect(posts('/api/project/create')[0]?.body).toEqual({ dir: 'D:/영상/Promo', name: 'Promo', fps: 30, width: 1280, height: 720 }),
    )
  })

  it('lists the five newest projects; Show all opens the rest, Show fewer folds them again', async () => {
    recent = Array.from({ length: 8 }, (_, i) => ({ dir: `C:/work/P${i + 1}`, name: `P${i + 1}`, openedAt: '2026-12-06T10:00:00Z', exists: true }))
    render(<Layout />)
    const w = screen.getByTestId('welcome')
    await within(w).findByRole('button', { name: /P1/ })
    const names = () => [...w.querySelectorAll('.recent-name')].map((e) => e.textContent)
    expect(names()).toEqual(['P1', 'P2', 'P3', 'P4', 'P5'])
    fireEvent.click(within(w).getByRole('button', { name: 'Show all (8)' }))
    expect(names()).toHaveLength(8)
    fireEvent.click(within(w).getByRole('button', { name: 'Show fewer' }))
    expect(names()).toHaveLength(5)
  })

  it('five or fewer projects: no Show all', async () => {
    recent = Array.from({ length: 5 }, (_, i) => ({ dir: `C:/work/P${i + 1}`, name: `P${i + 1}`, openedAt: '2026-12-06T10:00:00Z', exists: true }))
    render(<Layout />)
    const w = screen.getByTestId('welcome')
    await within(w).findByRole('button', { name: /P5/ })
    expect(within(w).queryByRole('button', { name: /Show all/ })).toBeNull()
  })

  it('shows the size and frame rate of each recent project', async () => {
    recent = [{ dir: 'C:/work/Short', name: 'Short', openedAt: '2026-12-06T10:00:00Z', exists: true, fps: 60, width: 1080, height: 1920 }]
    render(<Layout />)
    const card = await within(screen.getByTestId('welcome')).findByRole('button', { name: /Short/ })
    expect(card.textContent).toContain('1080×1920 · 60 fps')
  })

  it('does nothing when the picker is cancelled', async () => {
    ;(window as any).ovsDesktop = { shell: 'electron', pick: async () => [] }
    render(<Layout />)
    fireEvent.click(within(screen.getByTestId('welcome')).getByRole('button', { name: 'Open project…' }))
    await new Promise((r) => setTimeout(r, 0))
    expect(posts('/api/project/open')).toEqual([])
  })
})

describe('project bar in the desktop app', () => {
  it('imports the picked files and shows them in the Media tab', async () => {
    await withProject()
    ;(window as any).ovsDesktop = { shell: 'electron', pick: async () => ['C:/m/a.mp4', 'C:/m/b.wav'] }
    render(<Layout />)
    fireEvent.click(screen.getByRole('menuitem', { name: 'File' }))
    fireEvent.click(screen.getByRole('menuitem', { name: /Import media/ }))
    await waitFor(() => expect(posts('/api/import')[0]?.body).toEqual({ paths: ['C:/m/a.mp4', 'C:/m/b.wav'], actor: { kind: 'human', name: 'user' } }))
    await waitFor(() => expect(useStudio.getState().tab).toBe('media'))
  })

  it('Render video opens its options; Choose… picks the file (suggesting <project name>.mp4); Render shows Jobs', async () => {
    await withProject()
    const pick = vi.fn(async () => ['C:/out/Fx.mp4'])
    ;(window as any).ovsDesktop = { shell: 'electron', pick }
    render(<Layout />)
    fireEvent.click(screen.getByTestId('btn-render'))
    const dialog = await screen.findByRole('dialog', { name: 'Render video' })
    fireEvent.click(within(dialog).getByRole('button', { name: 'Choose…' }))
    await waitFor(() => expect((within(dialog).getByLabelText('Save to') as HTMLInputElement).value).toBe('C:/out/Fx.mp4'))
    expect(pick).toHaveBeenCalledWith({ kind: 'renderTo', defaultPath: 'C:/work/Fx/Fx.mp4', lang: 'en' })
    fireEvent.click(within(dialog).getByRole('button', { name: 'Render' }))
    await waitFor(() => expect(posts('/api/render')[0]?.body).toEqual({ outFile: 'C:/out/Fx.mp4', quality: 'standard' }))
    await waitFor(() => expect(useStudio.getState().tab).toBe('jobs'))
  })

  it('falls back to typing a path outside the desktop app', async () => {
    await withProject()
    render(<Layout />)
    fireEvent.click(screen.getByRole('menuitem', { name: 'File' }))
    fireEvent.click(screen.getByRole('menuitem', { name: /Import media/ }))
    expect(screen.getByTestId('path-prompt')).toBeTruthy()
  })
})

describe('Media tab', () => {
  it('lists imported files and adds one to the end of the timeline', async () => {
    const fx = await withProject()
    render(<Layout />)
    fireEvent.click(screen.getByTestId('tab-media'))
    const rows = screen.getAllByTestId('media-item')
    expect(rows.map((r) => r.querySelector('.media-name')?.textContent)).toEqual(['a.mp4', '한 글.mp4'])
    expect(rows[0]!.textContent).toContain('Video · 0:30 · 1920×1080')
    fireEvent.click(within(rows[0]!).getByRole('button', { name: 'Add to timeline' }))
    await waitFor(() => expect(posts('/api/ops')).toHaveLength(1))
    const op = posts('/api/ops')[0]!.body.ops[0]
    // t1 (first video track) ends at frame 300.
    expect(op).toMatchObject({ op: 'addItem', sequence: fx.seqId, track: 't1', item: { type: 'clip', asset: 'a', start: 300, in: 0, out: 900 } })
  })

  it('drops a dragged file on the timeline at the pointer frame and track', async () => {
    await withProject()
    render(<Layout />)
    const data: Record<string, string> = { 'application/x-ovs-asset': 'a' }
    const dataTransfer = { types: Object.keys(data), getData: (t: string) => data[t] ?? '', dropEffect: 'none' }
    const tl = screen.getByTestId('timeline')
    // Below the ruler and the first track = the second track (t2, free after frame 400); x = 500 px at 1 frame/px.
    const at = (ev: Event) => (Object.defineProperties(ev, { clientX: { value: 500 }, clientY: { value: RULER_H + TRACK_H + 10 } }), ev)
    fireEvent(tl, at(createEvent.dragOver(tl, { dataTransfer })))
    fireEvent(tl, at(createEvent.drop(tl, { dataTransfer })))
    await waitFor(() => expect(posts('/api/ops')).toHaveLength(1))
    expect(posts('/api/ops')[0]!.body.ops[0]).toMatchObject({ op: 'addItem', track: 't2', item: { asset: 'a', start: 500 } })
  })

  it('says how to import when there is nothing yet', async () => {
    const fx = buildFixture()
    await withProject({ ...fx, project: { ...fx.project, assets: {} } })
    render(<Layout />)
    fireEvent.click(screen.getByTestId('tab-media'))
    expect(screen.getByTestId('tab-panel-media').textContent).toContain('No media yet')
    expect(within(screen.getByTestId('tab-panel-media')).getByRole('button', { name: 'Import media…' })).toBeTruthy()
  })
})

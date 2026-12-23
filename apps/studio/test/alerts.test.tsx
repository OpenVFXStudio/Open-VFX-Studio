// Closing while work runs, and notifications, in the studio (spec: closing and notifications): the question the shell
// asks, the strip while OVS waits to close, Settings › Notifications, the bell in Jobs, and a clicked notification.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, within } from '@testing-library/react'
import type { ClosePiece, CloseView, NotifyState } from '../src/desktop'
import { alertsEn, alertsKo } from '../src/i18n/alerts'
import { EMPTY_CHAT } from '../src/chat'
import { Layout } from '../src/panels/Layout'
import { NotificationSettings } from '../src/panels/NotificationSettings'
import { NotifyBell } from '../src/panels/NotifyBell'
import { MESSAGES } from '../src/i18n/prefs'
import { mutedLine, watchNotifications } from '../src/notify'
import { useStudio } from '../src/store'

const piece = (over: Partial<ClosePiece> = {}): ClosePiece => ({ id: 'a', kind: 'render', name: 'a.mp4', label: 'Render a.mp4', waiting: false, progress: 0.4, etaSec: 120, fate: 'goesOn', ...over })
const NOTIFY: NotifyState = { settings: { on: true, sound: true, renders: true, made: true, installs: true, agent: true, mute: null }, muted: false, windows: 'on' }

let tell: (v: CloseView) => void
let notifyState: (s: NotifyState) => void
let openFrom: (to: { to: string; name?: string }) => void
function bridge(opts: { view?: CloseView; notify?: Partial<NotifyState> } = {}) {
  const heard: ((v: CloseView) => void)[] = []
  tell = (v) => act(() => heard.forEach((cb) => cb(v)))
  const closing = {
    get: vi.fn((): CloseView => opts.view ?? { kind: 'idle' }),
    onState: vi.fn((cb: (v: CloseView) => void) => (heard.push(cb), () => {})),
    answer: vi.fn(),
  }
  const notify = {
    get: vi.fn(() => ({ ...NOTIFY, ...opts.notify })),
    onState: vi.fn((cb: (s: NotifyState) => void) => ((notifyState = (s) => act(() => cb(s))), () => {})),
    set: vi.fn(),
    mute: vi.fn(),
    test: vi.fn(),
    openWindowsSettings: vi.fn(),
    onOpen: vi.fn((cb: (to: { to: string; name?: string }) => void) => ((openFrom = (to) => act(() => cb(to))), () => {})),
  }
  ;(window as unknown as { ovsDesktop: unknown }).ovsDesktop = { shell: 'electron', closing, notify }
  return { closing, notify }
}
beforeEach(() => {
  HTMLCanvasElement.prototype.getContext = (() => null) as never
  vi.stubGlobal('fetch', async () => new Response(JSON.stringify({ projects: [], agents: [], jobs: [], comments: [], entries: [], runs: [] }), { status: 200 }))
  useStudio.setState({ lang: 'en', project: null, dir: null, jobs: [], chat: EMPTY_CHAT, toast: null, confirm: null, whatsNew: null, agentOpen: false })
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
  delete (window as unknown as { ovsDesktop?: unknown }).ovsDesktop
})

describe('the question before closing', () => {
  it('one line for each piece, its name and how far it is, and tells the shell it is up', () => {
    const { closing } = bridge()
    render(<Layout />)
    expect(screen.queryByRole('dialog')).toBeNull()
    tell({ kind: 'asking', why: 'close', waiting: false, pieces: [piece(), piece({ id: 'b', name: '아주 긴 이름의 렌더.mp4', waiting: true, etaSec: null }), piece({ id: 'agent:Codex', kind: 'agent', name: 'Codex', label: 'Codex', fate: 'agentOutside', etaSec: null })] })
    const d = screen.getByRole('dialog', { name: 'Still working. Close anyway?' })
    expect(closing.answer).toHaveBeenCalledWith('seen')
    // No kind in front, no time left, and nothing is explained: nothing is lost.
    expect(within(d).getAllByRole('listitem').map((l) => [...l.children].map((x) => x.textContent))).toEqual([['a.mp4', '40%'], ['아주 긴 이름의 렌더.mp4', 'waiting'], ['Codex', 'working']])
    expect(d.textContent).not.toContain('Lost')
    expect(within(d).getByRole('button', { name: 'Close anyway' }).className).not.toContain('danger')
  })
  it('puts what closing loses first and says so on its line; three lines at most', () => {
    bridge()
    useStudio.setState({ lang: 'ko' })
    render(<Layout />)
    tell({ kind: 'asking', why: 'close', waiting: false, pieces: [piece(), piece({ id: 'b', name: 'b.mp4' }), piece({ id: 'c', name: 'c.mp4' }), piece({ id: 'd', name: 'd.mp4' }), piece({ id: 'g', kind: 'generate', name: '빨간 문', fate: 'lost' })] })
    const d = screen.getByRole('dialog', { name: '작업 중이에요. 닫을까요?' })
    expect(within(d).getAllByRole('listitem').map((l) => [...l.children].map((x) => x.textContent))).toEqual([['빨간 문', '닫으면 진행한 만큼 사라져요', '40%'], ['a.mp4', '40%'], ['b.mp4', '40%']])
    expect(d.textContent).toContain('외 2개')
    expect(within(d).getByRole('button', { name: '그래도 닫기' }).className).toContain('danger')
  })
  it('starts on Keep working; Escape is Keep working; the others say what they do', () => {
    const { closing } = bridge()
    render(<Layout />)
    tell({ kind: 'asking', why: 'close', waiting: false, pieces: [piece()] })
    expect(document.activeElement).toBe(screen.getByRole('button', { name: 'Keep working' }))
    fireEvent.keyDown(document.activeElement!, { key: 'Escape' })
    expect(closing.answer).toHaveBeenLastCalledWith('keep')
    fireEvent.click(screen.getByRole('button', { name: 'Close when done' }))
    expect(closing.answer).toHaveBeenLastCalledWith('whenDone')
    fireEvent.click(screen.getByRole('button', { name: 'Close anyway' }))
    expect(closing.answer).toHaveBeenLastCalledWith('now')
  })
  it('goes when the shell takes it back, and says so when the work has ended meanwhile', () => {
    bridge()
    render(<Layout />)
    tell({ kind: 'asking', why: 'close', waiting: false, pieces: [piece()] })
    tell({ kind: 'asking', why: 'close', waiting: false, pieces: [] })
    const d = screen.getByRole('dialog')
    expect(d.textContent).toContain('The work is done.')
    expect(within(d).queryByRole('button', { name: 'Close when done' })).toBeNull()
    expect(within(d).getByRole('button', { name: 'Close OVS' })).toBeTruthy()
    tell({ kind: 'idle' })
    expect(screen.queryByRole('dialog')).toBeNull()
  })
  it('asks about the update in its own words, in Korean', () => {
    bridge()
    useStudio.setState({ lang: 'ko' })
    render(<Layout />)
    tell({ kind: 'asking', why: 'update', waiting: false, pieces: [piece({ kind: 'generate', name: '빨간 문', fate: 'lost' })] })
    const d = screen.getByRole('dialog', { name: alertsKo.closing.ask.update })
    expect(within(d).getByRole('button', { name: '계속 작업' })).toBeTruthy()
    expect(within(d).getByRole('button', { name: '끝나면 업데이트' })).toBeTruthy()
    expect(within(d).getByRole('button', { name: '그래도 업데이트' })).toBeTruthy()
    expect(d.textContent).toContain('업데이트하면 진행한 만큼 사라져요')
  })
  it('is there after the page was loaded again, and answers that it is', () => {
    const { closing } = bridge({ view: { kind: 'asking', why: 'close', waiting: false, pieces: [piece()] } })
    render(<Layout />)
    expect(screen.getByRole('dialog')).toBeTruthy()
    expect(closing.answer).toHaveBeenCalledWith('seen')
  })
})

describe('closing when the work is done', () => {
  it('a strip says so, with Keep open', () => {
    const { closing } = bridge()
    render(<Layout />)
    tell({ kind: 'waiting', why: 'close' })
    const strip = screen.getByRole('region', { name: 'Closing when done' })
    expect(strip.textContent).toContain('OVS closes when the work is done')
    // It may be there for hours: a line of its own, not one of the cards that lie over the editor.
    expect(strip.closest('.notices')).toBeNull()
    fireEvent.click(screen.getByRole('button', { name: 'Keep open' }))
    expect(closing.answer).toHaveBeenLastCalledWith('open')
  })
  it('says what failed when it stayed open for it', () => {
    const { closing } = bridge()
    render(<Layout />)
    tell({ kind: 'stayed', why: 'close', failed: [{ id: 'a', kind: 'render', name: 'a.mp4', label: 'x' }] })
    expect(screen.getByText('OVS stayed open. This did not finish: a.mp4')).toBeTruthy()
    fireEvent.click(screen.getByRole('button', { name: 'Close OVS' }))
    expect(closing.answer).toHaveBeenLastCalledWith('now')
    tell({ kind: 'stayed', why: 'close', failed: [] })
    expect(screen.getByText(alertsEn.closing.stayedCore)).toBeTruthy()
  })
})

describe('Settings › Notifications', () => {
  it('has a switch for each kind, and sends only what changed', () => {
    const { notify } = bridge()
    render(<NotificationSettings />)
    const kinds = ['Exports', 'Things made with AI', 'Installs', 'The agent: finished, or waiting for an answer']
    for (const k of kinds) expect((screen.getByRole('checkbox', { name: k }) as HTMLInputElement).checked).toBe(true)
    fireEvent.click(screen.getByRole('checkbox', { name: 'Installs' }))
    expect(notify.set).toHaveBeenLastCalledWith({ installs: false })
    fireEvent.click(screen.getByRole('checkbox', { name: 'Sound' }))
    expect(notify.set).toHaveBeenLastCalledWith({ sound: false })
    fireEvent.click(screen.getByRole('button', { name: 'Send test' }))
    expect(notify.test).toHaveBeenCalled()
  })
  it('the kinds wait while all are off', () => {
    bridge()
    render(<NotificationSettings />)
    notifyState({ ...NOTIFY, settings: { ...NOTIFY.settings, on: false } })
    expect((screen.getByRole('checkbox', { name: 'Exports' }) as HTMLInputElement).disabled).toBe(true)
  })
  it('mutes, and says until when', () => {
    const { notify } = bridge()
    render(<NotificationSettings />)
    fireEvent.click(screen.getByRole('radio', { name: 'Until morning' }))
    expect(notify.mute).toHaveBeenLastCalledWith('morning')
    notifyState({ ...NOTIFY, muted: true, settings: { ...NOTIFY.settings, mute: { from: 0, until: new Date(2026, 11, 23, 8).getTime() } } })
    expect(screen.getByRole('status').textContent).toMatch(/Muted until .*8:00/)
    fireEvent.click(screen.getByRole('radio', { name: 'Off' }))
    expect(notify.mute).toHaveBeenLastCalledWith('off')
  })
  it('says the day in each language as it is written there', () => {
    const s: NotifyState = { ...NOTIFY, muted: true, settings: { ...NOTIFY.settings, mute: { from: 0, until: new Date(2026, 11, 23, 8).getTime() } } }
    const now = new Date(2026, 11, 22, 22)
    // The words of the clock are the system's: Node 22 on a Mac writes AM where Node 24 and the app write 오전.
    expect(mutedLine(s, MESSAGES.ko, 'ko', now)).toMatch(/^수요일 (오전|AM) 8:00까지 알림 꺼짐$/)
    expect(mutedLine(s, MESSAGES.en, 'en', now).replace(/\s/g, ' ')).toBe('Muted until Wed 8:00 AM')
  })
  it('says when Windows shows none, and opens its settings', () => {
    const { notify } = bridge({ notify: { windows: 'off' } })
    render(<NotificationSettings />)
    expect(screen.getByText(alertsEn.notify.windowsOff)).toBeTruthy()
    fireEvent.click(screen.getByRole('button', { name: 'Open settings' }))
    expect(notify.openWindowsSettings).toHaveBeenCalled()
  })
  it('a run from the source and a browser say that they send none', () => {
    bridge({ notify: { windows: 'dev' } })
    render(<NotificationSettings />)
    expect(screen.getByText(alertsEn.notify.dev)).toBeTruthy()
    cleanup()
    delete (window as unknown as { ovsDesktop?: unknown }).ovsDesktop
    render(<NotificationSettings />)
    expect(screen.getByText(alertsEn.notify.desktopOnly)).toBeTruthy()
  })
})

describe('the bell in Jobs', () => {
  it('mutes for a time, shows that it is muted and until when, and turns it on again', () => {
    const { notify } = bridge()
    render(<NotifyBell />)
    fireEvent.click(screen.getByRole('button', { name: 'Mute notifications' }))
    fireEvent.click(screen.getByRole('menuitem', { name: '1 hour' }))
    expect(notify.mute).toHaveBeenLastCalledWith('hour')
    notifyState({ ...NOTIFY, muted: true, settings: { ...NOTIFY.settings, mute: { from: 0, until: new Date(2026, 11, 22, 15, 30).getTime() } } })
    const on = screen.getByRole('button', { name: /^Muted until .*3:30.*\. Turn on$/ })
    expect(on.getAttribute('aria-pressed')).toBe('true')
    fireEvent.click(on)
    expect(notify.mute).toHaveBeenLastCalledWith('off')
  })
  it('is not there without the desktop app', () => {
    const { container } = render(<NotifyBell />)
    expect(container.innerHTML).toBe('')
  })
})

describe('a clicked notification', () => {
  it('opens where it leads', () => {
    bridge()
    render(<Layout />)
    openFrom({ to: 'jobs' })
    expect(useStudio.getState().tab).toBe('jobs')
    openFrom({ to: 'media' })
    expect(useStudio.getState().tab).toBe('media')
    openFrom({ to: 'agent' })
    expect(useStudio.getState().agentOpen).toBe(true)
  })
  it('an installed model: the library on it', () => {
    bridge()
    watchNotifications()
    const seen = vi.fn()
    window.addEventListener('ovs:show-model-store', seen)
    openFrom({ to: 'library', name: 'FLUX.1' })
    expect((seen.mock.calls[0]![0] as CustomEvent).detail).toMatchObject({ view: 'models', q: 'FLUX.1' })
  })
})

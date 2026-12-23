// In-app updates in the studio (spec: 2026-12-08-in-app-updates-design.md): the ready strip, asking before stopping
// work, Help › Check for updates, Settings › Updates, what's new once, and reopening the project after an update.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { Layout } from '../src/panels/Layout'
import { systemName } from '../src/report'
import { useStudio } from '../src/store'
import { checkForUpdates } from '../src/updates'
import { EMPTY_CHAT } from '../src/chat'
import { existsSync, readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'

type State = { kind: string; version?: string; percent?: number; message?: string }
let emit: (s: State) => void = () => {}
let posts: { url: string; body: unknown }[] = []

function bridge(info: Partial<{ state: State; prefs: { auto: boolean; beta: boolean }; version: string; whatsNew: { version: string; notes: string } | null; reopen: string | null; installs: boolean }> = {}) {
  const updates = {
    get: vi.fn(() => ({ state: { kind: 'idle' }, prefs: { auto: true, beta: false }, version: '0.1.0', whatsNew: null, reopen: null, installs: true, ...info })),
    onState: vi.fn((cb: (s: State) => void) => {
      emit = (s) => act(() => cb(s))
      return () => {}
    }),
    check: vi.fn(),
    install: vi.fn(),
    openPage: vi.fn(),
    setPrefs: vi.fn(),
    seenWhatsNew: vi.fn(),
  }
  ;(window as unknown as { ovsDesktop: unknown }).ovsDesktop = { shell: 'electron', updates }
  return updates
}

beforeEach(() => {
  HTMLCanvasElement.prototype.getContext = (() => null) as never
  posts = []
  vi.stubGlobal('fetch', async (url: string, init?: { method?: string; body?: string }) => {
    const u = String(url)
    if (init?.method === 'POST') posts.push({ url: u, body: init.body ? JSON.parse(init.body) : undefined })
    const ok = (v: unknown) => new Response(JSON.stringify(v), { status: 200 })
    if (u === '/api/recent') return ok({ projects: [] })
    if (u === '/api/project') return new Response(JSON.stringify({ error: { code: 'NoProject', message: 'no project is open' } }), { status: 400 })
    return ok({ agents: [], jobs: [], comments: [], entries: [], runs: [] })
  })
  useStudio.setState({ lang: 'en', project: null, dir: null, jobs: [], chat: EMPTY_CHAT, toast: null, confirm: null, updateLater: false, whatsNew: null })
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
  delete (window as unknown as { ovsDesktop?: unknown }).ovsDesktop
})

// A Mac: OVS cannot replace itself there.
describe('a newer version OVS cannot install by itself', () => {
  it('is told with a button to its page; Later puts it away, asking brings it back', () => {
    const b = bridge({ installs: false })
    render(<Layout />)
    emit({ kind: 'available', version: '0.3.0' })
    expect(screen.getByText('OVS 0.3.0 is out.')).toBeTruthy()
    expect(screen.queryByRole('button', { name: 'Update' })).toBe(null)
    fireEvent.click(screen.getByRole('button', { name: 'Download page' }))
    expect(b.openPage).toHaveBeenCalledTimes(1)
    expect(b.install).not.toHaveBeenCalled()
    act(() => useStudio.setState({ updateLater: true }))
    act(() => checkForUpdates())
    expect(useStudio.getState().updateLater).toBe(false)
  })

  it('found by an asked check, is told by the strip alone', () => {
    const b = bridge({ installs: false })
    render(<Layout />)
    act(() => checkForUpdates())
    expect(b.check).toHaveBeenCalledTimes(1)
    act(() => useStudio.setState({ updateLater: true }))
    emit({ kind: 'available', version: '0.3.0' })
    expect(useStudio.getState()).toMatchObject({ updateLater: false, updateAsked: false, toast: null })
  })
})

describe('the update strip', () => {
  it('says it plainly in Korean: a new version is ready, and Update restarts', () => {
    useStudio.setState({ lang: 'ko' })
    bridge()
    render(<Layout />)
    emit({ kind: 'ready', version: '0.2.0' })
    expect(screen.getByText('새 버전(0.2.0)이 준비됐어요. 업데이트하면 OVS가 다시 시작돼요.')).toBeTruthy()
    expect(screen.getByRole('button', { name: '업데이트' })).toBeTruthy()
    expect(screen.getByRole('button', { name: '나중에' })).toBeTruthy()
  })

  it('floats at the top, the full width, with the other notices stacked one under another, so nothing moves', async () => {
    bridge()
    const base = globalThis.fetch
    const crash = { id: 'c1', kind: 'unclean-exit', message: 'core closed', at: '2026-12-07T10:00:00Z', file: 'C:\\c1.json' }
    vi.stubGlobal('fetch', async (url: string, init?: RequestInit) =>
      String(url) === '/api/recovery' ? new Response(JSON.stringify({ crashes: [crash], renders: [], runs: [] }), { status: 200 }) : base(url, init),
    )
    render(<Layout />)
    emit({ kind: 'ready', version: '0.2.0' })
    const recovery = await screen.findByRole('region', { name: 'Recovery' })
    const update = screen.getByRole('region', { name: /update/i })
    const stack = update.closest('.notices')
    expect(stack).toBeTruthy()
    expect(recovery.closest('.notices')).toBe(stack)
    let dir = process.cwd()
    while (!existsSync(join(dir, 'apps/studio/src/styles.css')) && dirname(dir) !== dir) dir = dirname(dir)
    const css = readFileSync(join(dir, 'apps/studio/src/styles.css'), 'utf8').replace(/\/\*[\s\S]*?\*\//g, '')
    const rule = (sel: string) => [...css.matchAll(/(^|\n|\})\s*([^{}@]+?)\s*\{([^{}]*)\}/g)].filter((m) => m[2]!.trim() === sel).map((m) => m[3]).join(';')
    expect(rule('.notices')).toMatch(/position:\s*fixed/)
    expect(rule('.notices')).toMatch(/top:/)
    expect(rule('.notices')).toMatch(/left:/)
    expect(rule('.notices')).toMatch(/right:/)
    expect(rule('.notices')).toMatch(/align-items:\s*stretch/)
    expect(rule('.notices')).toMatch(/z-index:/)
    expect(rule('.notices')).toMatch(/flex-direction:\s*column/)
  })

  it('appears when a version is ready; Later hides it', () => {
    bridge()
    render(<Layout />)
    expect(screen.queryByText(/is ready/)).toBeNull()
    emit({ kind: 'ready', version: '0.2.0' })
    expect(screen.getByText('OVS 0.2.0 is ready. Updating restarts OVS.')).toBeTruthy()
    fireEvent.click(screen.getByRole('button', { name: 'Later' }))
    expect(screen.queryByText('OVS 0.2.0 is ready. Updating restarts OVS.')).toBeNull()
  })

  it('Restart to update installs at once when nothing is running', () => {
    const u = bridge({ state: { kind: 'ready', version: '0.2.0' } })
    render(<Layout />)
    fireEvent.click(screen.getByRole('button', { name: 'Update' }))
    expect(u.install).toHaveBeenCalledWith(null)
  })

  it('leaves asking to the shell while a render runs (closing.ts), and names the project to open again', () => {
    const u = bridge({ state: { kind: 'ready', version: '0.2.0' } })
    useStudio.setState({ jobs: [{ id: 'j', kind: 'render', label: 'Render', state: 'running', progress: 0.3, etaSec: null, error: null, result: null, log: [] }] })
    render(<Layout />)
    useStudio.setState({ dir: 'C:/work/내 프로젝트' })
    fireEvent.click(screen.getByRole('button', { name: 'Update' }))
    expect(screen.queryByRole('dialog')).toBeNull()
    expect(u.install).toHaveBeenCalledWith('C:/work/내 프로젝트')
  })
})

describe('Help › Check for updates', () => {
  const check = () => {
    fireEvent.click(screen.getByRole('menuitem', { name: 'Help' }))
    fireEvent.click(screen.getByRole('menuitem', { name: /Check for updates/ }))
  }

  it('checks and says what it found', () => {
    const u = bridge()
    render(<Layout />)
    check()
    expect(u.check).toHaveBeenCalled()
    emit({ kind: 'checking' })
    emit({ kind: 'upToDate' })
    expect(useStudio.getState().toast).toBe("You're up to date.")
    // Only the asked check speaks: an automatic one later stays quiet.
    useStudio.setState({ toast: null })
    emit({ kind: 'upToDate' })
    expect(useStudio.getState().toast).toBeNull()
  })

  it('a new version downloading, and an error, in words', () => {
    bridge()
    render(<Layout />)
    check()
    emit({ kind: 'downloading', version: '0.2.0', percent: 0 })
    expect(useStudio.getState().toast).toContain('OVS 0.2.0 is downloading')
    check()
    emit({ kind: 'error', message: 'net::ERR_INTERNET_DISCONNECTED' })
    expect(useStudio.getState().toast).toContain("Couldn't check for updates")
  })

  it('outside the installed app it says where updates work', () => {
    bridge({ state: { kind: 'off' } })
    render(<Layout />)
    check()
    expect(useStudio.getState().toast).toBe('Updates work in the installed app.')
  })
})

describe('Help › Report a problem', () => {
  const FORM = 'https://github.com/OpenVFXStudio/Open-VFX-Studio/issues/new'
  const report = () => {
    const open = vi.fn()
    vi.stubGlobal('open', open)
    render(<Layout />)
    fireEvent.click(screen.getByRole('menuitem', { name: 'Help' }))
    fireEvent.click(screen.getByRole('menuitem', { name: 'Report a problem' }))
    expect(open).toHaveBeenCalledWith(expect.any(String), '_blank', 'noopener,noreferrer')
    const url = new URL(open.mock.calls[0]![0])
    return { page: url.origin + url.pathname, filled: Object.fromEntries(url.searchParams) }
  }

  it('opens the form with the two versions filled in and nothing else, and sends nothing itself', () => {
    bridge({ version: '0.2.0' })
    ;(window as any).ovsDesktop.system = () => ({ platform: 'win32', version: '10.0.26100' })
    useStudio.setState({ dir: 'C:/work/내 프로젝트' })
    expect(report()).toEqual({ page: FORM, filled: { template: 'bug_report.yml', version: '0.2.0', os: 'Windows 11 (10.0.26100)' } })
    expect(posts).toEqual([])
  })

  it('opens the same form in a browser, where neither is known', () => {
    expect(report()).toEqual({ page: FORM, filled: { template: 'bug_report.yml' } })
  })

  it('the form has the fields that are filled in', () => {
    let dir = process.cwd()
    while (!existsSync(join(dir, '.github')) && dirname(dir) !== dir) dir = dirname(dir)
    const form = readFileSync(join(dir, '.github/ISSUE_TEMPLATE/bug_report.yml'), 'utf8')
    for (const id of ['version', 'os']) expect(form).toMatch(new RegExp(`^ +id: ${id}\\r?$`, 'm'))
  })

  it('names Windows as people know it', () => {
    expect(systemName({ platform: 'win32', version: '10.0.22000' })).toBe('Windows 11 (10.0.22000)')
    expect(systemName({ platform: 'win32', version: '10.0.19045' })).toBe('Windows 10 (10.0.19045)')
    expect(systemName({ platform: 'darwin', version: '15.1' })).toBe('macOS 15.1')
    expect(systemName({ platform: 'linux', version: '6.8.0' })).toBe('Linux 6.8.0')
  })
})

describe('Settings › Updates', () => {
  it('turns automatic checks and betas on and off, and shows the version', () => {
    const u = bridge({ prefs: { auto: true, beta: false }, version: '0.1.0' })
    render(<Layout />)
    fireEvent.click(screen.getByRole('menuitem', { name: 'File' }))
    fireEvent.click(screen.getByRole('menuitem', { name: /Settings/ }))
    fireEvent.click(screen.getByRole('tab', { name: 'Updates' }))
    const auto = screen.getByRole('checkbox', { name: 'Check for updates automatically' }) as HTMLInputElement
    const beta = screen.getByRole('checkbox', { name: 'Get beta versions' }) as HTMLInputElement
    expect([auto.checked, beta.checked]).toEqual([true, false])
    fireEvent.click(beta)
    expect(u.setPrefs).toHaveBeenLastCalledWith({ beta: true })
    fireEvent.click(auto)
    expect(u.setPrefs).toHaveBeenLastCalledWith({ auto: false })
    expect(screen.getByText('Installed version: 0.1.0')).toBeTruthy()
    // The updater installs what it downloaded on quit, without asking (updater.ts: autoInstallOnAppQuit).
    expect(screen.getByText('A new version is installed when you close OVS.')).toBeTruthy()
  })

  it('says that a new version is yours to install where OVS cannot do it', () => {
    bridge({ installs: false })
    render(<Layout />)
    fireEvent.click(screen.getByRole('menuitem', { name: 'File' }))
    fireEvent.click(screen.getByRole('menuitem', { name: /Settings/ }))
    fireEvent.click(screen.getByRole('tab', { name: 'Updates' }))
    expect(screen.getByText('OVS tells you when a new version is out. You download and install it yourself.')).toBeTruthy()
    expect(screen.queryByText('A new version is installed when you close OVS.')).toBe(null)
  })
})

describe("after an update", () => {
  it("shows what's new once", () => {
    const u = bridge({ whatsNew: { version: '0.2.0', notes: 'Faster scenes.\nConversations.' } })
    render(<Layout />)
    const d = screen.getByRole('dialog', { name: "What's new in OVS 0.2.0" })
    expect(d.textContent).toContain('Faster scenes.')
    // Close is not an action: no primary here (DESIGN.md §2, one per view).
    expect(within(d).getByRole('button', { name: 'Close' }).classList.contains('primary')).toBe(false)
    fireEvent.click(within(d).getByRole('button', { name: 'Close' }))
    expect(u.seenWhatsNew).toHaveBeenCalled()
    expect(screen.queryByRole('dialog')).toBeNull()
  })

  it('opens the project that was open when the user updated', async () => {
    bridge({ reopen: 'C:/work/내 프로젝트' })
    render(<Layout />)
    await waitFor(() => expect(posts).toContainEqual({ url: '/api/project/open', body: { dir: 'C:/work/내 프로젝트' } }))
  })
})

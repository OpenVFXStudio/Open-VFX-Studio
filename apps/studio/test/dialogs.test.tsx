// Dialogs with motion on (ui/Leave.tsx, DESIGN.md §4, §9): focus goes back the moment a dialog closes, not when its
// fade ends, and never over what opened as it closed; a dialog opened again while it fades is a new one; and every
// dialog taller than the window scrolls its own body.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, within } from '@testing-library/react'
import { readFileSync, existsSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { ProjectBar } from '../src/panels/Layout'
import { GeneratePanel } from '../src/panels/GeneratePanel'
import { AgentDock } from '../src/panels/AgentDock'
import { openSettings, SHOW_SETTINGS } from '../src/panels/SettingsDialog'
import { readDraftsAgain } from '../src/panels/agent/drafts'
import { useStudio } from '../src/store'
import { EMPTY_CHAT } from '../src/chat'

/** Pretends the window can animate (jsdom has no matchMedia, which Leave reads as "no motion"). */
const motionOn = () =>
  vi.stubGlobal(
    'matchMedia',
    vi.fn((q: string) => ({ matches: false, media: q, addEventListener() {}, removeEventListener() {} })),
  )
/** Lets real time pass (Leave keeps a closed dialog 120 ms). */
const wait = (ms: number) => act(() => new Promise<void>((r) => setTimeout(r, ms)))

const SYSTEM = { os: 'windows', gpu: { vendor: 'nvidia', name: 'RTX', vramGb: 24 }, ramGb: 64, freeDiskGb: 300 }

beforeEach(() => {
  HTMLCanvasElement.prototype.getContext = (() => null) as never
  localStorage.clear()
  vi.stubGlobal('fetch', async (url: string) => {
    const u = String(url)
    const ok = (v: unknown) => new Response(JSON.stringify(v), { status: 200 })
    if (u.startsWith('/api/models/store')) return ok({ system: SYSTEM, cards: [] })
    if (u === '/api/models') return ok({ gpu: SYSTEM.gpu, models: [] })
    if (u === '/api/settings') return ok({ agent: 'claude', customCommand: null, autoApproveOvsTools: true, claudeAuth: 'plan', developerMode: false, keys: {} })
    if (u === '/api/recent') return ok({ projects: [] })
    return ok({ agents: [], jobs: [], comments: [], entries: [], runs: [] })
  })
  useStudio.setState({
    lang: 'en',
    project: null,
    dir: null,
    agentOpen: false,
    agentDraft: null,
    chat: EMPTY_CHAT,
    agents: [{ id: 'a1', client: 'claude-desktop', connectedAt: '' }],
  })
  motionOn()
})
afterEach(() => {
  cleanup()
  readDraftsAgain(true)
  vi.unstubAllGlobals()
})

describe('focus when a dialog closes (motion on)', () => {
  it('Library › Ask the agent: the agent’s message box keeps the focus after the library has faded', async () => {
    useStudio.setState({ agents: [] })
    render(
      <>
        <ProjectBar />
        <GeneratePanel />
        <AgentDock />
      </>,
    )
    const browse = await screen.findByRole('button', { name: 'Browse' })
    browse.focus()
    fireEvent.click(browse)
    const lib = await screen.findByRole('dialog', { name: 'Model library' })
    fireEvent.click(within(lib).getByRole('tab', { name: 'Background removal' }))
    const ask = await within(lib).findByRole('button', { name: 'Ask agent' })
    ask.focus()
    fireEvent.click(ask)
    await wait(200)
    expect(screen.queryByRole('dialog', { name: 'Model library' })).toBeNull()
    const box = within(screen.getByRole('dialog', { name: 'Agent' })).getByRole('textbox') as HTMLTextAreaElement
    expect(document.activeElement).toBe(box)
    // The request reads as a sentence: what the model does, not the section's title.
    expect(box.value).toBe('Find a model that removes backgrounds and runs on this PC, then make it work in OVS with every input it takes')
  })

  it('Library › Ask the agent: with an agent in its own app the request stands there to copy, and the focus is in the agent’s window', async () => {
    render(
      <>
        <ProjectBar />
        <GeneratePanel />
        <AgentDock />
      </>,
    )
    const browse = await screen.findByRole('button', { name: 'Browse' })
    browse.focus()
    fireEvent.click(browse)
    const lib = await screen.findByRole('dialog', { name: 'Model library' })
    fireEvent.click(within(lib).getByRole('tab', { name: 'Background removal' }))
    const ask = await within(lib).findByRole('button', { name: 'Ask agent' })
    ask.focus()
    fireEvent.click(ask)
    await wait(200)
    expect(screen.queryByRole('dialog', { name: 'Model library' })).toBeNull()
    const win = screen.getByRole('dialog', { name: 'Agent' })
    expect(win.contains(document.activeElement)).toBe(true)
    expect(within(win).getByRole('region', { name: 'Your request' }).textContent).toContain('Find a model that removes backgrounds')
    expect(within(win).getByRole('button', { name: 'Copy your request' })).toBeTruthy()
  })

  it('Settings closed with Escape: focus is back on what opened it at once, and stays there', async () => {
    render(
      <>
        <ProjectBar />
        <button type="button">opener</button>
      </>,
    )
    const opener = screen.getByRole('button', { name: 'opener' })
    opener.focus()
    act(() => void window.dispatchEvent(new Event(SHOW_SETTINGS)))
    const dlg = screen.getByRole('dialog', { name: 'Settings' })
    expect(dlg.contains(document.activeElement)).toBe(true)
    fireEvent.keyDown(dlg, { key: 'Escape' })
    // Still fading (inert): the keyboard is already back with the studio, not on the page's body.
    expect(document.activeElement).toBe(opener)
    await wait(200)
    expect(document.activeElement).toBe(opener)
  })

  it('the shortcuts list gives the focus back too', async () => {
    render(
      <>
        <ProjectBar />
        <button type="button">opener</button>
      </>,
    )
    const opener = screen.getByRole('button', { name: 'opener' })
    opener.focus()
    fireEvent.keyDown(opener, { key: '?' })
    const dlg = screen.getByRole('dialog', { name: 'Keyboard shortcuts' })
    expect(document.activeElement).toBe(dlg)
    fireEvent.keyDown(dlg, { key: 'Escape' })
    expect(document.activeElement).toBe(opener)
    await wait(200)
    expect(document.activeElement).toBe(opener)
  })

  it('Settings opened with no section asked for (its key, the menu) opens on General', () => {
    render(<ProjectBar />)
    act(() => openSettings())
    const dlg = screen.getByRole('dialog', { name: 'Settings' })
    expect(within(dlg).getByRole('tab', { name: 'General' }).getAttribute('aria-selected')).toBe('true')
    expect(within(dlg).getByRole('tabpanel').textContent).not.toBe('')
  })

  it('the opening animation is on until it is switched off, and the shell keeps that; not in a browser', () => {
    const kept: Record<string, string> = {}
    render(<ProjectBar />)
    const show = () => act(() => void window.dispatchEvent(new CustomEvent(SHOW_SETTINGS, { detail: 'appearance' })))
    show()
    expect(screen.queryByRole('checkbox', { name: 'Startup animation' })).toBeNull()
    cleanup()
    ;(window as any).ovsDesktop = { shell: 'electron', uiPrefs: {}, setUiPref: (k: string, v: string) => void (kept[k] = v) }
    try {
      render(<ProjectBar />)
      show()
      const box = screen.getByRole('checkbox', { name: 'Startup animation' }) as HTMLInputElement
      expect(box.checked).toBe(true)
      fireEvent.click(box)
      expect([box.checked, kept['ovs.openingAnimation']]).toEqual([false, 'off'])
      fireEvent.click(box)
      expect([box.checked, kept['ovs.openingAnimation']]).toEqual([true, ''])
    } finally {
      delete (window as any).ovsDesktop
    }
  })

  it('Settings opened again while it fades is a new one: the section asked for, and the focus inside', async () => {
    render(<ProjectBar />)
    act(() => void window.dispatchEvent(new CustomEvent(SHOW_SETTINGS, { detail: 'appearance' })))
    let dlg = screen.getByRole('dialog', { name: 'Settings' })
    expect(within(dlg).getByRole('tab', { name: 'Appearance' }).getAttribute('aria-selected')).toBe('true')
    fireEvent.keyDown(dlg, { key: 'Escape' })
    act(() => void window.dispatchEvent(new Event(SHOW_SETTINGS)))
    dlg = screen.getByRole('dialog', { name: 'Settings' })
    expect(within(dlg).getByRole('tab', { name: 'General' }).getAttribute('aria-selected')).toBe('true')
    expect(dlg.contains(document.activeElement)).toBe(true)
    await wait(200)
    expect(screen.getByRole('dialog', { name: 'Settings' })).toBe(dlg)
    expect(dlg.contains(document.activeElement)).toBe(true)
  })
})

// The stylesheet, comments out, read the way the browser would group it.
let root = process.cwd()
while (!existsSync(join(root, 'apps/studio/src/styles.css')) && dirname(root) !== root) root = dirname(root)
const css = readFileSync(join(root, 'apps/studio/src/styles.css'), 'utf8').replace(/\/\*[\s\S]*?\*\//g, '')
/** The top-level declaration blocks whose selector list includes `sel` exactly (nothing inside an at-rule). */
const topRules = (sel: string): string => {
  const out: string[] = []
  let depth = 0
  let start = 0
  for (let i = 0; i < css.length; i++) {
    const c = css[i]
    if (c === '{') {
      if (depth === 0) {
        const head = css.slice(start, i).trim()
        const end = css.indexOf('}', i)
        if (!head.startsWith('@') && head.split(',').map((s) => s.trim().replace(/\s+/g, ' ')).includes(sel)) out.push(css.slice(i + 1, end))
      }
      depth++
    } else if (c === '}') {
      depth--
      if (depth === 0) start = i + 1
    }
  }
  return out.join(';')
}

describe('a dialog taller than the window', () => {
  it('is a column whose body can shrink and scroll, so the rim and the answers stay', () => {
    expect(topRules('.dialog')).toMatch(/display:\s*flex/)
    expect(topRules('.dialog')).toMatch(/flex-direction:\s*column/)
    expect(topRules('.dialog-body')).toMatch(/min-height:\s*0/)
    expect(topRules('.dialog-body')).toMatch(/overflow-y:\s*auto/)
  })

  it('the shortcuts list scrolls its rows; Close stays under them', () => {
    render(<ProjectBar />)
    fireEvent.keyDown(document.body, { key: '?' })
    const dlg = screen.getByRole('dialog', { name: 'Keyboard shortcuts' })
    const body = dlg.querySelector('.dialog-body.scroll-area')!
    expect(within(body as HTMLElement).getByRole('region', { name: 'Tools' }).textContent).toContain('BladeB')
    const close = within(dlg).getByRole('button', { name: 'Close' })
    expect(body.contains(close)).toBe(false)
  })

  it('New project (Custom size too) scrolls its fields; Cancel and Create stay', () => {
    useStudio.getState().setNewProjectOpen(true)
    render(<ProjectBar />)
    const dlg = screen.getByRole('dialog', { name: 'New project' })
    fireEvent.click(within(dlg).getByRole('radio', { name: 'Custom' }))
    const body = dlg.querySelector('.dialog-body.scroll-area')!
    expect(body).toBeTruthy()
    expect(within(body as HTMLElement).getByLabelText('Width')).toBeTruthy()
    expect(within(body as HTMLElement).queryByRole('button', { name: 'Create' })).toBeNull()
    expect(within(dlg).getByRole('button', { name: 'Create' })).toBeTruthy()
    act(() => useStudio.getState().setNewProjectOpen(false))
  })

  it('a question’s words scroll; its answers stay', async () => {
    const { ConfirmDialog, askConfirm } = await import('../src/ui/ConfirmDialog')
    render(<ConfirmDialog />)
    act(() => void askConfirm('A long question', 'Go'))
    const dlg = screen.getByRole('dialog', { name: 'A long question' })
    const body = dlg.querySelector('.dialog-body.scroll-area')!
    expect(body.textContent).toBe('A long question')
    expect(within(dlg).getByRole('button', { name: 'Go' }).closest('.dialog-body')).toBeNull()
  })
})

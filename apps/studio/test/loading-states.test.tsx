// Loading states (DESIGN.md §9: skeletons, not "Loading…") and scroll areas (DESIGN.md §4: the same space at both
// ends): what each place shows while the core has not answered yet, and the shared rule the scrollers use.
import { existsSync, readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, within } from '@testing-library/react'
import { ProjectBar } from '../src/panels/Layout'
import { Welcome } from '../src/panels/Welcome'
import { orbBeside, orbRoom } from '../src/workspace/orbRoom'
import { useStudio } from '../src/store'

/** Every request waits for ever: the screens as they are before the core answers. */
const never = () => vi.stubGlobal('fetch', () => new Promise<Response>(() => undefined))

beforeEach(() => {
  localStorage.clear()
  useStudio.setState({ theme: 'system', language: 'system', lang: 'en', project: null })
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

const openSettings = (tab: string) => {
  fireEvent.click(screen.getByRole('menuitem', { name: 'File' }))
  fireEvent.click(screen.getByRole('menuitem', { name: /Settings/ }))
  const dialog = screen.getByRole('dialog', { name: 'Settings' })
  fireEvent.click(within(dialog).getByRole('tab', { name: tab }))
  return dialog
}

describe('before the core answers', () => {
  it('the welcome screen shows the recent cards’ shapes, busy, and says what it waits for', () => {
    never()
    render(<Welcome />)
    const recent = screen.getByRole('region', { name: 'Recent projects' })
    expect(recent.querySelector('[aria-busy="true"].skeleton')).toBeTruthy()
    expect(within(recent).getByRole('status').textContent).toBe('Loading recent projects')
  })

  it('Settings › Models picks nothing and takes no choice until the saved ones are read (no default flashes)', () => {
    never()
    render(<ProjectBar />)
    const dialog = openSettings('Models')
    const group = within(dialog).getByRole('radiogroup', { name: 'Quality' })
    const radios = within(group).getAllByRole('radio') as HTMLInputElement[]
    expect(radios.some((r) => r.checked)).toBe(false)
    expect(group.closest('fieldset')!.disabled).toBe(true)
    expect(group.closest('fieldset')!.getAttribute('aria-busy')).toBe('true')
    // What is loaded now: not "Nothing is loaded" before the engine answers.
    expect(within(dialog).queryByText(/Nothing is loaded/)).toBeNull()
    expect(within(dialog).getByText('Loading settings')).toBeTruthy()
  })

  it('Settings › Recording keeps the box greyed until the saved answer is read', () => {
    never()
    // Recording shows where the desktop app's recorder is.
    ;(window as any).ovsDesktop = { shell: 'electron', recorder: {} }
    useStudio.setState({ recorderAvailable: true })
    try {
      render(<ProjectBar />)
      const dialog = openSettings('Recording')
      const box = within(dialog).getByRole('checkbox', { name: 'Let agents record without asking' }) as HTMLInputElement
      expect(box.disabled).toBe(true)
      expect(box.checked).toBe(false)
    } finally {
      delete (window as any).ovsDesktop
      useStudio.setState({ recorderAvailable: false })
    }
  })

  it('Settings › Accounts does not say "Not connected" (nor offer to sign in) before the account is read', () => {
    never()
    render(<ProjectBar />)
    const dialog = openSettings('Accounts')
    expect(within(dialog).queryByText('Not connected')).toBeNull()
    expect(within(dialog).queryByRole('button', { name: /Sign in/ })).toBeNull()
    expect(within(dialog).getByText('Checking the account')).toBeTruthy()
  })
})

describe('the agent orb over a panel', () => {
  const view = { w: 1600, h: 1000 }
  it('a panel whose end lies under the orb keeps room for it; one beside it, or that it only crosses higher up, does not', () => {
    const panel = { left: 1268, right: 1600, top: 40, bottom: 1000 }
    // Where it starts (bottom right): its top is 20 + 56 px over the panel's end, and 8 px clear of it.
    expect(orbRoom(panel, { right: 20, bottom: 20 }, view)).toBe(84)
    expect(orbRoom(panel, { right: 600, bottom: 20 }, view)).toBe(0)
    expect(orbRoom(panel, { right: 20, bottom: 400 }, view)).toBe(0)
    // The panel ends higher than the orb's place.
    expect(orbRoom({ ...panel, bottom: 600 }, { right: 20, bottom: 20 }, view)).toBe(0)
    // Never most of a low panel.
    expect(orbRoom({ ...panel, top: 910 }, { right: 20, bottom: 20 }, view)).toBe(0)
    expect(orbRoom(panel, null, view)).toBe(0)
  })
  it('a bar whose right end lies under it ends beside it', () => {
    const bar = { left: 0, right: 1600, top: 956, bottom: 1000 }
    expect(orbBeside(bar, { right: 20, bottom: 20 }, view)).toBe(84)
    expect(orbBeside(bar, { right: 20, bottom: 200 }, view)).toBe(0)
    expect(orbBeside(bar, { right: 900, bottom: 20 }, view)).toBe(0)
    expect(orbBeside(bar, null, view)).toBe(0)
  })
})

describe('scroll areas', () => {
  let dir = process.cwd()
  while (!existsSync(join(dir, 'apps/studio/src/styles.css')) && dirname(dir) !== dir) dir = dirname(dir)
  const css = readFileSync(join(dir, 'apps/studio/src/styles.css'), 'utf8')
  const rules = (sel: string) => [...css.matchAll(new RegExp(`(?:^|\\n)${sel.replace(/[.]/g, '\\.')}\\s*\\{([^}]*)\\}`, 'g'))].map((x) => x[1]).join(';')

  it('one shared rule gives the same block padding at both ends (plus room for something floating over the end)', () => {
    expect(rules('.scroll-area')).toMatch(/padding-block:\s*var\(--scroll-pad, 12px\) calc\(var\(--scroll-pad, 12px\) \+ var\(--scroll-end, 0px\)\)/)
  })

  it('the scrollers use it and set no block padding of their own', () => {
    const scrollers = ['.tab-body', '.chat-log', '.chat-external', '.settings-panel', '.store-main', '.conversation-list', '.whats-new-notes', '.code-view', '.record-sources', '.control-side', '.welcome-recent-list', '.dialog-body']
    for (const s of scrollers) {
      const r = rules(s)
      expect(r, s).not.toMatch(/(^|[;\s])padding:\s/)
      expect(r, s).not.toMatch(/padding-(top|bottom|block):/)
    }
    // The Generate form is not a second scroller inside the tab body.
    expect(rules('.generate')).not.toMatch(/overflow/)
  })

  it('the dialogs that can run long scroll a body between the title and the answers, not the whole dialog', () => {
    expect(rules('.dialog.licence-check')).not.toMatch(/overflow/)
    expect(rules('.dialog.record')).not.toMatch(/overflow/)
  })
})

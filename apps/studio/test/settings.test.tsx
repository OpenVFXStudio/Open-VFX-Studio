// Settings (File > Settings…, Ctrl+,): app preferences in one dialog, applied at once. Language and Theme so far.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, within } from '@testing-library/react'
import { ProjectBar } from '../src/panels/Layout'
import { useStudio } from '../src/store'

beforeEach(() => {
  localStorage.clear()
  vi.stubGlobal('fetch', async () => new Response(JSON.stringify({ projects: [] }), { status: 200 }))
  useStudio.setState({ theme: 'system', language: 'system', lang: 'en', project: null })
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
  useStudio.setState({ language: 'system', lang: 'en' })
})

const openSettings = () => {
  fireEvent.click(screen.getByRole('menuitem', { name: 'File' }))
  fireEvent.click(screen.getByRole('menuitem', { name: /Settings/ }))
  return screen.getByRole('dialog', { name: 'Settings' })
}

describe('Settings', () => {
  it('File ends with Settings… (Ctrl+,), and the theme is no longer in the menu', () => {
    render(<ProjectBar />)
    fireEvent.click(screen.getByRole('menuitem', { name: 'File' }))
    const menu = screen.getByRole('menu')
    expect(within(menu).getByRole('menuitem', { name: /Settings…/ }).textContent).toContain('Ctrl+,')
    expect(within(menu).queryAllByRole('menuitemradio')).toEqual([])
    expect(within(menu).queryByText('Theme')).toBeNull()
  })

  it('opens on General with the language choices, each language by its own name', () => {
    render(<ProjectBar />)
    const dialog = openSettings()
    expect(within(dialog).getByRole('tab', { name: 'General' }).getAttribute('aria-selected')).toBe('true')
    const group = within(dialog).getByRole('radiogroup', { name: 'Language' })
    expect(within(group).getAllByRole('radio').map((r) => [r.closest('label')!.textContent, (r as HTMLInputElement).checked])).toEqual([
      ['System (English)', true],
      ...['English', '한국어', '日本語', '简体中文', '繁體中文', 'Español', 'Português (Brasil)', 'Français', 'Deutsch'].map((name) => [name, false]),
    ])
  })

  it('switching to 한국어 applies at once, and the dialog itself turns Korean', () => {
    render(<ProjectBar />)
    const dialog = openSettings()
    fireEvent.click(within(dialog).getByRole('radio', { name: '한국어' }))
    expect(useStudio.getState().language).toBe('ko')
    // startLanguage is not running in this test: resolve as it would.
    act(() => useStudio.setState({ lang: 'ko' }))
    expect(screen.getByRole('dialog', { name: '설정' })).toBeTruthy()
    expect(screen.getByRole('menuitem', { name: '파일' })).toBeTruthy()
  })

  it('Appearance holds the theme: System, Dark, Light', () => {
    render(<ProjectBar />)
    const dialog = openSettings()
    fireEvent.click(within(dialog).getByRole('tab', { name: 'Appearance' }))
    const group = within(dialog).getByRole('radiogroup', { name: 'Theme' })
    expect(within(group).getAllByRole('radio').map((r) => (r as HTMLInputElement).checked)).toEqual([true, false, false])
    fireEvent.click(within(group).getByRole('radio', { name: 'Dark' }))
    expect(useStudio.getState().theme).toBe('dark')
  })

  it('Ctrl+, opens it; Escape and Close close it', () => {
    render(<ProjectBar />)
    fireEvent.keyDown(window, { key: ',', ctrlKey: true })
    const dialog = screen.getByRole('dialog', { name: 'Settings' })
    fireEvent.keyDown(dialog, { key: 'Escape' })
    expect(screen.queryByRole('dialog')).toBeNull()
    fireEvent.keyDown(window, { key: ',', ctrlKey: true })
    fireEvent.click(screen.getByRole('button', { name: 'Close' }))
    expect(screen.queryByRole('dialog')).toBeNull()
  })

  it('is listed in Help > Keyboard shortcuts', () => {
    render(<ProjectBar />)
    fireEvent.keyDown(window, { key: '?' })
    const dialog = screen.getByRole('dialog', { name: 'Keyboard shortcuts' })
    expect(within(dialog).getByText('Settings')).toBeTruthy()
    expect(within(dialog).getByText('Ctrl+,')).toBeTruthy()
  })

  it('Developer: the switch saves developerMode, shows DEV in the title bar, and offers Reload and Restart core', async () => {
    const calls: { method: string; url: string; body: any }[] = []
    let on = false
    vi.stubGlobal('fetch', async (url: string, init?: { method?: string; body?: string }) => {
      const u = String(url)
      const method = init?.method ?? 'GET'
      const body = init?.body ? JSON.parse(init.body) : null
      calls.push({ method, url: u, body })
      if (u === '/api/settings' && method === 'PUT') on = !!body.developerMode
      if (u === '/api/dev/info') return new Response(JSON.stringify({ developerMode: on, version: '0.0.0', sourceDir: 'C:/src/내 OVS' }), { status: 200 })
      return new Response(JSON.stringify({}), { status: 200 })
    })
    render(<ProjectBar />)
    expect(screen.queryByText('DEV')).toBeNull()
    const dialog = openSettings()
    fireEvent.click(within(dialog).getByRole('tab', { name: 'Developer' }))
    const box = within(dialog).getByRole('checkbox', { name: 'Developer mode' }) as HTMLInputElement
    expect(box.checked).toBe(false)
    fireEvent.click(box)
    await vi.waitFor(() => expect(calls.some((c) => c.method === 'PUT' && c.url === '/api/settings' && c.body.developerMode === true)).toBe(true))
    expect(await screen.findByText('DEV')).toBeTruthy()
    expect(await within(dialog).findByText('C:/src/내 OVS')).toBeTruthy()
    fireEvent.click(within(dialog).getByRole('button', { name: 'Restart core' }))
    await vi.waitFor(() => expect(calls.some((c) => c.method === 'POST' && c.url === '/api/dev/restart')).toBe(true))
    expect(within(dialog).getByRole('button', { name: 'Reload screen' })).toBeTruthy()
    useStudio.setState({ developer: null })
  })
})

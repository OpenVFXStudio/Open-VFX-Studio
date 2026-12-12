// The studio's small UI settings last across restarts: in the desktop app through the shell (the page's origin, and
// so its localStorage, changes every run), else localStorage.
import { afterEach, describe, expect, it, vi } from 'vitest'
import { readKept, writeKept } from '../src/kept'

afterEach(() => {
  delete (window as unknown as { ovsDesktop?: unknown }).ovsDesktop
  localStorage.clear()
})

describe('kept UI settings', () => {
  it('in the desktop app, reads what the shell kept and saves through it', () => {
    const set = vi.fn()
    ;(window as unknown as { ovsDesktop: unknown }).ovsDesktop = { shell: 'electron', uiPrefs: { 'ovs.previewVolume': '0.3' }, setUiPref: set }
    expect(readKept('ovs.previewVolume')).toBe('0.3')
    writeKept('ovs.previewVolume', '0.6')
    expect(set).toHaveBeenCalledWith('ovs.previewVolume', '0.6')
    expect(readKept('ovs.previewVolume')).toBe('0.6')
  })
  it('in a browser, localStorage', () => {
    writeKept('ovs.previewTools', 'closed')
    expect(readKept('ovs.previewTools')).toBe('closed')
    expect(readKept('ovs.nothing')).toBeNull()
  })
})

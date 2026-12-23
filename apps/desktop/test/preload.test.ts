// The studio's preload: no full screen of its own (the window maximizes as usual).
import { describe, expect, it, vi } from 'vitest'

const exposed: Record<string, any> = {}
vi.mock('electron', () => ({
  contextBridge: { exposeInMainWorld: (name: string, api: unknown) => (exposed[name] = api) },
  ipcRenderer: { sendSync: vi.fn(() => null), invoke: vi.fn(), send: vi.fn(), on: vi.fn(), removeListener: vi.fn() },
}))

describe('studio preload', () => {
  it('gives the page no full screen', async () => {
    await import('../src/preload.js')
    expect(exposed.ovsDesktop).toBeDefined()
    expect(exposed.ovsDesktop.fullScreen).toBeUndefined()
  })

  it('says which system it runs on, for a problem report', async () => {
    ;(process as { getSystemVersion?: () => string }).getSystemVersion = () => '10.0.26100'
    await import('../src/preload.js')
    expect(exposed.ovsDesktop.system()).toEqual({ platform: process.platform, version: '10.0.26100' })
  })
})

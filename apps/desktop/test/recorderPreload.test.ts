// The recorder window's preload gives its page the language the studio picked, as the studio's preload does, so the
// recording bar speaks the studio's language.
import { describe, expect, it, vi } from 'vitest'

const exposed: Record<string, any> = {}
const on = vi.fn()
const sendSync = vi.fn((channel: string) => (channel === 'ovs:language-pref' ? 'ko' : undefined))
vi.mock('electron', () => ({
  contextBridge: { exposeInMainWorld: (name: string, api: unknown) => (exposed[name] = api) },
  ipcRenderer: { sendSync, invoke: vi.fn(), send: vi.fn(), on, removeListener: vi.fn() },
}))

describe('recorder preload', () => {
  it('exposes the kept language choice to the recorder page', async () => {
    const { LANGUAGE_PREF_CHANNEL } = await import('../src/language.js')
    expect(LANGUAGE_PREF_CHANNEL).toBe('ovs:language-pref')
    await import('../src/recorderPreload.js')
    expect(sendSync).toHaveBeenCalledWith(LANGUAGE_PREF_CHANNEL)
    expect(exposed.ovsRecorder.languagePref).toBe('ko')
  })

  it("passes the studio's language to the page when the user changes it", async () => {
    const { RECORDER_LANGUAGE_CHANNEL } = await import('../src/language.js')
    await import('../src/recorderPreload.js')
    const got: unknown[] = []
    exposed.ovsRecorder.onLanguage((p: unknown) => got.push(p))
    const [channel, handler] = on.mock.calls.find(([c]) => c === RECORDER_LANGUAGE_CHANNEL)!
    expect(channel).toBe('ovs:rec-language')
    handler({}, 'en')
    expect(got).toEqual(['en'])
  })
})

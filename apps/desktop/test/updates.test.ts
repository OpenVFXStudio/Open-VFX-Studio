// In-app updates (spec: 2026-12-08-in-app-updates-design.md): the state the studio sees, the prefs, making room for the
// new core while an `ovs mcp` keeps the old one in use, and what's new after an update.
import { describe, expect, it } from 'vitest'
import { cleanupOldCore, nextState, parsePrefs, retireRunningCore, whatsNew, type CoreFs, type UpdateState } from '../src/updates.js'

describe('the update state', () => {
  it('follows the updater: checking, a new version downloading, ready', () => {
    let s: UpdateState = { kind: 'idle' }
    s = nextState(s, { type: 'checking-for-update' })
    expect(s).toEqual({ kind: 'checking' })
    s = nextState(s, { type: 'update-available', version: '0.2.0' })
    expect(s).toEqual({ kind: 'downloading', version: '0.2.0', percent: 0 })
    s = nextState(s, { type: 'download-progress', percent: 41.7 })
    expect(s).toEqual({ kind: 'downloading', version: '0.2.0', percent: 42 })
    s = nextState(s, { type: 'update-downloaded', version: '0.2.0' })
    expect(s).toEqual({ kind: 'ready', version: '0.2.0' })
  })

  it('up to date, and errors in words', () => {
    expect(nextState({ kind: 'checking' }, { type: 'update-not-available' })).toEqual({ kind: 'upToDate' })
    expect(nextState({ kind: 'checking' }, { type: 'error', message: 'net::ERR_INTERNET_DISCONNECTED' })).toEqual({ kind: 'error', message: 'net::ERR_INTERNET_DISCONNECTED' })
  })

  it('a version already downloaded stays ready while later checks run', () => {
    const ready: UpdateState = { kind: 'ready', version: '0.2.0' }
    expect(nextState(ready, { type: 'checking-for-update' })).toEqual(ready)
    expect(nextState(ready, { type: 'update-not-available' })).toEqual(ready)
    expect(nextState(ready, { type: 'error', message: 'offline' })).toEqual(ready)
  })
})

describe('the prefs', () => {
  it('check automatically, no betas, by default; anything unreadable is the default', () => {
    expect(parsePrefs(null)).toEqual({ auto: true, beta: false })
    expect(parsePrefs('nope')).toEqual({ auto: true, beta: false })
    expect(parsePrefs('{"auto":false,"beta":true}')).toEqual({ auto: false, beta: true })
    expect(parsePrefs('{"auto":"yes","beta":1}')).toEqual({ auto: true, beta: false })
  })
})

/** A folder of files; `locked` names files a running process holds (Windows: they can be renamed, not deleted). */
function fakeFs(files: string[], locked: string[] = []): CoreFs & { files: Set<string> } {
  const set = new Set(files)
  return {
    files: set,
    exists: (p) => set.has(p),
    rename: (a, b) => {
      if (!set.has(a)) throw new Error('ENOENT')
      set.delete(a)
      set.add(b)
      if (locked.includes(a)) locked.push(b)
    },
    remove: (p) => {
      if (locked.includes(p)) throw new Error('EBUSY')
      set.delete(p)
    },
  }
}

describe('making room for the new core', () => {
  it('renames the running ovs.exe so the installer can write the new one (an ovs mcp may hold it)', () => {
    const fs = fakeFs(['R/ovs.exe'], ['R/ovs.exe'])
    retireRunningCore('R', fs)
    expect([...fs.files]).toEqual(['R/ovs.exe.old'])
  })

  it('an older leftover goes first; a missing ovs.exe is fine', () => {
    const fs = fakeFs(['R/ovs.exe', 'R/ovs.exe.old'])
    retireRunningCore('R', fs)
    expect([...fs.files].sort()).toEqual(['R/ovs.exe.old'])
    expect(() => retireRunningCore('R', fakeFs([]))).not.toThrow()
  })

  it('a later start removes the leftover, or leaves it quietly while something still uses it', () => {
    const free = fakeFs(['R/ovs.exe', 'R/ovs.exe.old'])
    cleanupOldCore('R', free)
    expect([...free.files]).toEqual(['R/ovs.exe'])
    const busy = fakeFs(['R/ovs.exe', 'R/ovs.exe.old'], ['R/ovs.exe.old'])
    expect(() => cleanupOldCore('R', busy)).not.toThrow()
    expect(busy.files.has('R/ovs.exe.old')).toBe(true)
  })
})

describe("what's new", () => {
  it('shows the notes once, on the first start of the version they were saved for', () => {
    expect(whatsNew('0.2.0', { version: '0.2.0', notes: 'Faster scenes.' })).toEqual({ show: { version: '0.2.0', notes: 'Faster scenes.' }, keep: null })
    // Not this version yet (the update did not run) or nothing saved (a fresh install): nothing.
    expect(whatsNew('0.1.0', { version: '0.2.0', notes: 'x' })).toEqual({ show: null, keep: { version: '0.2.0', notes: 'x' } })
    expect(whatsNew('0.2.0', null)).toEqual({ show: null, keep: null })
  })
})

describe('release notes', () => {
  it('GitHub sends HTML: shown as plain text, lists kept as bullets', async () => {
    const { notesText } = await import('../src/updates.js')
    expect(notesText('<h2>What&#39;s new</h2><ul><li>Faster scenes</li><li>Conversations &amp; more</li></ul>')).toBe("What's new\n• Faster scenes\n• Conversations & more")
    expect(notesText([{ version: '0.2.0', note: '<p>One</p>' }, { version: '0.1.1', note: 'Two' }])).toBe('One\n\n\nTwo'.replace('\n\n\n', '\n\n'))
    expect(notesText(null)).toBe('')
  })
})

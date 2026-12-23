// In-app updates (spec: 2026-12-08-in-app-updates-design.md): the state the studio sees, the prefs, making room for the
// new core while an `ovs mcp` keeps the old one in use, and what's new after an update.
import { describe, expect, it } from 'vitest'
import { cleanupOldCore, downloadPage, installsItself, nextState, parsePrefs, restoreCore, retireRunningCore, whatsNew, type CoreFs, type UpdateState } from '../src/updates.js'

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

// macOS lets only an app with an Apple certificate replace itself: there OVS says that a version is out, no more.
describe('where the app cannot install by itself', () => {
  it('says a version is out, and downloads nothing', () => {
    expect([installsItself('win32'), installsItself('darwin')]).toEqual([true, false])
    expect(nextState({ kind: 'checking' }, { type: 'update-available', version: '0.3.0' }, false)).toEqual({ kind: 'available', version: '0.3.0' })
  })

  it('keeps saying so through later checks, until one finds another version or none', () => {
    const out: UpdateState = { kind: 'available', version: '0.3.0' }
    expect(nextState(out, { type: 'checking-for-update' }, false)).toEqual(out)
    expect(nextState(out, { type: 'error', message: 'offline' }, false)).toEqual(out)
    expect(nextState(out, { type: 'update-available', version: '0.3.1' }, false)).toEqual({ kind: 'available', version: '0.3.1' })
    expect(nextState(out, { type: 'update-not-available' }, false)).toEqual({ kind: 'upToDate' })
  })

  it('opens the page of that version, and only of a version', () => {
    expect(downloadPage({ kind: 'available', version: '0.3.0-beta.1' })).toBe('https://github.com/OpenVFXStudio/Open-VFX-Studio/releases/tag/v0.3.0-beta.1')
    expect(downloadPage({ kind: 'available', version: '../../evil' })).toBe('https://github.com/OpenVFXStudio/Open-VFX-Studio/releases')
    expect(downloadPage({ kind: 'idle' })).toBe(null)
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

/**
 * Files by path. A path's first part is its drive: a rename to another drive fails (as on Windows for a running file).
 * `locked` names files a running process holds: Windows lets them be renamed, also into another folder of the same
 * drive, and copied, but not deleted.
 */
function fakeFs(files: string[], locked: string[] = []): CoreFs & { files: Set<string> } {
  const set = new Set(files)
  const drive = (p: string) => p.split('/')[0]
  return {
    files: set,
    exists: (p) => set.has(p),
    rename: (a, b) => {
      if (!set.has(a)) throw new Error('ENOENT')
      if (drive(a) !== drive(b)) throw new Error('EXDEV')
      set.delete(a)
      set.add(b)
      if (locked.includes(a)) locked.push(b)
    },
    remove: (p) => {
      if (locked.includes(p)) throw new Error('EBUSY')
      set.delete(p)
    },
    copy: (a, b) => {
      if (!set.has(a)) throw new Error('ENOENT')
      set.add(b)
    },
    mkdir: () => undefined,
    list: (dir) => [...set].filter((p) => p.startsWith(`${dir}/`) && !p.slice(dir.length + 1).includes('/')).map((p) => p.slice(dir.length + 1)),
  }
}

const R = 'C:/OVS/resources'
const U = 'C:/Data/retired-core'

describe('making room for the new core', () => {
  it('moves the running ovs.exe out of the install folder (an ovs mcp may hold it), so the installer finds nothing in use there', () => {
    const fs = fakeFs([`${R}/ovs.exe`], [`${R}/ovs.exe`])
    expect(retireRunningCore(R, U, fs, '20261217-201500')).toBe(`${U}/ovs-20261217-201500.exe`)
    expect([...fs.files]).toEqual([`${U}/ovs-20261217-201500.exe`])
  })

  it('installed on another drive than the retired folder: renamed in place, as before', () => {
    const fs = fakeFs(['D:/OVS/resources/ovs.exe'], ['D:/OVS/resources/ovs.exe'])
    expect(retireRunningCore('D:/OVS/resources', U, fs, '1')).toBe('D:/OVS/resources/ovs.exe.old')
    expect([...fs.files]).toEqual(['D:/OVS/resources/ovs.exe.old'])
  })

  it('a leftover ovs.exe.old goes too: deleted when free, moved out while something still runs it', () => {
    const free = fakeFs([`${R}/ovs.exe`, `${R}/ovs.exe.old`])
    retireRunningCore(R, U, free, '2')
    expect([...free.files].sort()).toEqual([`${U}/ovs-2.exe`])
    const busy = fakeFs([`${R}/ovs.exe`, `${R}/ovs.exe.old`], [`${R}/ovs.exe.old`])
    retireRunningCore(R, U, busy, '3')
    expect([...busy.files].sort()).toEqual([`${U}/ovs-3-old.exe`, `${U}/ovs-3.exe`])
  })

  it('a missing ovs.exe is fine', () => {
    expect(retireRunningCore(R, U, fakeFs([]), '1')).toBeNull()
  })

  it('run again with ovs.exe already retired (another quit, another drive): the retired core is kept', () => {
    const fs = fakeFs(['D:/OVS/resources/ovs.exe'])
    retireRunningCore('D:/OVS/resources', U, fs, '1')
    expect(retireRunningCore('D:/OVS/resources', U, fs, '2')).toBeNull()
    expect([...fs.files]).toEqual(['D:/OVS/resources/ovs.exe.old'])
  })

  it('a later start removes retired cores once nothing uses them, quietly leaving the busy ones', () => {
    const fs = fakeFs([`${R}/ovs.exe`, `${R}/ovs.exe.old`, `${U}/ovs-1.exe`, `${U}/ovs-2.exe`, `${U}/notes.txt`], [`${U}/ovs-2.exe`])
    expect(() => cleanupOldCore(R, U, fs)).not.toThrow()
    expect([...fs.files].sort()).toEqual([`${U}/notes.txt`, `${U}/ovs-2.exe`, `${R}/ovs.exe`])
    expect(() => cleanupOldCore(R, U, fakeFs([]))).not.toThrow()
  })

  it('removes nothing while there is no ovs.exe (a retired core is then the only one left)', () => {
    const fs = fakeFs([`${R}/ovs.exe.old`, `${U}/ovs-1.exe`])
    cleanupOldCore(R, U, fs)
    expect([...fs.files]).toEqual([`${R}/ovs.exe.old`, `${U}/ovs-1.exe`])
  })
})

describe('an update that did not finish', () => {
  it('ovs.exe missing: the newest retired core is put back (moved out or renamed in place)', () => {
    const moved = fakeFs([`${U}/ovs-20261217-090000.exe`, `${U}/ovs-20261217-201500.exe`], [`${U}/ovs-20261217-201500.exe`])
    expect(restoreCore(R, U, moved)).toBe(true)
    expect(moved.files.has(`${R}/ovs.exe`)).toBe(true)
    const inPlace = fakeFs([`${R}/ovs.exe.old`])
    expect(restoreCore(R, U, inPlace)).toBe(true)
    expect(inPlace.files.has(`${R}/ovs.exe`)).toBe(true)
  })

  it('ovs.exe.old first: the core retired in place by this update (0.1.5, or another drive), not an older one', () => {
    const copied: string[] = []
    const fs = fakeFs([`${R}/ovs.exe.old`, `${U}/ovs-20261217-090000.exe`])
    const copy = fs.copy
    fs.copy = (a, b) => {
      copied.push(a)
      copy(a, b)
    }
    restoreCore(R, U, fs)
    expect(copied).toEqual([`${R}/ovs.exe.old`])
  })

  it('else the newest retired core: the one retired last', () => {
    const copied: string[] = []
    const fs = fakeFs([`${U}/ovs-20261217-090000.exe`, `${U}/ovs-20261217-201500.exe`, `${U}/ovs-20261217-201500-old.exe`])
    const copy = fs.copy
    fs.copy = (a, b) => {
      copied.push(a)
      copy(a, b)
    }
    restoreCore(R, U, fs)
    expect(copied).toEqual([`${U}/ovs-20261217-201500.exe`])
  })

  it('ovs.exe there, or nothing to put back: nothing changes', () => {
    const fine = fakeFs([`${R}/ovs.exe`, `${U}/ovs-1.exe`])
    expect(restoreCore(R, U, fine)).toBe(false)
    expect([...fine.files].sort()).toEqual([`${U}/ovs-1.exe`, `${R}/ovs.exe`])
    expect(restoreCore(R, U, fakeFs([]))).toBe(false)
  })
})

describe("what's new", () => {
  it('shows the notes once, on the first start of the version they were saved for', () => {
    expect(whatsNew('0.2.0', { version: '0.2.0', notes: 'Faster scenes.' })).toEqual({ show: { version: '0.2.0', notes: 'Faster scenes.' }, failed: null })
    // Nothing saved (a fresh install): nothing.
    expect(whatsNew('0.2.0', null)).toEqual({ show: null, failed: null })
  })

  it('notes saved for a newer version than this one: that update did not finish', () => {
    expect(whatsNew('0.1.5', { version: '0.1.6', notes: 'x' })).toEqual({ show: null, failed: '0.1.6' })
    expect(whatsNew('0.1.9', { version: '0.1.10', notes: 'x' })).toEqual({ show: null, failed: '0.1.10' })
    expect(whatsNew('0.2.0-beta.1', { version: '0.2.0', notes: 'x' })).toEqual({ show: null, failed: '0.2.0' })
    expect(whatsNew('0.2.0-beta.2', { version: '0.2.0-beta.10', notes: 'x' })).toEqual({ show: null, failed: '0.2.0-beta.10' })
    // An older version's notes (a newer OVS was installed by hand meanwhile): nothing to say.
    expect(whatsNew('0.2.0', { version: '0.1.6', notes: 'x' })).toEqual({ show: null, failed: null })
    expect(whatsNew('0.2.0', { version: '0.2.0-beta.3', notes: 'x' })).toEqual({ show: null, failed: null })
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

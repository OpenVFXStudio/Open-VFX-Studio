// An app opened from its disk image, or where a browser put it, runs from a place that is gone once it closes. OVS then
// asks to be moved to Applications and does not go on from there.
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { describe, expect, it } from 'vitest'
import { moveIn, passingPlace, type Conflict, type Mover } from '../src/rightPlace.js'

const EXE = 'Open VFX Studio.app/Contents/MacOS/Open VFX Studio'
const at = (dir: string, o: { platform?: NodeJS.Platform; packaged?: boolean; readOnly?: string[] } = {}) =>
  passingPlace({ platform: o.platform ?? 'darwin', packaged: o.packaged ?? true, execPath: `${dir}/${EXE}`, readOnly: (d) => (o.readOnly ?? []).includes(d) })

describe('passingPlace (a place that is gone once OVS closes)', () => {
  it('where macOS runs a downloaded app that nobody moved', () => {
    expect(at('/private/var/folders/sm/1_x/T/AppTranslocation/9FF3F0B7-9E06/d')).toBe(true)
  })

  it('the disk image itself; an own drive, which can be written, is no such place', () => {
    expect(at('/Volumes/Open VFX Studio', { readOnly: ['/Volumes/Open VFX Studio'] })).toBe(true)
    expect(at('/Volumes/SSD/Apps')).toBe(false)
  })

  it('a folder of their own choice opens as before', () => {
    for (const dir of ['/Applications', '/Users/me/Applications/OVS 0.2.0', '/Users/me/Downloads', '/Users/me/Volumes/x']) expect(at(dir), dir).toBe(false)
  })

  it('only the packaged app on a Mac', () => {
    const image = { readOnly: ['/Volumes/Open VFX Studio'] }
    expect(at('/Volumes/Open VFX Studio', { ...image, packaged: false })).toBe(false)
    for (const platform of ['win32', 'linux'] as const) {
      expect(at('/Volumes/Open VFX Studio', { ...image, platform })).toBe(false)
      expect(at('/x/AppTranslocation/y', { platform })).toBe(false)
    }
  })
})

describe('moveIn', () => {
  /** Plays the answers in turn and keeps what was shown. */
  function person(o: { answers: boolean[]; alone?: boolean[]; moves?: (boolean | Conflict | Error)[] }) {
    const seen: string[] = []
    const alone = [...(o.alone ?? [])]
    const moves = [...(o.moves ?? [true])]
    const answer = (what: string) => async () => (seen.push(what), o.answers.shift() ?? false)
    const m: Mover = {
      ask: answer('ask'),
      closeFirst: answer('close first'),
      failed: async () => void seen.push('failed'),
      alone: () => alone.shift() ?? true,
      move: (on) => {
        const r = moves.shift() ?? true
        seen.push('move')
        if (r instanceof Error) throw r
        return typeof r === 'boolean' ? r : on(r)
      },
    }
    return { m, seen }
  }

  it('asks, moves, and leaves the rest to the moved app', async () => {
    const p = person({ answers: [true] })
    expect(await moveIn(p.m)).toBe(true)
    expect(p.seen).toEqual(['ask', 'move'])
  })

  it('Quit: nothing is moved', async () => {
    const p = person({ answers: [false] })
    expect(await moveIn(p.m)).toBe(false)
    expect(p.seen).toEqual(['ask'])
  })

  it('an OVS already there is replaced', async () => {
    const p = person({ answers: [true], moves: ['exists'] })
    expect(await moveIn(p.m)).toBe(true)
    expect(p.seen).toEqual(['ask', 'move'])
  })

  it('one that runs is to be closed first, wherever it lies; then it goes on without asking again', async () => {
    const other = person({ answers: [true, true], alone: [false, true] })
    expect(await moveIn(other.m)).toBe(true)
    expect(other.seen).toEqual(['ask', 'close first', 'move'])
    const there = person({ answers: [true, true], moves: ['existsAndRunning', true] })
    expect(await moveIn(there.m)).toBe(true)
    expect(there.seen).toEqual(['ask', 'move', 'close first', 'move'])
    const tired = person({ answers: [true, false], alone: [false] })
    expect(await moveIn(tired.m)).toBe(false)
    expect(tired.seen).toEqual(['ask', 'close first'])
  })

  it('the password was not given: the question again', async () => {
    const p = person({ answers: [true, false], moves: [false] })
    expect(await moveIn(p.m)).toBe(false)
    expect(p.seen).toEqual(['ask', 'move', 'ask'])
  })

  it('moving fails: says to do it by hand', async () => {
    const p = person({ answers: [true], moves: [new Error('Failed to copy')] })
    expect(await moveIn(p.m)).toBe(false)
    expect(p.seen).toEqual(['ask', 'move', 'failed'])
  })
})

describe('main.ts', () => {
  const main = readFileSync(fileURLToPath(new URL('../src/main.ts', import.meta.url)), 'utf8')
  it('from such a place nothing of OVS starts: no lock that brings another OVS forward, no boot, so no app.json either', () => {
    expect(main).toMatch(/const first = smoke \|\| passing \|\| app\.requestSingleInstanceLock\(\)/)
    expect(main).toMatch(/\.then\(passing \? settle : boot\)/)
    expect(main.match(/writeAppFile\(/g)).toHaveLength(1)
  })

  it('a quit from outside (macOS shuts down) ends it although its question stands: left over without a window, the next start would only wake that one', () => {
    expect(main).toMatch(/if \(passing\) process\.kill\(process\.pid, 'SIGKILL'\)/)
  })
})

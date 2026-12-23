// The recorder's files: where they may go (only one folder under the project's media/recordings) and how the chunks
// and recording.json reach disk (in order, the manifest in the core's shape, a write error stops and keeps what was saved).
import { existsSync, mkdtempSync, readFileSync } from 'node:fs'
import { appendFile } from 'node:fs/promises'
import os from 'node:os'
import path from 'node:path'
import { describe, expect, it } from 'vitest'
import { MANIFEST, placementOf, recordingDir, SourceFiles, type Manifest } from '../src/recordingFiles.js'

const project = () => {
  const root = mkdtempSync(path.join(os.tmpdir(), 'ovs-rec-'))
  return path.join(root, '녹화 테스트 프로젝트')
}
const FOLDER = '2026-12-09_14-32-05'
const INFO = { id: 'rec-1', startedAt: 1_765_288_325_000, utcOffsetMin: 540 }
const manifest = (dir: string) => JSON.parse(readFileSync(path.join(dir, MANIFEST), 'utf8')) as Manifest
const bytes = (...b: number[]) => Uint8Array.from(b)

describe('recordingDir', () => {
  it('accepts one folder under media/recordings of a project with spaces and Korean', () => {
    const p = project()
    expect(recordingDir(p, `media/recordings/${FOLDER}`)).toBe(path.join(p, 'media', 'recordings', FOLDER))
    expect(recordingDir(p, `media/recordings/${FOLDER}-2`)).toBe(path.join(p, 'media', 'recordings', `${FOLDER}-2`))
  })

  it('refuses .., absolute paths, deeper or shallower paths and other folders', () => {
    const p = project()
    for (const rel of [
      'media/recordings/../x',
      'media/recordings/..',
      'media/recordings/.',
      'media/recordings/a/b',
      'media/recordings/a/../b',
      'media/recordings',
      'media/recordings/',
      'media/other/x',
      'media\\recordings\\x',
      'media/recordings/a\\..\\..\\b',
      '/media/recordings/x',
      'C:\\Users\\x',
      'C:/x',
      path.join(p, 'media', 'recordings', FOLDER),
      '',
    ]) {
      expect(recordingDir(p, rel), rel).toBeNull()
    }
    expect(recordingDir(p, 42 as unknown as string)).toBeNull()
  })

  it('refuses a project folder that is not absolute', () => {
    expect(recordingDir('relative/project', `media/recordings/${FOLDER}`)).toBeNull()
    expect(recordingDir('', `media/recordings/${FOLDER}`)).toBeNull()
  })
})

describe('SourceFiles', () => {
  const folder = () => {
    const dir = path.join(project(), 'media', 'recordings', FOLDER)
    return dir
  }

  it('a voice: the manifest says from which frame, when its first sound was made and when the timeline began', () => {
    const dir = folder()
    const f = new SourceFiles(dir, { ...INFO, ...placementOf({ sequence: 's1', timeline: true, voice: { at: 90 } }) })
    f.open('mic', 'mic.rec.webm', 'audio/webm;codecs=opus')
    expect(manifest(dir).voice).toEqual({ at: 90 })
    f.started('mic', 12.5, 5_000.5)
    expect(manifest(dir).sources[0]).toMatchObject({ startMs: 12.5, capturedAt: 5_000.5 })
    f.played({ at: 90, playedAt: 5_250 })
    expect(manifest(dir).voice).toEqual({ at: 90, playedAt: 5_250 })
    // Not a voice: nothing of it.
    const other = folder()
    const g = new SourceFiles(other, { ...INFO, ...placementOf({ timeline: true, voice: null }) })
    g.open('mic', 'mic.rec.webm', 'audio/webm;codecs=opus')
    g.started('mic', 1)
    g.played({ at: 1, playedAt: 2 })
    expect(manifest(other)).not.toHaveProperty('voice')
    expect(manifest(other).sources[0]).not.toHaveProperty('capturedAt')
  })

  it('writes the manifest in the core shape from the first open', () => {
    const dir = folder()
    const f = new SourceFiles(dir, INFO)
    f.open('screen', 'screen.rec.mkv', 'video/x-matroska;codecs=avc1')
    f.open('mic', 'mic.rec.webm', 'audio/webm;codecs=opus')
    expect(manifest(dir)).toEqual({
      version: 1,
      id: 'rec-1',
      state: 'recording',
      startedAt: INFO.startedAt,
      utcOffsetMin: 540,
      sources: [
        { kind: 'screen', file: 'screen.rec.mkv', mime: 'video/x-matroska;codecs=avc1', startMs: null, bytes: 0, endedEarly: false },
        { kind: 'mic', file: 'mic.rec.webm', mime: 'audio/webm;codecs=opus', startMs: null, bytes: 0, endedEarly: false },
      ],
    })
    expect(existsSync(path.join(dir, 'screen.rec.mkv'))).toBe(true)
    expect(existsSync(path.join(dir, `${MANIFEST}.tmp`))).toBe(false)
  })

  it('names the sequence it was started for and whether it goes on the timeline (recovery places it there)', () => {
    const dir = folder()
    const f = new SourceFiles(dir, { ...INFO, ...placementOf({ id: 'rec-1', sequence: 'seq 2', timeline: false }) })
    f.open('mic', 'mic.rec.webm', 'audio/webm;codecs=opus')
    expect(manifest(dir)).toMatchObject({ id: 'rec-1', sequence: 'seq 2', timeline: false })
    expect(placementOf(null)).toEqual({})
    expect(placementOf({ sequence: 7, timeline: 'yes' })).toEqual({})
  })

  it('appends chunks in order, even when they are not awaited one by one', async () => {
    const dir = folder()
    const f = new SourceFiles(dir, INFO)
    f.open('screen', 'screen.rec.mkv', 'video/webm;codecs=vp9')
    f.open('systemSound', 'sound.rec.webm', 'audio/webm;codecs=opus')
    const big = new Uint8Array(256 * 1024).fill(7)
    await Promise.all([f.append('screen', bytes(1, 2, 3)), f.append('systemSound', bytes(9)), f.append('screen', big), f.append('screen', bytes(4, 5))])
    const screen = readFileSync(path.join(dir, 'screen.rec.mkv'))
    expect(screen.length).toBe(3 + big.length + 2)
    expect([...screen.subarray(0, 3)]).toEqual([1, 2, 3])
    expect([...screen.subarray(screen.length - 2)]).toEqual([4, 5])
    expect([...readFileSync(path.join(dir, 'sound.rec.webm'))]).toEqual([9])
  })

  it('records each start time, updates bytes at most once a second, and ends stopped with endedEarly', async () => {
    const dir = folder()
    let now = 0
    const f = new SourceFiles(dir, INFO, { now: () => now })
    f.open('screen', 'screen.rec.mkv', 'video/webm;codecs=vp9')
    f.open('webcam', 'webcam.rec.webm', 'video/webm;codecs=vp9')
    f.started('screen', 1234.5)
    expect(manifest(dir).sources[0]).toMatchObject({ startMs: 1234.5, bytes: 0 })
    await f.append('screen', bytes(1, 2))
    now = 400
    await f.append('screen', bytes(3))
    expect(manifest(dir).sources[0]!.bytes).toBe(0) // not a second yet
    now = 1000
    await f.append('screen', bytes(4))
    expect(manifest(dir).sources[0]!.bytes).toBe(4)
    now = 1200
    await f.append('webcam', bytes(5, 6))
    expect(manifest(dir).sources[1]!.bytes).toBe(0)
    await f.finish({ webcam: true })
    const m = manifest(dir)
    expect(m.state).toBe('stopped')
    expect(m.sources).toEqual([
      { kind: 'screen', file: 'screen.rec.mkv', mime: 'video/webm;codecs=vp9', startMs: 1234.5, bytes: 4, endedEarly: false },
      { kind: 'webcam', file: 'webcam.rec.webm', mime: 'video/webm;codecs=vp9', startMs: null, bytes: 2, endedEarly: true },
    ])
    expect(existsSync(path.join(dir, `${MANIFEST}.tmp`))).toBe(false)
    await expect(f.append('screen', bytes(7))).rejects.toThrow()
  })

  it('a write error (disk full) rejects append, stops that file, and keeps what was saved', async () => {
    const dir = folder()
    let calls = 0
    const full = Object.assign(new Error('ENOSPC: no space left on device, write'), { code: 'ENOSPC' })
    const f = new SourceFiles(dir, INFO, {
      appendFile: async (p, data) => {
        calls++
        if (p.endsWith('screen.rec.mkv') && calls >= 3) throw full
        await appendFile(p, data)
      },
    })
    f.open('screen', 'screen.rec.mkv', 'video/webm;codecs=vp9')
    f.open('mic', 'mic.rec.webm', 'audio/webm;codecs=opus')
    await f.append('screen', bytes(1, 2, 3))
    await f.append('mic', bytes(8))
    await expect(f.append('screen', bytes(4, 5))).rejects.toMatchObject({ code: 'ENOSPC' })
    await expect(f.append('screen', bytes(6))).rejects.toMatchObject({ code: 'ENOSPC' })
    await f.finish({})
    const m = manifest(dir)
    expect(m.state).toBe('stopped')
    expect(m.sources.map((s) => [s.kind, s.bytes])).toEqual([
      ['screen', 3],
      ['mic', 1],
    ])
    expect([...readFileSync(path.join(dir, 'screen.rec.mkv'))]).toEqual([1, 2, 3])
  })

  it('openAll checks every source before it creates anything', () => {
    const dir = folder()
    const f = new SourceFiles(dir, INFO)
    expect(() =>
      f.openAll([
        { kind: 'screen', file: 'screen.rec.mkv', mime: 'video/webm' },
        { kind: 'mic', file: '../mic.rec.webm', mime: 'audio/webm' },
      ]),
    ).toThrow()
    expect(existsSync(dir)).toBe(false)
    expect(() =>
      f.openAll([
        { kind: 'mic', file: 'mic.rec.webm', mime: 'audio/webm' },
        { kind: 'mic', file: 'mic.rec.mkv', mime: 'audio/webm' },
      ]),
    ).toThrow()
    expect(existsSync(dir)).toBe(false)
    f.openAll([
      { kind: 'screen', file: 'screen.rec.mkv', mime: 'video/webm' },
      { kind: 'mic', file: 'mic.rec.webm', mime: 'audio/webm' },
    ])
    expect(manifest(dir).sources.map((s) => s.kind)).toEqual(['screen', 'mic'])
  })

  it('takes only <kind>.rec.<mkv|webm> names, one file per kind, and refuses unknown kinds', async () => {
    const dir = folder()
    const f = new SourceFiles(dir, INFO)
    f.open('screen', 'screen.rec.mkv', 'video/webm')
    expect(() => f.open('screen', 'screen.rec.webm', 'video/webm')).toThrow()
    for (const bad of ['../mic.rec.webm', 'a/mic.rec.webm', 'a\\mic.rec.webm', MANIFEST, `${MANIFEST}.tmp`, '', '..', 'mic.rec.exe', 'mic.rec.webm ', 'screen.rec.mkv', 'sound.rec.webm'])
      expect(() => f.open('mic', bad, 'audio/webm'), bad).toThrow()
    expect(() => f.open('systemSound', 'systemSound.rec.webm', 'audio/webm')).toThrow()
    f.open('systemSound', 'sound.rec.webm', 'audio/webm')
    expect(() => f.open('keyboard' as 'mic', 'keyboard.rec.webm', 'audio/webm')).toThrow()
    await expect(f.append('mic', bytes(1))).rejects.toThrow()
  })
})

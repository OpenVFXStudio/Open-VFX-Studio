// Packing OVS's own ffmpeg (ffmpeg.mjs): only the pinned build, whole, and never an installer without it.
import { createHash } from 'node:crypto'
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
// @ts-expect-error plain .mjs script
import { checkVersion, packFfmpeg, standIn } from '../ffmpeg.mjs'

const FILES = ['bin/ffmpeg.exe', 'bin/ffprobe.exe', 'LICENSE.txt', 'NOTICES.txt']
const hashes = (names: string[]) => Object.fromEntries(names.map((f) => [f, createHash('sha256').update(f).digest('hex')]))
const good = () => 'ffmpeg version 9-ovs1 Copyright\nconfiguration: --enable-version3'

let root = ''
let desktop = ''
let src = ''
const pin = (v: object) => writeFileSync(path.join(desktop, 'ffmpeg.json'), JSON.stringify(v))
const manifest = (v: object = {}, dir = src) => writeFileSync(path.join(dir, 'manifest.json'), JSON.stringify({ build: '9-ovs1', recipe: 'r1', platform: 'win32-x64', files: hashes(FILES), ...v }))
const pack = (version = good, env = {}): string => packFfmpeg({ root, desktop, platform: 'win32-x64', env, version })

beforeEach(() => {
  root = mkdtempSync(path.join(os.tmpdir(), 'ovs-pack 팩-'))
  desktop = path.join(root, 'apps', 'desktop')
  src = path.join(root, '.cache', 'ffmpeg', 'win32-x64')
  mkdirSync(path.join(src, 'bin'), { recursive: true })
  mkdirSync(desktop, { recursive: true })
  for (const f of FILES) writeFileSync(path.join(src, f), f)
  pin({ build: '9-ovs1', recipe: 'r1' })
  manifest()
})
afterEach(() => rmSync(root, { recursive: true, force: true }))

describe('packing ffmpeg', () => {
  it('copies the files of the build, libraries included, and nothing else that lies around', () => {
    writeFileSync(path.join(src, 'bin', 'ffplay.exe'), 'x')
    writeFileSync(path.join(src, 'bin', 'av.dll'), 'bin/av.dll')
    manifest({ files: hashes([...FILES, 'bin/av.dll']) })
    const old = path.join(desktop, 'build', 'ffmpeg', 'old.txt')
    mkdirSync(path.dirname(old), { recursive: true })
    writeFileSync(old, 'left from another build')
    const to = pack()
    for (const f of [...FILES, 'bin/av.dll']) expect(readFileSync(path.join(to, f), 'utf8')).toBe(f)
    expect(existsSync(path.join(to, 'bin', 'ffplay.exe'))).toBe(false)
    expect(existsSync(old)).toBe(false)
  })

  it.each(FILES)('stops when %s is changed, missing or not in the manifest', (f) => {
    writeFileSync(path.join(src, f), 'other')
    expect(() => pack()).toThrow(/not as it was built/)
    rmSync(path.join(src, f))
    expect(() => pack()).toThrow(/is missing/)
    manifest({ files: hashes(FILES.filter((x) => x !== f)) })
    expect(() => pack()).toThrow(`has no ${f}`)
  })

  it('stops when there is no build, one of another recipe, name or system, or nothing is pinned', () => {
    pin({ build: '9-ovs1', recipe: 'r2' })
    expect(() => pack()).toThrow(/its recipe is r1/)
    pin({ build: '9-ovs2', recipe: 'r1' })
    expect(() => pack()).toThrow(/its build is 9-ovs1/)
    pin({ build: '', recipe: '' })
    expect(() => pack()).toThrow(/pins no build/)
    manifest({ platform: 'linux-x64' })
    expect(() => pack()).toThrow(/built for linux-x64/)
    rmSync(src, { recursive: true })
    expect(() => pack()).toThrow(/Build ffmpeg first/)
  })

  // GitHub hands files from one machine to the next without their modes: 0.2.0's first release build stopped there on the Mac.
  it('on a Mac the two programs may be run, before the first one is', () => {
    const mac = ['bin/ffmpeg', 'bin/ffprobe', 'LICENSE.txt', 'NOTICES.txt']
    const from = path.join(root, '.cache', 'ffmpeg', 'darwin-arm64')
    mkdirSync(path.join(from, 'bin'), { recursive: true })
    for (const f of mac) writeFileSync(path.join(from, f), f)
    manifest({ platform: 'darwin-arm64', files: hashes(mac) }, from)
    const done: string[] = []
    const chmod = (f: string, mode: number) => void done.push(`${path.basename(f)} ${mode.toString(8)}`)
    const to = packFfmpeg({ root, desktop, platform: 'darwin-arm64', env: {}, chmod, version: (exe: string) => (done.push(`run ${path.basename(exe)}`), good()) })
    expect(done).toEqual(['ffmpeg 755', 'ffprobe 755', 'run ffmpeg'])
    expect(existsSync(path.join(to, 'bin', 'ffprobe'))).toBe(true)
  })

  it('never copies from or to outside the folder', () => {
    manifest({ files: hashes([...FILES, '../../ovs.exe']) })
    expect(() => pack()).toThrow(/outside its folder/)
  })

  it('stops when the program says it is another build, or a GPL or nonfree one', () => {
    expect(() => pack(() => 'ffmpeg version n8 Copyright')).toThrow(/another build/)
    expect(() => checkVersion('ffmpeg version n9 x\nconfiguration: --enable-gpl', 'n9')).toThrow(/--enable-gpl/)
    expect(() => checkVersion('ffmpeg version n9 x\nconfiguration: --enable-nonfree', 'n9')).toThrow(/--enable-nonfree/)
    expect(() => checkVersion('ffmpeg version n9 x\nconfiguration: --disable-gpl', 'n9')).not.toThrow()
  })

  it('a stand-in is packed on this computer only, never published', () => {
    const env = { OVS_FFMPEG_STANDIN: src }
    pin({ build: '', recipe: '' })
    expect(existsSync(pack(good, env))).toBe(true)
    expect(standIn({}, ['--publish', 'always'])).toBeUndefined()
    expect(standIn(env, ['--publish', 'never'])).toBe(src)
    for (const args of [['--publish', 'always'], ['--publish=always'], ['-p', 'onTag'], ['--publish']]) expect(() => standIn(env, args)).toThrow(/this computer only/)
    expect(() => standIn({ ...env, CI: 'true' }, [])).toThrow(/this computer only/)
  })
})

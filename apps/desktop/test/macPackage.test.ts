// The app for a Mac (package.mjs, mac.mjs): what it holds, that every program in it is signed, and what a release needs.
import { execFileSync } from 'node:child_process'
import { chmodSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { describe, expect, it } from 'vitest'
// @ts-expect-error plain .mjs without types
import { builderArgs, packOf } from '../args.mjs'
// @ts-expect-error plain .mjs without types
import { feedFile, feedText, machOs, UPDATES_FROM } from '../mac.mjs'
import { LPROJ, permissionFiles, permissionWords } from '../src/permissionWords'
import { resolveResources } from '../src/resources'
import { LANGS } from '../src/words'

const here = path.resolve(__dirname, '..')
const yml = readFileSync(path.join(here, 'electron-builder.yml'), 'utf8').replace(/\r\n/g, '\n')
/** A top-level part of electron-builder.yml. */
const part = (name: string) => new RegExp(`^${name}:\\n((?:(?:[ #].*)?\\n)+)`, 'm').exec(yml)?.[1] ?? ''
const tos = (s: string) => [...s.matchAll(/^\s+to: (\S+)\s*$/gm)].map((m) => m[1]!)

describe('what each system packs', () => {
  it('has one place for the differences', () => {
    expect(packOf('win32', 'x64')).toEqual({ flag: '--win', platform: 'win32-x64', esbuild: 'esbuild.exe', packed: 'esbuild.exe' })
    expect(packOf('darwin', 'arm64')).toEqual({ flag: '--mac', platform: 'darwin-arm64', esbuild: 'bin/esbuild', packed: 'esbuild' })
    expect(() => packOf('darwin', 'x64')).toThrow(/Apple/)
    expect(() => packOf('linux', 'x64')).toThrow(/Windows and Mac/)
  })

  it('electron-builder makes a folder on a Mac, from the Electron that is installed, and fetches nothing', () => {
    const args = builderArgs([], 'darwin') as string[]
    expect(args).toEqual(['--mac', '--config', 'electron-builder.yml', '-c.electronDist=node_modules/electron/dist', '--publish', 'never'])
    expect(builderArgs([])).toEqual(['--win', '--config', 'electron-builder.yml', '--publish', 'never'])
    expect(part('mac')).toMatch(/target: dir\n/)
  })

  it('unpacks that Electron first: installing the package does not, since 45', () => {
    const steps = readFileSync(path.join(here, 'package.mjs'), 'utf8')
    const at = (s: string) => {
      expect(steps, s).toContain(s)
      return steps.indexOf(s)
    }
    // Its maker's own installer, which holds the file against the checksums in the package.
    expect(at("resolve('electron/install.js')")).toBeLessThan(at('run(process.execPath, [builder, ...args], here)'))
  })

  it('each app has its own core and esbuild, and all the rest is shared', () => {
    const r = resolveResources({ packaged: true, resourcesPath: 'R', repoRoot: 'X', platform: 'darwin', arch: 'arm64' })
    const top = (p: string | undefined) => path.relative('R', p!).split(path.sep)[0]!
    const shared = tos(part('extraResources'))
    for (const p of [r.studioDist, r.sceneRuntime, r.chromeShell]) expect(shared).toContain(top(p))
    expect(shared.filter((n) => /ovs|esbuild/.test(n))).toEqual([])
    expect(tos(part('mac'))).toEqual(expect.arrayContaining([top(r.ovsBin), top(r.esbuild)]))
    expect(tos(part('win'))).toEqual(['ovs.exe', 'esbuild.exe'])
  })

  it('is signed by us alone, for Macs its parts run on', () => {
    // electron-builder would look for a certificate in the keychain of whoever builds.
    expect(part('mac')).toMatch(/identity: null\n/)
    // The oldest macOS of Electron 45 and Chrome.
    expect(part('mac')).toMatch(/minimumSystemVersion: '13\.0'\n/)
  })
})

describe('what macOS asks', () => {
  it('says why, in every language, as macOS reads it', () => {
    const files = permissionFiles() as Record<string, string>
    expect(Object.keys(LPROJ).sort()).toEqual([...LANGS].sort())
    for (const l of LANGS) {
      const text = files[`${LPROJ[l]}.lproj/InfoPlist.strings`]!
      for (const k of ['NSMicrophoneUsageDescription', 'NSCameraUsageDescription', 'NSAudioCaptureUsageDescription']) expect(text, l).toMatch(new RegExp(`^"${k}" = ".+";$`, 'm'))
      expect(text, l).toContain(permissionWords(l).microphone)
    }
    // And in the app itself, for any other language.
    for (const s of Object.values(permissionWords('en'))) expect(part('mac')).toContain(s)
  })
})

describe('every program in it', () => {
  it('is found by what it is, not by its name', () => {
    const dir = mkdtempSync(path.join(os.tmpdir(), 'ovs-macho-'))
    try {
      mkdirSync(path.join(dir, 'a b/한글'), { recursive: true })
      const put = (f: string, bytes: number[]) => writeFileSync(path.join(dir, f), Buffer.from([...bytes, 0, 0, 0, 0]))
      put('ovs', [0xcf, 0xfa, 0xed, 0xfe])
      put('a b/한글/lib.dylib', [0xca, 0xfe, 0xba, 0xbe])
      put('script.sh', [0x23, 0x21, 0x2f, 0x62])
      put('empty', [])
      expect((machOs(dir) as string[]).map((f) => path.relative(dir, f).replaceAll('\\', '/')).sort()).toEqual(['a b/한글/lib.dylib', 'ovs'])
    } finally {
      rmSync(dir, { recursive: true, force: true })
    }
  })

  it.runIf(process.platform === 'darwin')('has a signature that holds, and one changed after that is noticed', async () => {
    // @ts-expect-error plain .mjs without types
    const { checkSigned, signApp } = await import('../mac.mjs')
    const dir = mkdtempSync(path.join(os.tmpdir(), 'ovs-sign-'))
    try {
      const app = path.join(dir, 'Try 한글.app')
      mkdirSync(path.join(app, 'Contents/MacOS'), { recursive: true })
      mkdirSync(path.join(app, 'Contents/Resources'), { recursive: true })
      writeFileSync(path.join(app, 'Contents/Info.plist'), '<?xml version="1.0" encoding="UTF-8"?>\n<plist version="1.0"><dict><key>CFBundleExecutable</key><string>try</string><key>CFBundleIdentifier</key><string>studio.openvfx.try</string></dict></plist>')
      for (const f of ['Contents/MacOS/try', 'Contents/Resources/tool']) {
        // Thin and without a signature, as a build of ours could leave it.
        execFileSync('/usr/bin/lipo', ['/bin/echo', '-thin', 'arm64e', '-output', path.join(app, f)])
        chmodSync(path.join(app, f), 0o755)
        execFileSync('/usr/bin/codesign', ['--remove-signature', path.join(app, f)])
      }
      expect(() => checkSigned(app)).toThrow()
      signApp(app)
      expect(() => checkSigned(app)).not.toThrow()
      writeFileSync(path.join(app, 'Contents/Resources/later.txt'), 'x')
      expect(() => checkSigned(app)).toThrow()
    } finally {
      rmSync(dir, { recursive: true, force: true })
    }
  })
})

describe('the file the app looks for a newer version in', () => {
  it('is on the same page as the one for Windows', () => {
    // electron-builder writes this file for an installer only, not for a folder.
    expect(UPDATES_FROM.split('\n').filter(Boolean)).toEqual(part('publish').split('\n').filter((l) => /^  \w/.test(l)).map((l) => l.trim()))
  })

  it('is a beta’s own, and names the download with its hash and size', () => {
    expect([feedFile('0.2.0'), feedFile('0.3.0-beta.1')]).toEqual(['latest-mac.yml', 'beta-mac.yml'])
    expect(feedText({ version: '0.2.0', file: 'Open-VFX-Studio-0.2.0-arm64.dmg', sha512: 'abc=', size: 7, date: '2026-12-24T00:00:00.000Z' })).toBe(
      "version: 0.2.0\nfiles:\n  - url: Open-VFX-Studio-0.2.0-arm64.dmg\n    sha512: abc=\n    size: 7\npath: Open-VFX-Studio-0.2.0-arm64.dmg\nsha512: abc=\nreleaseDate: '2026-12-24T00:00:00.000Z'\n",
    )
  })
})

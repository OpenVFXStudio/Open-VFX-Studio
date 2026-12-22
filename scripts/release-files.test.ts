// What the publish job lets into a release (scripts/release-files.mjs).
import { spawnSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import path from 'node:path'
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
// @ts-expect-error plain .mjs without types
import { releaseFiles } from './release-files.mjs'

let dir: string
const exe = 'Open-VFX-Studio-Setup-0.2.0.exe'
const put = (name: string, text: string) => writeFileSync(path.join(dir, name), text)
const feed = (bytes: string, version = '0.2.0') => {
  const sha = createHash('sha512').update(bytes).digest('base64')
  return `version: ${version}\nfiles:\n  - url: ${exe}\n    sha512: ${sha}\n    size: ${bytes.length}\npath: ${exe}\nsha512: ${sha}\nreleaseDate: '2026-12-21T02:55:41.375Z'\n`
}
beforeEach(() => {
  dir = mkdtempSync(path.join(tmpdir(), 'ovs release '))
  put(exe, 'installer')
  put(`${exe}.blockmap`, 'map')
  put('latest.yml', feed('installer'))
})
afterEach(() => rmSync(dir, { recursive: true, force: true }))
const names = (o?: { source?: boolean }) => releaseFiles(dir, '0.2.0', o).map((f: string) => path.basename(f))

describe('the files of a release', () => {
  it('are the installer, its blockmap, latest.yml and ffmpeg’s source', () => {
    expect(names()).toEqual([exe, `${exe}.blockmap`, 'latest.yml'])
    expect(() => names({ source: true })).toThrow(/no ffmpeg's source/)
    put('ffmpeg-8.1.1-source.tar', 'src')
    expect(names({ source: true })).toEqual([exe, `${exe}.blockmap`, 'latest.yml', 'ffmpeg-8.1.1-source.tar'])
  })
  it('stop the release when one is missing or one too many is there', () => {
    put('extra.exe', 'x')
    expect(() => names()).toThrow(/should not: extra\.exe/)
    rmSync(path.join(dir, 'extra.exe'))
    rmSync(path.join(dir, `${exe}.blockmap`))
    expect(() => names()).toThrow(/no .*blockmap/)
  })
  it('stop the release when the check is asked for with a word it does not know', () => {
    const check = (...words: string[]) => spawnSync(process.execPath, [path.join(__dirname, 'release-files.mjs'), dir, '0.2.0', ...words], { encoding: 'utf8' })
    expect(check().status).toBe(0)
    expect(check('--with-sources').stderr).toMatch(/^usage:/)
    expect(check('--', '--with-source').stderr).toMatch(/^usage:/)
  })
  it('stop the release when latest.yml describes another installer or version', () => {
    put(exe, 'another!!')
    expect(() => names()).toThrow(/latest\.yml says sha512/)
    put(exe, 'installer')
    put('latest.yml', feed('installer', '0.1.9'))
    expect(() => names()).toThrow(/latest\.yml says version 0\.1\.9/)
  })
})

import { existsSync, mkdtempSync, readFileSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import path from 'node:path'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
// @ts-expect-error plain .mjs without types
import { get } from './sources.mjs'

/** zlib.net answered 200 with its host's "This page is currently unavailable" (2026-12-24), and the build ended there
 *  although the maker's second address had the file. */
describe('fetching a part', () => {
  let dir: string
  let asked: string[]
  beforeEach(() => {
    dir = mkdtempSync(path.join(tmpdir(), 'ovs-ffget-'))
    asked = []
  })
  afterEach(() => {
    vi.unstubAllGlobals()
    rmSync(dir, { recursive: true, force: true })
  })
  const serve = (by: Record<string, string>) =>
    vi.stubGlobal('fetch', async (u: string) => {
      asked.push(u)
      return { ok: true, status: 200, url: u, arrayBuffer: async () => new TextEncoder().encode(by[new URL(u).host]).buffer }
    })
  const right = (f: string) => {
    if (readFileSync(f, 'utf8') !== 'the part') throw new Error('not the pinned file')
  }

  it('goes to the second address when the first gives something else', async () => {
    serve({ 'maker.example': '<html>unavailable</html>', 'second.example': 'the part' })
    const file = path.join(dir, 'z', 'z-1.tar.xz')
    await get('https://maker.example/z-1.tar.xz', file, 'https://second.example/v1/', right)
    expect(readFileSync(file, 'utf8')).toBe('the part')
    expect(asked.at(-1)).toBe('https://second.example/v1/z-1.tar.xz')
  })
  it('says what each address gave and leaves no wrong file behind', async () => {
    serve({ 'maker.example': 'a', 'second.example': 'b' })
    const file = path.join(dir, 'z', 'z-1.tar.xz')
    await expect(get('https://maker.example/z-1.tar.xz', file, 'https://second.example/v1/', right)).rejects.toThrow(/maker\.example.*not the pinned file[^]*second\.example/)
    expect(existsSync(file)).toBe(false)
  })
})

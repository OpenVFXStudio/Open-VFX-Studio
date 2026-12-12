import { readFileSync } from 'node:fs'
import { mkdtemp, writeFile } from 'node:fs/promises'
import os from 'node:os'
import path from 'node:path'
import { describe, expect, it } from 'vitest'
import { fileURLToPath } from 'node:url'
import { chooseCore } from '../src/chooseCore.js'

async function sessionWith(content: string | null): Promise<string> {
  const dir = await mkdtemp(path.join(os.tmpdir(), 'ovs-desk-'))
  const file = path.join(dir, 'session.json')
  if (content !== null) await writeFile(file, content)
  return file
}
const live = JSON.stringify({ port: 47811, token: 't', pid: 4242 })
const V = '1.2.3'
const healthy = { ok: true, version: V }

describe('chooseCore', () => {
  it('reuses a live session whose health check passes', async () => {
    const seen: unknown[] = []
    const r = await chooseCore(await sessionWith(live), async (s) => (seen.push(s), healthy), V, () => true)
    expect(r).toEqual({ action: 'reuse', session: { port: 47811, token: 't', pid: 4242 } })
    expect(seen).toHaveLength(1)
  })
  it('starts a core when the pid is stale (health not even asked)', async () => {
    let asked = false
    const r = await chooseCore(await sessionWith(live), async () => ((asked = true), healthy), V, () => false)
    expect(r).toEqual({ action: 'start' })
    expect(asked).toBe(false)
  })
  it('starts a core when health fails or throws', async () => {
    const f = await sessionWith(live)
    expect(await chooseCore(f, async () => undefined, V, () => true)).toEqual({ action: 'start' })
    expect(await chooseCore(f, async () => { throw new Error('ECONNREFUSED') }, V, () => true)).toEqual({ action: 'start' })
  })
  it('starts a core when the session file is missing or junk', async () => {
    expect(await chooseCore(await sessionWith(null), async () => healthy, V, () => true)).toEqual({ action: 'start' })
    expect(await chooseCore(await sessionWith('{nope'), async () => healthy, V, () => true)).toEqual({ action: 'start' })
  })
  it('never reuses a core of another version, or one too old to report its version', async () => {
    const f = await sessionWith(JSON.stringify({ port: 47811, token: 't', pid: 4242, version: V }))
    expect(await chooseCore(f, async () => ({ ok: true, version: '1.2.2' }), V, () => true)).toEqual({ action: 'start' })
    expect(await chooseCore(f, async () => ({ ok: true }), V, () => true)).toEqual({ action: 'start' })
    expect(await chooseCore(f, async () => ({}), V, () => true)).toEqual({ action: 'start' })
    // the live answer decides, not what session.json claims
    expect(await chooseCore(await sessionWith(live), async () => healthy, V, () => true)).toMatchObject({ action: 'reuse' })
  })
  it('ships in lockstep with the core: the desktop version is the Rust workspace version', () => {
    const pkg = JSON.parse(readFileSync(fileURLToPath(new URL('../package.json', import.meta.url)), 'utf8')) as { version: string }
    const cargo = readFileSync(fileURLToPath(new URL('../../../Cargo.toml', import.meta.url)), 'utf8')
    const m = /\[workspace\.package\][^[]*?\nversion = "([^"]+)"/.exec(cargo.replace(/\r\n/g, '\n'))
    expect(m, '[workspace.package] version in Cargo.toml').not.toBeNull()
    expect(pkg.version).toBe(m![1])
  })
})

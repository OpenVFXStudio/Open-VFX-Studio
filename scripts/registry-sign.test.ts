import { createHash, generateKeyPairSync } from 'node:crypto'
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import path from 'node:path'
import { afterEach, describe, expect, it } from 'vitest'
// @ts-expect-error plain .mjs script
import { publicHex, verifyBytes, writeSigned } from './registry-sign.mjs'

const dirs: string[] = []
const tmp = () => {
  const d = mkdtempSync(path.join(tmpdir(), 'ovs-reg-'))
  dirs.push(d)
  return d
}
afterEach(() => dirs.splice(0).forEach((d) => rmSync(d, { recursive: true, force: true })))

describe('registry signing', () => {
  it('lists each recipe file with its SHA-256, signs the exact index bytes, and copies the files', () => {
    const src = tmp()
    mkdirSync(path.join(src, 'a'))
    writeFileSync(path.join(src, 'a', 'recipe.json'), '{"id":"a"}')
    writeFileSync(path.join(src, 'a', 'adapter.py'), 'print(1)\n')
    mkdirSync(path.join(src, 'not-a-recipe'))
    const pem = generateKeyPairSync('ed25519').privateKey.export({ type: 'pkcs8', format: 'pem' }) as string
    const out = tmp()
    const index = writeSigned(src, out, pem, '2026-12-07T00:00:00Z')
    expect(index.recipes.map((r: { id: string }) => r.id)).toEqual(['a'])
    expect(index.recipes[0].files[0]).toEqual({ path: 'recipe.json', sha256: createHash('sha256').update('{"id":"a"}').digest('hex') })
    const bytes = readFileSync(path.join(out, 'index.json'))
    const sig = readFileSync(path.join(out, 'index.json.sig'), 'utf8').trim()
    expect(verifyBytes(bytes, sig, pem)).toBe(true)
    expect(verifyBytes(Buffer.concat([bytes, Buffer.from(' ')]), sig, pem)).toBe(false)
    expect(readFileSync(path.join(out, 'a', 'adapter.py'), 'utf8')).toBe('print(1)\n')
    expect(publicHex(pem)).toMatch(/^[0-9a-f]{64}$/)
    // Without add-ons or blocked hashes the index has neither field (the app then leaves its own alone).
    expect(index.addons).toBeUndefined()
    expect(index.blocked).toBeUndefined()
  })

  it('lists the verified add-ons and the blocked hashes in the signed index and copies the add-on files', () => {
    const src = tmp()
    mkdirSync(path.join(src, 'a'))
    writeFileSync(path.join(src, 'a', 'recipe.json'), '{"id":"a"}')
    const addons = tmp()
    writeFileSync(path.join(addons, 'lcm.json'), '{"id":"lcm"}')
    writeFileSync(path.join(addons, 'pixel.json'), '{"id":"pixel"}')
    writeFileSync(path.join(addons, 'README.md'), 'not an entry')
    const bad = 'AB'.repeat(32)
    writeFileSync(path.join(addons, 'blocked.json'), JSON.stringify([{ sha256: bad, why: 'a pickle' }]))
    const pem = generateKeyPairSync('ed25519').privateKey.export({ type: 'pkcs8', format: 'pem' }) as string
    const out = tmp()
    const index = writeSigned(src, out, pem, '2026-12-10T00:00:00Z', {
      addonsDir: addons,
      blockedFile: path.join(addons, 'blocked.json'),
    })
    expect(index.addons).toEqual([
      { id: 'lcm', files: [{ path: 'lcm.json', sha256: createHash('sha256').update('{"id":"lcm"}').digest('hex') }] },
      { id: 'pixel', files: [{ path: 'pixel.json', sha256: createHash('sha256').update('{"id":"pixel"}').digest('hex') }] },
    ])
    expect(index.blocked).toEqual([{ sha256: bad.toLowerCase(), why: 'a pickle' }])
    expect(readFileSync(path.join(out, 'addons', 'pixel.json'), 'utf8')).toBe('{"id":"pixel"}')
    expect(existsSync(path.join(out, 'addons', 'blocked.json'))).toBe(false)
    const bytes = readFileSync(path.join(out, 'index.json'))
    expect(JSON.parse(bytes.toString()).addons).toHaveLength(2)
    expect(verifyBytes(bytes, readFileSync(path.join(out, 'index.json.sig'), 'utf8').trim(), pem)).toBe(true)
  })

  it('refuses a blocked hash that is not a SHA-256', () => {
    const src = tmp()
    const f = path.join(tmp(), 'blocked.json')
    writeFileSync(f, JSON.stringify([{ sha256: 'abc', why: 'x' }]))
    const pem = generateKeyPairSync('ed25519').privateKey.export({ type: 'pkcs8', format: 'pem' }) as string
    expect(() => writeSigned(src, tmp(), pem, 't', { blockedFile: f })).toThrow(/bad sha256/)
  })
})

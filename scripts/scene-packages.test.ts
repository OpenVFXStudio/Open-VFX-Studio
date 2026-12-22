// What `install_scene_package` gives to Node (crates/ovs-core/src/scene_packages.cjs), run with this Node's own npm
// against a registry of the test's: nothing is downloaded.
import { execFile, execFileSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import fs from 'node:fs'
import http from 'node:http'
import type { AddressInfo } from 'node:net'
import os from 'node:os'
import path from 'node:path'
import { afterAll, beforeAll, describe, expect, it } from 'vitest'

const script = fs.readFileSync(path.join(__dirname, '../crates/ovs-core/src/scene_packages.cjs'), 'utf8')
const bin = path.dirname(process.execPath)
const npm = [path.join(bin, 'node_modules/npm'), path.join(bin, '../lib/node_modules/npm')].find((d) => fs.existsSync(d))

type Pkg = { version: string; dependencies?: Record<string, string>; scripts?: Record<string, string> }
const packages: Record<string, Pkg[]> = {
  charts: [
    { version: '1.0.0' },
    { version: '1.2.0', dependencies: { helper: '^1.0.0' }, scripts: { postinstall: 'node -e "require(\'fs\').writeFileSync(\'ran\', \'\')"' } },
  ],
  helper: [{ version: '1.0.5' }],
  'from-elsewhere': [{ version: '1.0.0', dependencies: { evil: 'https://example.invalid/evil.tgz' } }],
}

// (npm starts anew for each question, which a busy PC makes slow.)
describe.skipIf(!npm)('the npm script of install_scene_package', { timeout: 60_000 }, () => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'ovs-npm-test-'))
  let server: http.Server, registry: string
  const tarballs: Record<string, Buffer> = {}

  beforeAll(async () => {
    for (const [name, versions] of Object.entries(packages)) {
      for (const p of versions) {
        const dir = path.join(root, 'made', `${name}-${p.version}`)
        fs.mkdirSync(path.join(dir, 'package'), { recursive: true })
        fs.writeFileSync(path.join(dir, 'package/package.json'), JSON.stringify({ name, ...p }))
        execFileSync('tar', ['-czf', 'p.tgz', 'package'], { cwd: dir })
        tarballs[`/${name}/-/${name}-${p.version}.tgz`] = fs.readFileSync(path.join(dir, 'p.tgz'))
      }
    }
    server = http.createServer((req, res) => {
      const url = req.url!
      if (tarballs[url]) return res.end(tarballs[url])
      const versions = packages[url.slice(1)]
      if (!versions) return res.writeHead(404).end('{}')
      const all = versions.map((p) => {
        const at = `/${url.slice(1)}/-/${url.slice(1)}-${p.version}.tgz`
        const integrity = `sha512-${createHash('sha512').update(tarballs[at]!).digest('base64')}`
        return [p.version, { name: url.slice(1), ...p, hasInstallScript: !!p.scripts, dist: { tarball: registry.slice(0, -1) + at, integrity }, _npmUser: { name: 'goodboy' } }]
      })
      res.setHeader('content-type', 'application/json')
      res.end(JSON.stringify({ name: url.slice(1), 'dist-tags': { latest: versions.at(-1)!.version }, versions: Object.fromEntries(all) }))
    })
    await new Promise<void>((r) => server.listen(0, '127.0.0.1', r))
    registry = `http://127.0.0.1:${(server.address() as AddressInfo).port}/`
  })
  afterAll(() => {
    server.close()
    fs.rmSync(root, { recursive: true, force: true })
  })

  const run = (mode: string, spec: string, dir: string) =>
    new Promise<{ code: number; out: string; err: string }>((done) => {
      fs.mkdirSync(dir, { recursive: true })
      execFile(process.execPath, ['-e', script, npm!, mode, spec, dir, path.join(root, 'cache'), registry], { cwd: dir }, (e, out, err) =>
        done({ code: e ? Number(e.code) : 0, out, err }))
    })

  it('says the exact version, who published it and how many packages come along', async () => {
    const dir = path.join(root, 'empty')
    expect(JSON.parse((await run('look', 'charts@latest', dir)).out)).toEqual({ version: '1.2.0', publisher: 'goodboy', along: 1 })
    expect(JSON.parse((await run('look', 'charts@<1.1', dir)).out)).toEqual({ version: '1.0.0', publisher: 'goodboy', along: 0 })
    expect(fs.readdirSync(dir)).toEqual([])
    expect((await run('look', 'nothing@latest', dir)).err).toContain('npm has no package nothing@latest')
    expect((await run('look', 'charts@9', dir)).err).toContain('npm has no version charts@9')
    const other = await run('look', 'from-elsewhere@latest', dir)
    expect(other.code).toBe(1)
    expect(other.out).toBe('')
  })

  it("installs exactly that version, reads no .npmrc of the project's and runs no script of a package", async () => {
    const dir = path.join(root, 'project')
    fs.mkdirSync(dir)
    fs.writeFileSync(path.join(dir, 'package.json'), '{\n  "private": true\n}\n')
    fs.writeFileSync(path.join(dir, '.npmrc'), 'registry=http://127.0.0.1:9/\nignore-scripts=false\n')
    const r = await run('install', 'charts@1.2.0', dir)
    expect(r.err).toBe('')
    expect(r.code).toBe(0)
    const read = (p: string) => JSON.parse(fs.readFileSync(path.join(dir, p), 'utf8'))
    expect(read('package.json')).toEqual({ private: true, dependencies: { charts: '1.2.0' } })
    expect(read('node_modules/charts/package.json').version).toBe('1.2.0')
    expect(read('node_modules/helper/package.json').version).toBe('1.0.5')
    expect(fs.existsSync(path.join(dir, 'node_modules/charts/ran'))).toBe(false)
  })
})

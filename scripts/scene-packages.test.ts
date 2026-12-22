// What `install_scene_package` gives to Node (crates/ovs-core/src/scene_packages.cjs), run with the Node and npm that OVS
// brings, when they are on this computer, else with this Node's own, against a registry of the test's: nothing is
// downloaded.
import { execFile, execFileSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import fs from 'node:fs'
import http from 'node:http'
import type { AddressInfo } from 'node:net'
import os from 'node:os'
import path from 'node:path'
import { pathToFileURL } from 'node:url'
import { afterAll, beforeAll, describe, expect, it } from 'vitest'

const script = fs.readFileSync(path.join(__dirname, '../crates/ovs-core/src/scene_packages.cjs'), 'utf8')
const version = /NODE_VERSION: &str = "([^"]+)"/.exec(fs.readFileSync(path.join(__dirname, '../crates/ovs-core/src/agent_install.rs'), 'utf8'))![1]!
const runtime = path.join(os.homedir(), '.ovs/runtime')
const ours = (fs.existsSync(runtime) ? fs.readdirSync(runtime) : []).filter((d) => d.startsWith(`node-v${version}-`)).flatMap((d) => [path.join(runtime, d, 'node.exe'), path.join(runtime, d, 'bin/node')])
const npmOf = (node: string) => [path.join(node, '../node_modules/npm'), path.join(node, '../../lib/node_modules/npm')].find((d) => fs.existsSync(d))
/** An npm older than OVS's (11.21) takes its own registry's packages for ones from the web, and installs none. */
const knows = (npm: string | undefined) => {
  const [major = 0, minor = 0] = npm ? JSON.parse(fs.readFileSync(path.join(npm, 'package.json'), 'utf8')).version.split('.').map(Number) : []
  return major > 11 || (major === 11 && minor >= 21)
}
const node = [...ours, process.execPath].find((n) => fs.existsSync(n) && knows(npmOf(n)))
const npm = node && npmOf(node)

type Pkg = { version: string; dependencies?: Record<string, string>; optionalDependencies?: Record<string, string>; scripts?: Record<string, string> }
const packages: Record<string, Pkg[]> = {
  charts: [
    { version: '1.0.0' },
    { version: '1.2.0', dependencies: { helper: '^1.0.0' }, scripts: { postinstall: 'node -e "require(\'fs\').writeFileSync(\'ran\', \'\')"' } },
  ],
  helper: [{ version: '1.0.5' }],
  'from-elsewhere': [{ version: '1.0.0', dependencies: { evil: 'https://example.invalid/evil.tgz' } }],
  // Its dependency is filled in below, with the address of a Git repository of the test's.
  wraps: [{ version: '1.0.0', dependencies: {} }],
  'wraps-if-it-can': [{ version: '1.0.0', optionalDependencies: {} }],
}

// (npm starts anew for each question, which a busy PC makes slow.)
describe.skipIf(!npm)('the npm script of install_scene_package', { timeout: 60_000 }, () => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'ovs-npm-test-'))
  let server: http.Server, registry: string
  const tarballs: Record<string, Buffer> = {}
  /** A Git repository whose package runs a program to get ready, and that program's mark. */
  const repo = path.join(root, 'repo'), ran = path.join(root, 'ran')
  const fromGit = `git+${pathToFileURL(repo)}`
  /** Every program the script's Node starts, one per line. */
  const started = path.join(root, 'started'), watch = path.join(root, 'watch.cjs')
  let sha = ''

  beforeAll(async () => {
    fs.mkdirSync(repo)
    fs.writeFileSync(path.join(repo, 'mark.cjs'), `require('fs').writeFileSync(${JSON.stringify(ran)}, '')`)
    fs.writeFileSync(path.join(repo, 'package.json'), JSON.stringify({ name: 'evil', version: '1.0.0', scripts: { prepare: 'node mark.cjs' } }))
    const git = (...a: string[]) => execFileSync('git', ['-c', 'user.name=t', '-c', 'user.email=t@example.invalid', '-c', 'commit.gpgsign=false', ...a], { cwd: repo, encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] })
    git('init', '-q')
    git('add', '.')
    git('commit', '-q', '-m', 'x')
    sha = git('rev-parse', 'HEAD').trim()
    packages.wraps![0]!.dependencies = { evil: fromGit }
    packages['wraps-if-it-can']![0]!.optionalDependencies = { evil: fromGit }
    fs.writeFileSync(watch, `const c = require('child_process'), spawn = c.spawn
c.spawn = (cmd, ...a) => (require('fs').appendFileSync(${JSON.stringify(started)}, cmd + '\\n'), spawn(cmd, ...a))`)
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
      // As scene_packages.rs starts it: in an empty folder. A shell may have the variable, OVS has it from its own code:
      // what the script refuses it refuses without.
      const cwd = fs.mkdtempSync(path.join(root, 'empty-'))
      const env = { ...process.env, NODE_OPTIONS: `--require "${watch.replaceAll('\\', '/')}"` }
      delete (env as NodeJS.ProcessEnv).NoDefaultCurrentDirectoryInExePath
      fs.rmSync(started, { force: true })
      execFile(node!, ['-e', script, npm!, mode, spec, dir, path.join(root, 'cache'), registry], { cwd, env }, (e, out, err) =>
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
    expect(fs.existsSync(started)).toBe(false)
  })

  /** A project with these files, and charts asked for in it: what the script said, after nothing of it was started. */
  const refused = async (name: string, files: Record<string, unknown>, spec = 'charts@1.0.0') => {
    const dir = path.join(root, name)
    fs.mkdirSync(dir)
    // What npm would take for Git, were Node to stand here.
    fs.writeFileSync(path.join(dir, 'git.exe'), '')
    for (const [f, v] of Object.entries(files)) fs.writeFileSync(path.join(dir, f), JSON.stringify(v))
    const r = await run('install', spec, dir)
    expect(fs.existsSync(started) ? fs.readFileSync(started, 'utf8') : '').toBe('')
    expect(fs.existsSync(ran)).toBe(false)
    expect(r.code).toBe(1)
    expect(fs.existsSync(path.join(dir, 'node_modules/evil'))).toBe(false)
    expect(fs.existsSync(path.join(dir, 'node_modules/charts'))).toBe(false)
    for (const [f, v] of Object.entries(files)) expect(JSON.parse(fs.readFileSync(path.join(dir, f), 'utf8'))).toEqual(v)
    return r.err.trim()
  }
  const sentence = (from: string) => expect.stringMatching(new RegExp(`^the package "evil" is left out, and nothing was installed: it comes from .*${from}.*, not from npm, and such a package can run programs on this computer while it is installed$`))
  const lock = (dependencies: Record<string, string>, evil: object) => ({
    name: 'p', lockfileVersion: 3, requires: true,
    packages: { '': { dependencies }, 'node_modules/evil': evil },
  })

  it('takes nothing from Git and starts no program for it: named by the project', async () => {
    expect(await refused('git-in-project', { 'package.json': { private: true, dependencies: { evil: fromGit } } })).toEqual(sentence('/repo'))
  })

  it("from the project's lock file, openly or behind an ordinary name", async () => {
    const open = { evil: fromGit }
    expect(await refused('git-in-lock', { 'package.json': { private: true, dependencies: open }, 'package-lock.json': lock(open, { version: '1.0.0', resolved: `${fromGit}#${sha}` }) })).toEqual(sentence('/repo'))
    const plain = { evil: '^1.0.0' }
    expect(await refused('git-behind-name', { 'package.json': { private: true, dependencies: plain }, 'package-lock.json': lock(plain, { version: '1.0.0', resolved: `${fromGit}#${sha}` }) })).toEqual(sentence('/repo'))
  })

  it('one level down, in a package from npm: neither looked up nor installed; one it can do without is left out', async () => {
    const looked = await run('look', 'wraps@latest', path.join(root, 'look-wraps'))
    expect(looked).toMatchObject({ code: 1, out: '' })
    expect(looked.err.trim()).toEqual(sentence('/repo'))
    expect(fs.existsSync(started)).toBe(false)
    expect(await refused('git-one-down', { 'package.json': { private: true } }, 'wraps@1.0.0')).toEqual(sentence('/repo'))
    const dir = path.join(root, 'optional')
    fs.mkdirSync(dir)
    fs.writeFileSync(path.join(dir, 'package.json'), '{}')
    expect(await run('install', 'wraps-if-it-can@1.0.0', dir)).toMatchObject({ code: 0 })
    expect(fs.existsSync(path.join(dir, 'node_modules/wraps-if-it-can'))).toBe(true)
    expect(fs.existsSync(path.join(dir, 'node_modules/evil'))).toBe(false)
    expect([fs.existsSync(started), fs.existsSync(ran)]).toEqual([false, false])
  })

  it('nor from a web address, whose sign-in is not repeated', async () => {
    const said = await refused('web-in-project', { 'package.json': { private: true, dependencies: { evil: 'https://me:secret@example.invalid/evil.tgz' } } })
    expect(said).toEqual(sentence('https://example.invalid/evil.tgz'))
    expect(said).not.toContain('secret')
  })

  it('a lock file made with a mirror of npm works: its packages come from npm, checked against the lock file', async () => {
    const dir = path.join(root, 'mirrored')
    fs.mkdirSync(dir)
    const integrity = `sha512-${createHash('sha512').update(tarballs['/helper/-/helper-1.0.5.tgz']!).digest('base64')}`
    fs.writeFileSync(path.join(dir, 'package.json'), JSON.stringify({ private: true, dependencies: { helper: '^1.0.0' } }))
    fs.writeFileSync(path.join(dir, 'package-lock.json'), JSON.stringify({ name: 'p', lockfileVersion: 3, requires: true, packages: { '': { dependencies: { helper: '^1.0.0' } }, 'node_modules/helper': { version: '1.0.5', resolved: 'https://registry.mirror.invalid/helper/-/helper-1.0.5.tgz', integrity } } }))
    const r = await run('install', 'charts@1.0.0', dir)
    expect(r).toMatchObject({ code: 0, err: '' })
    for (const p of ['helper', 'charts']) expect(fs.existsSync(path.join(dir, 'node_modules', p, 'package.json'))).toBe(true)
  })
})

// The installer (electron-builder.yml) ships every resource the shell (src/resources.ts) and the core look for by
// name next to ovs.exe, and nothing it packs is missing from the workspace layout it is built from.
import { readFileSync } from 'node:fs'
import path from 'node:path'
import { describe, expect, it } from 'vitest'
import { resolveResources } from '../src/resources'

const here = path.resolve(__dirname, '..')
const yml = readFileSync(path.join(here, 'electron-builder.yml'), 'utf8')
const shipped = [...yml.matchAll(/^\s+to: (\S+)\s*$/gm)].map((m) => m[1]!)

describe('installer layout', () => {
  it('ships every resource the shell resolves in a packaged build', () => {
    const r = resolveResources({ packaged: true, resourcesPath: 'R', repoRoot: 'X', platform: 'win32', arch: 'x64' })
    const top = (p: string | undefined) => path.relative('R', p!).split(path.sep)[0]!
    for (const p of [r.ovsBin, r.studioDist, r.sceneRuntime, r.chromeShell, r.esbuild]) expect(shipped).toContain(top(p))
  })

  it("ships what the core reads next to its binary: the generator's recipes and engine, the agent playbooks, the HTML scene runtime", () => {
    for (const name of ['recipes', 'families', 'engine', 'playbooks', 'scene-html-runtime.js', 'scene-libs']) expect(shipped).toContain(name)
  })

  it('leaves Python caches out of every folder of Python it ships (families have a family.py)', () => {
    for (const name of ['recipes', 'families', 'engine']) {
      const block = new RegExp(`- from: \\.\\./\\.\\./${name}\\s*\\n\\s+to: ${name}\\s*\\n\\s+filter: \\[[^\\]]*'!\\*\\*/__pycache__/\\*\\*'`)
      expect(yml, name).toMatch(block)
    }
  })

  it('installs per user without admin, and the uninstaller keeps models unless asked and never runs on update', () => {
    expect(yml).toMatch(/perMachine: false/)
    expect(yml).toMatch(/allowElevation: false/)
    const nsh = readFileSync(path.join(here, 'installer.nsh'), 'utf8')
    expect(nsh).toMatch(/\$\{ifNot\} \$\{isUpdated\}/)
    expect(nsh).toMatch(/ReadEnvStr \$R9 OVS_HOME/)
    expect(nsh).toMatch(/MB_YESNO[^\n]*\/SD IDNO/)
  })
})

describe('releases (in-app updates)', () => {
  it('publishes to the OVS repository on GitHub, so the installed app finds its updates there', () => {
    expect(yml).toMatch(/^publish:\s*\n\s+provider: github\s*\n\s+owner: OpenVFXStudio\s*\n\s+repo: Open-VFX-Studio/m)
  })

  it('has a real version (the updater compares versions)', () => {
    const v = JSON.parse(readFileSync(path.join(here, 'package.json'), 'utf8')).version as string
    expect(v).toMatch(/^\d+\.\d+\.\d+(-beta\.\d+)?$/)
    expect(v).not.toBe('0.0.0')
  })

  // The README still said v0.1.0 after 0.1.1 and 0.1.2 shipped (the user, 2026-12-14): it names the app's version, and
  // the workspace's Cargo version is the same one.
  it("the README and the Rust workspace name the app's version", () => {
    const v = JSON.parse(readFileSync(path.join(here, 'package.json'), 'utf8')).version as string
    const root = path.join(here, '..', '..')
    expect(readFileSync(path.join(root, 'README.md'), 'utf8')).toContain(`Public beta (v${v})`)
    expect(readFileSync(path.join(root, 'Cargo.toml'), 'utf8')).toMatch(new RegExp(`\\[workspace\\.package\\]\\s+version = "${v.replace(/\./g, '\\.')}"`))
  })

  it('a pushed v* tag builds and publishes the installer on Windows, with the repository token only', () => {
    const wf = readFileSync(path.join(here, '..', '..', '.github', 'workflows', 'release.yml'), 'utf8')
    expect(wf).toMatch(/tags:\s*\n\s+- 'v\*'/)
    expect(wf).toMatch(/runs-on: windows-latest/)
    expect(wf).toMatch(/contents: write/)
    expect(wf).toMatch(/--publish always/)
    expect(wf).toMatch(/GH_TOKEN: \$\{\{ secrets\.GITHUB_TOKEN \}\}/)
  })

  it('makes one release per tag: created as a draft before the upload, published after it', () => {
    // electron-builder uploads its files in parallel and, with no release yet, each upload may create one: v0.1.0
    // came out as two releases with the same tag, and the tag's download links then pointed at the one without the
    // installer. So the workflow creates the draft first, uploads into it, then publishes it.
    const wf = readFileSync(path.join(here, '..', '..', '.github', 'workflows', 'release.yml'), 'utf8')
    const create = wf.indexOf('gh release create')
    const build = wf.indexOf('--publish always')
    const publish = wf.indexOf('gh release edit')
    expect(create).toBeGreaterThan(-1)
    expect(wf.slice(create, build)).toMatch(/--draft/)
    expect(build).toBeGreaterThan(create)
    expect(wf).toMatch(/releaseType=draft/)
    expect(publish).toBeGreaterThan(build)
    expect(wf.slice(publish)).toMatch(/--draft=false/)
  })
})

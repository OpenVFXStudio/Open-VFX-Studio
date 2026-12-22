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

  it("ships OVS's own ffmpeg, only as the packing step checked it, and nothing downloads one", () => {
    expect(yml).toMatch(/- from: build\/ffmpeg\s*\n\s+to: ffmpeg\s*\n/)
    const pack = readFileSync(path.join(here, 'package.mjs'), 'utf8')
    expect(pack).toMatch(/packFfmpeg\(/)
    // Checked before the long builds.
    expect(pack.indexOf('packFfmpeg({')).toBeLessThan(pack.indexOf("run('cargo'"))
  })

  it('ships the effect page runtime and the effect host from the scene build, next to the scene runtimes', () => {
    for (const name of ['effect-runtime.js', 'effect-host.js']) {
      expect(yml).toMatch(new RegExp(`- from: \\.\\./\\.\\./packages/scene/dist/${name.replace('.', '\\.')}\\s*\\n\\s+to: ${name.replace('.', '\\.')}\\s*\\n`))
    }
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

  it('an update installs even when the old uninstaller could not remove every file, instead of quitting with nothing done', () => {
    const nsh = readFileSync(path.join(here, 'installer.nsh'), 'utf8')
    // electron-builder runs this in place of its "uninstall failed: quit" when the old version's uninstaller fails.
    expect(nsh).toMatch(/!macro customUnInstallCheck\b[\s\S]*?ClearErrors[\s\S]*?!macroend/)
    expect(nsh).not.toMatch(/!macro customUnInstallCheck\b[^!]*\bQuit\b/)
  })

  it("closes the app's own windows running from the install folder, gently first, before the old uninstaller moves files", () => {
    const nsh = readFileSync(path.join(here, 'installer.nsh'), 'utf8')
    const check = /!macro customCheckAppRunning\b([\s\S]*?)!macroend/.exec(nsh)?.[1] ?? ''
    // electron-builder's check looks once, and its count is $null for a single match in Windows PowerShell 5.1: a window
    // an agent reopens mid-update stays open. This one matches the app's exe exactly (agents' ovs.exe,
    // chrome-headless-shell and esbuild keep running), passes the path in the environment (an apostrophe in it would end
    // a quoted string), asks windows to close before forcing, and never kills itself or quits the install.
    expect(check).toMatch(/SetEnvironmentVariable\(t "OVS_APP_EXE", t "\$INSTDIR\\\$\{APP_EXECUTABLE_FILENAME\}"\)/)
    expect(check).toMatch(/\$\$_\.ExecutablePath -eq \$\$env:OVS_APP_EXE/)
    expect(check).not.toMatch(/\$INSTDIR'|'\$INSTDIR/)
    expect(check).not.toMatch(/StartsWith/)
    expect(check).toMatch(/CloseMainWindow\(\)[\s\S]*?Stop-Process -Id \$\$_\.ProcessId -Force/)
    expect(check).toMatch(/GetCurrentProcessId/)
    expect(check).toMatch(/\$\{ifNot\} \$\{Silent\}[\s\S]*?\$\(appRunning\)/)
    // PowerShell missing or blocked: no check, no waiting, no false "OVS is running".
    expect(check).toMatch(/\$R7 == "error"/)
  })

  it('while an update runs, agents do not reopen OVS from the folder being replaced (app.json is set aside, then put back)', () => {
    const nsh = readFileSync(path.join(here, 'installer.nsh'), 'utf8')
    expect(nsh).toMatch(/!macro ovsAppJsonAside\b[\s\S]*?Rename "\$R9\\app\.json" "\$R9\\app\.json\.updating"[\s\S]*?!macroend/)
    expect(nsh).toMatch(/!macro customInit\b[\s\S]*?\$\{isUpdated\}[\s\S]*?!insertmacro ovsAppJsonAside[\s\S]*?!macroend/)
    // Again on each look for running copies: an OVS reopened before the installer started writes app.json back.
    expect(nsh).toMatch(/!macro customCheckAppRunning\b[\s\S]*?!insertmacro ovsAppJsonAside[\s\S]*?!macroend/)
    expect(nsh).toMatch(/!macro customInstall\b[\s\S]*?Rename "\$R9\\app\.json\.updating" "\$R9\\app\.json"[\s\S]*?!macroend/)
  })

  it("an update lands in the running app's folder: the updater's quoted /D= (a path with spaces) is read without its quote", () => {
    const nsh = readFileSync(path.join(here, 'installer.nsh'), 'utf8')
    expect(nsh).toMatch(/!macro customInit\b[\s\S]*?StrCpy \$0 \$INSTDIR 1 -1[\s\S]*?StrCpy \$INSTDIR \$INSTDIR -1[\s\S]*?!macroend/)
    const updater = readFileSync(path.join(here, 'src', 'updater.ts'), 'utf8')
    expect(updater).toMatch(/installDirectory = path\.dirname\(process\.execPath\)/)
    // The old uninstaller runs on the folder the registry names: that must be this folder, or another install of OVS
    // would be removed while this one is updated.
    expect(nsh).toMatch(/!macro customInit\b[\s\S]*?\$\{if\} \$\{isUpdated\}[\s\S]*?WriteRegStr SHELL_CONTEXT "\$\{INSTALL_REGISTRY_KEY\}" InstallLocation "\$INSTDIR"[\s\S]*?!macroend/)
  })

  it('updating from 0.1.5 (core renamed in place to ovs.exe.old): the core is copied back first, so an early stop leaves a working OVS', () => {
    const nsh = readFileSync(path.join(here, 'installer.nsh'), 'utf8')
    expect(nsh).toMatch(/!macro customInit\b[\s\S]*?\$\{isUpdated\}[\s\S]*?CopyFiles \/SILENT "\$INSTDIR\\resources\\ovs\.exe\.old" "\$INSTDIR\\resources\\ovs\.exe"[\s\S]*?!macroend/)
  })

  it('makes room for the new core once per update (Restart to update, then the quit, would run it twice)', () => {
    const updater = readFileSync(path.join(here, 'src', 'updater.ts'), 'utf8')
    expect(updater).toMatch(/const beforeInstall = [\s\S]*?if \(!downloaded \|\| installing\) return\s*\n\s*installing = true/)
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

  it("packs the ffmpeg this run built from the makers' sources, and puts those sources beside the installer", () => {
    const wf = readFileSync(path.join(here, '..', '..', '.github', 'workflows', 'release.yml'), 'utf8')
    const at = (s: string) => {
      const i = wf.indexOf(s)
      expect(i, s).toBeGreaterThan(-1)
      return i
    }
    expect(wf).toMatch(/\n {2}ffmpeg:\r?\n {4}uses: \.\/\.github\/workflows\/ffmpeg\.yml\r?\n {4}permissions:\r?\n {6}contents: read\r?\n/)
    expect(wf).toMatch(/\n {2}windows:\r?\n {4}needs: ffmpeg\r?\n/)
    // The build is where package.mjs looks for it before the installer is made; the sources are in the draft before it is published.
    expect(wf).toMatch(/name: ffmpeg-win32-x64\r?\n\s+path: \.cache\/ffmpeg\/win32-x64\r?\n/)
    expect(at('name: ffmpeg-win32-x64')).toBeLessThan(at('--publish always'))
    expect(wf).toMatch(/name: ffmpeg-source\r?\n\s+path: \.cache\/ffmpeg-source\r?\n/)
    expect(at('name: ffmpeg-source')).toBeLessThan(at('gh release create'))
    expect(at('gh release upload "$GITHUB_REF_NAME" .cache/ffmpeg-source/ffmpeg-*-source.tar')).toBeGreaterThan(at('gh release create'))
    expect(at('gh release upload')).toBeLessThan(at('gh release edit'))
  })
})

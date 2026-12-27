// The installer (electron-builder.yml) ships every resource the shell (src/resources.ts) and the core look for by
// name next to ovs.exe, and nothing it packs is missing from the workspace layout it is built from.
import { execFileSync } from 'node:child_process'
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { createRequire } from 'node:module'
import os from 'node:os'
import path from 'node:path'
import { describe, expect, it } from 'vitest'
// @ts-expect-error plain .mjs without types
import { builderArgs } from '../args.mjs'
// @ts-expect-error plain .mjs without types
import { standIn } from '../ffmpeg.mjs'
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
    for (const name of ['recipes', 'engine', 'playbooks', 'scene-html-runtime.js', 'scene-libs']) expect(shipped).toContain(name)
    // What makes pictures, videos and voices comes from the collection, when somebody installs it.
    expect(shipped).not.toContain('families')
  })

  it("ships OVS's own ffmpeg, only as the packing step checked it, and nothing downloads one", () => {
    expect(yml).toMatch(/- from: build\/ffmpeg\s*\n\s+to: ffmpeg\s*\n/)
    const pack = readFileSync(path.join(here, 'package.mjs'), 'utf8')
    expect(pack).toMatch(/packFfmpeg\(/)
    // Checked before the long builds.
    expect(pack.indexOf('packFfmpeg({')).toBeLessThan(pack.indexOf("run('cargo'"))
  })

  it('ships the effect page runtime, the effect host and the caption page from the scene build, next to the scene runtimes', () => {
    for (const name of ['effect-runtime.js', 'effect-host.js', 'caption-runtime.js']) {
      expect(yml).toMatch(new RegExp(`- from: \\.\\./\\.\\./packages/scene/dist/${name.replace('.', '\\.')}\\s*\\n\\s+to: ${name.replace('.', '\\.')}\\s*\\n`))
    }
  })

  it('leaves Python caches out of every folder of Python it ships', () => {
    for (const name of ['recipes', 'engine']) {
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

  // The release job could be taken over through any action, tool or package it runs (audit of 2026-12-22): so nothing it
  // uses moves by itself, and what runs other people's packages has no right to publish.
  const root = path.join(here, '..', '..')
  const wf = readFileSync(path.join(root, '.github', 'workflows', 'release.yml'), 'utf8').replace(/\r\n/g, '\n')
  const job = (name: string) => new RegExp(`^  ${name}:\n((?:(?:    .*)?\n)+)`, 'm').exec(wf)?.[1] ?? ''
  const [build, publish] = [job('build'), job('publish')]

  it('a pushed v* tag builds for Windows and for the Mac with rights to read only, and a second job publishes both or none', () => {
    expect(wf).toMatch(/tags:\s*\n\s+- 'v\*'/)
    expect(wf).toMatch(/^permissions:\n  contents: read\n/m)
    // One job for both: the publish job waits until every system is done, and does not start when one failed.
    expect([...build.matchAll(/- \{ runs-on: ([\w.-]+), platform: ([\w-]+) \}/g)].map((m) => [m[1], m[2]])).toEqual([
      ['windows-2025', 'win32-x64'],
      ['macos-26', 'darwin-arm64'],
    ])
    expect(build).toMatch(/runs-on: \$\{\{ matrix\.runs-on \}\}\n/)
    expect(wf).not.toMatch(/continue-on-error|if: *(always|!cancelled|failure)/)
    expect(build).toMatch(/release-files\.mjs out "\$\{GITHUB_REF_NAME#v\}" --only "\$\{\{ matrix\.platform \}\}"/)
    expect(build).toMatch(/name: installer-\$\{\{ matrix\.platform \}\}\n/)
    expect(publish).toMatch(/pattern: installer-\*\n\s+merge-multiple: true\n\s+path: out\n/)
    expect(build).toMatch(/--publish never/)
    expect(build).not.toMatch(/contents: write|GH_TOKEN|GITHUB_TOKEN|secrets\./)
    expect(publish).toMatch(/permissions:\n      contents: write\n/)
    expect(wf.match(/^ +[\w-]+: write$/gm)).toHaveLength(1)
    // Every checkout leaves no token behind for the steps after it.
    expect(wf.match(/persist-credentials: false/g)).toHaveLength(wf.match(/uses: actions\/checkout@/g)!.length)
  })

  /** What electron-builder itself reads from these arguments. */
  const heard = (args: string[]) => {
    const b = createRequire(path.join(here, 'package.json'))('electron-builder/out/builder.js')
    let got: Record<string, unknown> = {}
    b.createYargs().command(['build', '*'], 'Build', b.configureBuildCommand, (a: Record<string, unknown>) => (got = a)).strict().parse(args)
    return got
  }

  it('electron-builder is told to publish nothing: what release.yml writes arrives through pnpm and package.mjs', { timeout: 30_000 }, () => {
    const line = /^ +run: pnpm --filter desktop run dist (.*)$/m.exec(build)![1]!
    // As pnpm hands a script its arguments (the -- comes along).
    const dir = mkdtempSync(path.join(os.tmpdir(), 'ovs-dist-'))
    try {
      writeFileSync(path.join(dir, 'pnpm-workspace.yaml'), "packages:\n  - 'desktop'\n")
      writeFileSync(path.join(dir, 'package.json'), JSON.stringify({ name: 'root', private: true }))
      mkdirSync(path.join(dir, 'desktop'))
      writeFileSync(path.join(dir, 'desktop', 'package.json'), JSON.stringify({ name: 'desktop', private: true, scripts: { dist: 'node show.cjs' } }))
      writeFileSync(path.join(dir, 'desktop', 'show.cjs'), "require('fs').writeFileSync('got.json', JSON.stringify(process.argv.slice(2)))")
      execFileSync('pnpm --filter desktop run dist ' + line, { cwd: dir, shell: true, stdio: 'ignore' } as never)
      const got = JSON.parse(readFileSync(path.join(dir, 'desktop', 'got.json'), 'utf8')) as string[]
      expect(got.slice(-2)).toEqual(['--publish', 'never'])
      const h = heard(builderArgs(got))
      expect(h.publish).toBe('never')
      expect(h._).toEqual([])
    } finally {
      rmSync(dir, { recursive: true, force: true })
    }
    expect(readFileSync(path.join(here, 'package.mjs'), 'utf8')).toMatch(/run\(process\.execPath, \[builder, \.\.\.args\], here\)/)
  })

  it("package.mjs hands electron-builder every argument it is given, and never lets it decide about publishing", () => {
    expect(heard(builderArgs([]))).toMatchObject({ win: [], publish: 'never', _: [] })
    expect(heard(builderArgs(['--', '--dir']))).toMatchObject({ dir: true, publish: 'never', _: [] })
    for (const given of [['--publish', 'always'], ['--publish=always'], ['-p', 'always'], ['--', '-p', 'always']]) {
      expect(heard(builderArgs(given)).publish).toBe('always')
      // The stand-in ffmpeg hears the same.
      expect(() => standIn({ OVS_FFMPEG_STANDIN: 'x' }, builderArgs(given))).toThrow(/this computer only/)
    }
    expect(standIn({ OVS_FFMPEG_STANDIN: 'x' }, builderArgs(['--', '--dir']))).toBe('x')
  })

  it('the job that publishes runs no package manager and builds nothing', () => {
    expect(publish).toMatch(/needs: (build|\[.*\bbuild\b.*\])\n/)
    expect(publish).not.toMatch(/\b(pnpm|npm|npx|corepack|cargo|rustup)\b/)
  })

  it("every action is GitHub's own, at a commit; Node, pnpm and Rust at an exact version", () => {
    const uses = [...wf.matchAll(/uses: (.+)/g)].map((m) => m[1]!)
    expect(uses.length).toBeGreaterThan(3)
    for (const u of uses.filter((u) => !u.startsWith('./'))) expect(u).toMatch(/^actions\/[\w-]+@[0-9a-f]{40} # v\d+\.\d+\.\d+$/)
    expect(wf).toMatch(/node-version: \d+\.\d+\.\d+\n/)
    expect(wf).toMatch(/PNPM: pnpm@\d+\.\d+\.\d+\+sha512\.[0-9a-f]{128}\n/)
    const rust = /RUSTUP_TOOLCHAIN: (\d+\.\d+)\.\d+\n/.exec(wf)?.[1]
    // The one everybody builds with.
    expect(readFileSync(path.join(root, 'rust-toolchain.toml'), 'utf8')).toContain(`channel = "${rust}"`)
    expect(build).toMatch(/pnpm install --frozen-lockfile/)
    // A cache another run wrote would be one more way in.
    expect(wf).not.toMatch(/\bcache:|actions\/cache/)
  })

  it('makes one release per tag: a draft that gets every file, checked, and is published after that', () => {
    // electron-builder once uploaded its files in parallel and each upload made a release of its own: v0.1.0 came out
    // as two releases with the same tag, and the tag's links pointed at the one without the installer.
    const at = (s: string) => publish.indexOf(s)
    expect(at('release-files.mjs')).toBeGreaterThan(-1)
    expect(at('gh release create')).toBeGreaterThan(at('release-files.mjs'))
    expect(publish).toMatch(/gh release create .*--draft/)
    expect(at('--draft=false')).toBeGreaterThan(at('gh release create'))
    // Notes are looked for before the long build, too.
    expect(build).toMatch(/release-notes\/[\s\S]*Build the installer or the disk image/)
  })

  it('the core is built from the locked versions, and the pinned Chrome is what is packed, whatever lay there before', () => {
    const pack = readFileSync(path.join(here, 'package.mjs'), 'utf8')
    expect(pack).toMatch(/run\('cargo', \['build', '--release', '--locked', '-p', 'ovs'\]\)/)
    expect(pack).toMatch(/^await fetchChromeHeadlessShell\(/m)
  })

  it("packs the ffmpeg this run built from the makers' sources, and puts those sources into the release", () => {
    expect(job('ffmpeg')).toMatch(/^ {4}uses: \.\/\.github\/workflows\/ffmpeg\.yml\n {4}permissions:\n {6}contents: read\n/)
    const at = (text: string, s: RegExp) => {
      const i = text.search(s)
      expect(i, String(s)).toBeGreaterThan(-1)
      return i
    }
    // Where package.mjs looks for it, before the installer is made.
    expect(build).toMatch(/needs: ffmpeg\n/)
    expect(at(build, /name: ffmpeg-\$\{\{ matrix\.platform \}\}\n\s+path: \.cache\/ffmpeg\/\$\{\{ matrix\.platform \}\}\n/)).toBeLessThan(at(build, /run dist/))
    // Beside the installer, before the files are checked: a release without the sources stops.
    expect(publish).toMatch(/needs: \[build, ffmpeg\]\n/)
    expect(at(publish, /name: ffmpeg-source\n\s+path: out\n/)).toBeLessThan(at(publish, /release-files\.mjs out "\$version" --with-source/))
  })
})

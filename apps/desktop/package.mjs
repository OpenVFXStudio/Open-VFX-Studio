// Builds the Windows installer: every resource it packs (electron-builder.yml), then electron-builder.
//   pnpm --filter desktop run dist            everything
//   pnpm --filter desktop run dist -- --dir   an unpacked folder only (release/win-unpacked), for a quick check
import { execFileSync } from 'node:child_process'
import { copyFileSync, existsSync, mkdirSync, realpathSync } from 'node:fs'
import { createRequire } from 'node:module'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { fetchChromeHeadlessShell } from '../../scripts/fetch-chrome-headless-shell.mjs'
import { builderArgs } from './args.mjs'
import { packFfmpeg } from './ffmpeg.mjs'

const here = path.dirname(fileURLToPath(import.meta.url))
const root = path.resolve(here, '..', '..')
const win = process.platform === 'win32'
const run = (cmd, args, cwd = root) => {
  console.log(`\n> ${cmd} ${args.join(' ')}`)
  execFileSync(cmd, args, { cwd, stdio: 'inherit', shell: win && !cmd.endsWith('.exe') })
}

if (!win) {
  console.error('The installer is built on Windows for now (NSIS).')
  process.exit(1)
}
const args = builderArgs(process.argv.slice(2))

// 0. ffmpeg, first: without the pinned files there is no installer.
packFfmpeg({ root, desktop: here, platform: `win32-${process.arch}`, args })
// 1. The core.
run('cargo', ['build', '--release', '--locked', '-p', 'ovs'])
// 2. The studio and the scene runtime.
run('pnpm', ['--filter', 'studio', 'run', 'build'])
run('pnpm', ['--filter', '@ovs/scene', 'run', 'build'])
// 3. Chrome headless shell for scene renders: the pinned version (fetched and checked when another or none is there).
await fetchChromeHeadlessShell()
// 4. esbuild for scene files: the binary @ovs/scene's esbuild uses.
const sceneRequire = createRequire(path.join(root, 'packages', 'scene', 'package.json'))
const esbuildPkg = path.dirname(realpathSync(sceneRequire.resolve('esbuild/package.json')))
const esbuildExe = path.join(path.dirname(esbuildPkg), '@esbuild', `win32-${process.arch}`, 'esbuild.exe')
if (!existsSync(esbuildExe)) throw new Error(`esbuild binary not found at ${esbuildExe}`)
mkdirSync(path.join(here, 'build'), { recursive: true })
copyFileSync(esbuildExe, path.join(here, 'build', 'esbuild.exe'))
// 5. The shell, then the installer.
run('node', ['build.mjs'], here)
const builder = createRequire(path.join(here, 'package.json')).resolve('electron-builder/cli.js')
run(process.execPath, [builder, ...args], here)
console.log(`\nDone: ${path.join(here, 'release')}`)

// Builds the Windows installer or, on a Mac, its disk image: every resource it packs (electron-builder.yml), then electron-builder.
//   pnpm --filter desktop run dist            everything
//   pnpm --filter desktop run dist -- --dir   an unpacked folder only (release/win-unpacked, release/mac-arm64), for a quick check
import { execFileSync } from 'node:child_process'
import { copyFileSync, existsSync, mkdirSync, readFileSync, realpathSync } from 'node:fs'
import { createRequire } from 'node:module'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { fetchChromeHeadlessShell } from '../../scripts/fetch-chrome-headless-shell.mjs'
import { builderArgs, packOf } from './args.mjs'
import { packFfmpeg } from './ffmpeg.mjs'
import { finishMac } from './mac.mjs'

const here = path.dirname(fileURLToPath(import.meta.url))
const root = path.resolve(here, '..', '..')
const win = process.platform === 'win32'
const run = (cmd, args, cwd = root) => {
  console.log(`\n> ${cmd} ${args.join(' ')}`)
  execFileSync(cmd, args, { cwd, stdio: 'inherit', shell: win && !cmd.endsWith('.exe') })
}

const pack = packOf(process.platform, process.arch)
const args = builderArgs(process.argv.slice(2), process.platform)

// 0. ffmpeg, first: without the pinned files there is no installer.
packFfmpeg({ root, desktop: here, platform: pack.platform, args })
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
const esbuildExe = path.join(path.dirname(esbuildPkg), '@esbuild', pack.platform, pack.esbuild)
if (!existsSync(esbuildExe)) throw new Error(`esbuild binary not found at ${esbuildExe}`)
mkdirSync(path.join(here, 'build'), { recursive: true })
copyFileSync(esbuildExe, path.join(here, 'build', pack.packed))
// 5. The shell, then the installer or the app.
run('node', ['build.mjs'], here)
const own = createRequire(path.join(here, 'package.json'))
// The Mac app is made from the Electron that is installed (args.mjs), and the package brings only its installer: that one fetches
// Electron when it is not there yet and holds it against the checksums in the package.
if (process.platform === 'darwin') run(process.execPath, [own.resolve('electron/install.js')], here)
const builder = own.resolve('electron-builder/cli.js')
run(process.execPath, [builder, ...args], here)
if (process.platform === 'darwin') {
  const { version } = JSON.parse(readFileSync(path.join(here, 'package.json'), 'utf8'))
  // 6. The Mac app's signature and its disk image.
  console.log(`\nMade ${finishMac({ release: path.join(here, 'release'), version, folderOnly: args.includes('--dir') })}`)
}
console.log(`\nDone: ${path.join(here, 'release')}`)

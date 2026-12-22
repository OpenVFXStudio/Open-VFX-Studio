// The Electron a run from the source starts on Windows: a copy with our own name and an icon marked as dev, so that the
// taskbar, notifications, the volume mixer and Task Manager do not say "Electron", and nobody takes it for the installed
// OVS. Made once per Electron version, in the main checkout's .cache (git-ignored), which all its worktrees share.
//   node apps/desktop/devElectron.mjs     makes it when it is not there, and prints its path
import { execFileSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { copyFileSync, existsSync, linkSync, mkdirSync, readdirSync, readFileSync, realpathSync, renameSync, rmSync } from 'node:fs'
import path from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'

const here = path.dirname(fileURLToPath(import.meta.url))
const NAME = 'Open VFX Studio Dev'

/** The checkout whose .git this worktree uses (this one, when it is not a worktree). */
function mainCheckout() {
  const root = path.resolve(here, '..', '..')
  try {
    return path.dirname(execFileSync('git', ['rev-parse', '--path-format=absolute', '--git-common-dir'], { cwd: root, encoding: 'utf8' }).trim())
  } catch {
    return root
  }
}

/** Electron's own folder: this workspace's, else the main checkout's of the same version. Never downloads. */
function electronDist(main) {
  const pkg = realpathSync(path.join(here, 'node_modules', 'electron'))
  const { version } = JSON.parse(readFileSync(path.join(pkg, 'package.json'), 'utf8'))
  const exe = process.platform === 'win32' ? 'electron.exe' : process.platform === 'darwin' ? 'Electron.app/Contents/MacOS/Electron' : 'electron'
  const places = [path.join(pkg, 'dist'), path.join(main, 'node_modules', '.pnpm', `electron@${version}`, 'node_modules', 'electron', 'dist')]
  const dist = places.find((d) => existsSync(path.join(d, exe)))
  if (!dist) throw new Error(`Electron ${version} is not there (looked in ${places.join(' and ')}): run pnpm install in ${main}`)
  return { dist, version, exe: path.join(dist, exe) }
}

/** The other files are links to Electron's own (they are never changed), so a copy costs the exe alone. */
function copyTree(from, to) {
  mkdirSync(to, { recursive: true })
  for (const e of readdirSync(from, { withFileTypes: true })) {
    const [a, b] = [path.join(from, e.name), path.join(to, e.name)]
    if (e.isDirectory()) copyTree(a, b)
    else if (e.name !== 'electron.exe') {
      try {
        linkSync(a, b)
      } catch {
        copyFileSync(a, b)
      }
    }
  }
}

export function devElectron() {
  const main = mainCheckout()
  const { dist, version, exe } = electronDist(main)
  if (process.platform !== 'win32') return exe
  const icon = path.join(here, 'assets', 'icon-dev.ico')
  const stamp = path.join(here, 'stamp-exe.ps1')
  // Another icon or another way of stamping makes another copy; one that runs cannot be written over.
  const how = createHash('sha256').update(readFileSync(icon)).update(readFileSync(stamp, 'utf8').replace(/\r/g, '')).digest('hex').slice(0, 8)
  const folder = path.join(main, '.cache', 'electron-dev', `${version}-${how}`)
  const mine = path.join(folder, `${NAME}.exe`)
  if (existsSync(mine)) return mine
  const making = `${folder}.${process.pid}`
  try {
    copyTree(dist, making)
    const copy = path.join(making, `${NAME}.exe`)
    copyFileSync(exe, copy)
    const powershell = path.join(process.env.SystemRoot ?? 'C:\\Windows', 'System32', 'WindowsPowerShell', 'v1.0', 'powershell.exe')
    execFileSync(powershell, ['-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-File', stamp, '-Exe', copy, '-Icon', icon, '-Name', NAME, '-Version', version], { stdio: ['ignore', 'ignore', 'inherit'] })
    renameSync(making, folder)
  } catch (e) {
    rmSync(making, { recursive: true, force: true })
    if (!existsSync(mine)) throw e // else another run made it meanwhile
  }
  return mine
}

if (process.argv[1] && import.meta.url === pathToFileURL(realpathSync(process.argv[1])).href) console.log(devElectron())

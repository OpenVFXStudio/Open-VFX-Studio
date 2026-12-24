// OVS's own ffmpeg in the installer: resources/ffmpeg (bin/ffmpeg.exe, bin/ffprobe.exe, their libraries, LICENSE.txt,
// NOTICES.txt), where the core looks first (crates/ovs-media/src/bin.rs). Its build leaves the files in
// <repo>/.cache/ffmpeg/<platform>-<arch>, with a manifest.json that says what they are:
//   { "build": …, "recipe": <SHA-256 of the sources, features and scripts it was made from>, "platform": …,
//     "files": { "bin/ffmpeg.exe": <SHA-256>, … } }
// ffmpeg.json pins the build and the recipe. Packing stops when a file is missing, changed or from another build, so an
// installer never goes out without ffmpeg or with another one.
import { execFileSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { chmodSync, copyFileSync, existsSync, mkdirSync, readFileSync, rmSync } from 'node:fs'
import path from 'node:path'

/** What every build must have. */
const required = (platform) => {
  const exe = platform.startsWith('win32') ? '.exe' : ''
  return [`bin/ffmpeg${exe}`, `bin/ffprobe${exe}`, 'LICENSE.txt', 'NOTICES.txt']
}

/**
 * The folder in OVS_FFMPEG_STANDIN, if set: other binaries (with a manifest.json) to try the packing on this computer.
 * They never leave it: refused on a build server and with any `--publish` but `never`.
 */
export function standIn(env, args) {
  if (!env.OVS_FFMPEG_STANDIN) return undefined
  const at = args.findIndex((a) => a === '--publish' || a === '-p' || a.startsWith('--publish='))
  const publish = at < 0 ? 'never' : args[at].startsWith('--publish=') ? args[at].slice('--publish='.length) : args[at + 1]
  if (env.CI || publish !== 'never') throw new Error("OVS_FFMPEG_STANDIN is for trying the packing on this computer only; a release packs OVS's own build.")
  return env.OVS_FFMPEG_STANDIN
}

const readJson = (file) => JSON.parse(readFileSync(file, 'utf8'))

/** Stops with what is wrong unless `dir` holds every file, each as the manifest has it. */
function checkFiles(dir, files) {
  for (const [f, want] of Object.entries(files)) {
    const file = path.join(dir, f)
    if (!existsSync(file)) throw new Error(`ffmpeg is not ready to pack: ${file} is missing.`)
    const got = createHash('sha256').update(readFileSync(file)).digest('hex')
    if (got !== want) throw new Error(`ffmpeg is not as it was built: ${file} has SHA-256 ${got}, expected ${want}.`)
  }
}

/** Stops unless the manifest is of `platform`, whole, and names no file outside the folder. */
function checkManifest(m, platform) {
  if (m.platform !== platform) throw new Error(`ffmpeg is built for ${m.platform}, not for ${platform}.`)
  for (const f of required(platform)) if (!m.files?.[f]) throw new Error(`ffmpeg's manifest.json has no ${f}.`)
  for (const f of Object.keys(m.files)) if (path.isAbsolute(f) || f.split(/[\\/]/).includes('..')) throw new Error(`ffmpeg's manifest.json names a file outside its folder: ${f}`)
}

/** Stops unless `ffmpeg -version` names `build` and no GPL or nonfree part. */
export function checkVersion(text, build) {
  if (!text.startsWith(`ffmpeg version ${build}`)) throw new Error(`ffmpeg is another build than ${build}: ${text.split(/\r?\n/)[0]}`)
  const bad = /--enable-(gpl|nonfree)\b/.exec(text)
  if (bad) throw new Error(`ffmpeg was built with ${bad[0]}: OVS ships an LGPL build only.`)
}

const runVersion = (exe) => execFileSync(exe, ['-hide_banner', '-version'], { encoding: 'utf8' })

/** Copies the checked files to `<desktop>/build/ffmpeg` (emptied first) and checks the copies: electron-builder packs those. */
export function packFfmpeg({ root, desktop, platform, env = process.env, args = [], version = runVersion, chmod = chmodSync }) {
  const other = standIn(env, args)
  const from = other ?? path.join(root, '.cache', 'ffmpeg', platform)
  if (!existsSync(path.join(from, 'manifest.json'))) throw new Error(`ffmpeg is not ready to pack: ${path.join(from, 'manifest.json')} is missing. Build ffmpeg first.`)
  const m = readJson(path.join(from, 'manifest.json'))
  checkManifest(m, platform)
  if (!other) {
    const pin = readJson(path.join(desktop, 'ffmpeg.json'))
    for (const k of ['build', 'recipe']) {
      if (!pin[k]) throw new Error(`apps/desktop/ffmpeg.json pins no ${k}.`)
      if (m[k] !== pin[k]) throw new Error(`ffmpeg is not the pinned one: its ${k} is ${m[k]}, apps/desktop/ffmpeg.json says ${pin[k]}.`)
    }
  }
  checkFiles(from, m.files)
  const to = path.join(desktop, 'build', 'ffmpeg')
  rmSync(to, { recursive: true, force: true })
  for (const f of Object.keys(m.files)) {
    mkdirSync(path.dirname(path.join(to, f)), { recursive: true })
    copyFileSync(path.join(from, f), path.join(to, f))
  }
  checkFiles(to, m.files)
  // The build comes from another job of the release, and GitHub's artifacts do not keep that a file may be run.
  if (!platform.startsWith('win32')) for (const f of required(platform).filter((x) => x.startsWith('bin/'))) chmod(path.join(to, f), 0o755)
  checkVersion(version(path.join(to, required(platform)[0])), m.build)
  return to
}

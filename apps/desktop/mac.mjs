// The Mac app after electron-builder made its folder: signed, put into a disk image, and named in the file the app looks
// for a newer version in. All with what macOS brings itself.
//
// There is no Apple certificate (the user's call, 2026-12-24), so the signature is "ad hoc": it says that nothing changed
// since we made it, not who made it. Apple chips start no program without one.
import { execFileSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { closeSync, mkdirSync, openSync, readdirSync, readFileSync, readSync, rmSync, statSync, symlinkSync, writeFileSync } from 'node:fs'
import path from 'node:path'

/** How a program or a library for macOS begins: for one chip, or for several. */
const MACH_O = new Set(['cffaedfe', 'cafebabe', 'cafebabf'])

/** Every program and library in `dir`, by its first bytes; links are not followed. */
export function machOs(dir) {
  return readdirSync(dir, { withFileTypes: true }).flatMap((e) => {
    const file = path.join(dir, e.name)
    if (e.isDirectory()) return machOs(file)
    if (!e.isFile()) return []
    const head = Buffer.alloc(4)
    const fd = openSync(file, 'r')
    try {
      readSync(fd, head, 0, 4, 0)
    } finally {
      closeSync(fd)
    }
    return MACH_O.has(head.toString('hex')) ? [file] : []
  })
}

const codesign = (args) => execFileSync('/usr/bin/codesign', args, { stdio: ['ignore', 'pipe', 'pipe'] })
const resources = (app) => machOs(path.join(app, 'Contents', 'Resources'))

/** Signs the app and every program in it. Those among the resources first: `--deep` knows only the places Apple has for
 *  programs, and the app's own signature holds the others as they are then. */
export function signApp(app) {
  const own = resources(app)
  if (own.length) codesign(['--force', '--sign', '-', ...own])
  codesign(['--force', '--deep', '--sign', '-', app])
}

/** Stops unless the app and every program in it has a signature that holds. */
export function checkSigned(app) {
  codesign(['--verify', '--deep', '--strict', app])
  for (const f of resources(app)) codesign(['--verify', '--strict', f])
}

/** A disk image with the app and the Applications folder to drag it to. */
export function makeImage(app, file, work) {
  rmSync(work, { recursive: true, force: true })
  rmSync(file, { force: true })
  mkdirSync(work, { recursive: true })
  // ditto keeps links, rights and signatures as they are.
  execFileSync('/usr/bin/ditto', [app, path.join(work, path.basename(app))])
  symlinkSync('/Applications', path.join(work, 'Applications'))
  execFileSync('/usr/bin/hdiutil', ['create', '-volname', path.basename(app, '.app'), '-srcfolder', work, '-fs', 'HFS+', '-format', 'ULFO', '-ov', file], { stdio: 'inherit' })
  rmSync(work, { recursive: true, force: true })
}

/** electron-updater's name for it: a beta has its own. */
export const feedFile = (version) => (version.includes('-beta') ? 'beta-mac.yml' : 'latest-mac.yml')
/** As electron-builder writes the one for Windows. */
export const feedText = ({ version, file, sha512, size, date }) =>
  `version: ${version}\nfiles:\n  - url: ${file}\n    sha512: ${sha512}\n    size: ${size}\npath: ${file}\nsha512: ${sha512}\nreleaseDate: '${date}'\n`

/** What the app reads to know where releases are (`publish` in electron-builder.yml, which writes this for an installer only). */
export const UPDATES_FROM = 'provider: github\nowner: OpenVFXStudio\nrepo: Open-VFX-Studio\nreleaseType: release\n'

/** Everything after electron-builder: `<release>/mac-arm64/<name>.app` becomes `<release>/Open-VFX-Studio-<version>-arm64.dmg`
 *  and its feed. Returns the image; with `folderOnly` the signed app. */
export function finishMac({ release, version, folderOnly = false, date = new Date().toISOString() }) {
  const app = path.join(release, 'mac-arm64', 'Open VFX Studio.app')
  writeFileSync(path.join(app, 'Contents', 'Resources', 'app-update.yml'), UPDATES_FROM)
  // Electron's own page for being started without an app; it comes along with the Electron that is installed.
  rmSync(path.join(app, 'Contents', 'Resources', 'default_app.asar'), { force: true })
  signApp(app)
  checkSigned(app)
  if (folderOnly) return app
  const file = `Open-VFX-Studio-${version}-arm64.dmg`
  const image = path.join(release, file)
  makeImage(app, image, path.join(release, 'image'))
  const sha512 = createHash('sha512').update(readFileSync(image)).digest('base64')
  writeFileSync(path.join(release, feedFile(version)), feedText({ version, file, sha512, size: statSync(image).size, date }))
  return image
}

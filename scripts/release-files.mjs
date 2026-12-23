#!/usr/bin/env node
// What a release holds, checked: the Windows installer and its blockmap (updates fetch only what changed), the Mac's disk
// image, latest.yml and latest-mac.yml (where the installed app reads the newest version) and our ffmpeg's source. Used by
// .github/workflows/release.yml: the build job checks what it made, the publish job checks what arrived before it
// uploads. Any other file, a missing one, or a program that is not the one its .yml describes stops the release.
// Node built-ins only: the publish job installs nothing.
//
//   node scripts/release-files.mjs <folder> <version> [--with-source]       prints the files of every system, one path per line
//   node scripts/release-files.mjs <folder> <version> --only darwin-arm64   those of one system, before they are handed on
import { createHash } from 'node:crypto'
import { readdirSync, readFileSync, statSync } from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

const SOURCE = /^ffmpeg-[\w.+-]+\.tar(\.xz|\.gz)?$/

/** What each system's build puts into a release: the program, and the file an installed app reads the newest version from. */
const SYSTEMS = {
  'win32-x64': (version) => {
    const exe = `Open-VFX-Studio-Setup-${version}.exe`
    return { app: exe, with: [`${exe}.blockmap`], feeds: ['latest.yml', 'beta.yml'] }
  },
  'darwin-arm64': (version) => ({ app: `Open-VFX-Studio-${version}-arm64.dmg`, with: [], feeds: ['latest-mac.yml', 'beta-mac.yml'] }),
}

/** Stops unless `feed` describes `app` of `version` as it lies in `dir`. */
function checkFeed(dir, feed, version, app) {
  const yml = readFileSync(path.join(dir, feed), 'utf8')
  // As electron-builder writes it: plain `key: value` lines, the file's hash under `files` and again on top.
  const all = (key) => [...yml.matchAll(new RegExp(`^[ -]*${key}: *'?([^'\\s]+)'? *$`, 'gm'))].map((m) => m[1])
  const same = (key, want) => {
    const got = all(key)
    if (!got.length || got.some((v) => v !== String(want))) throw new Error(`${feed} says ${key} ${got.join(', ') || '(nothing)'}, the release has ${want}`)
  }
  same('version', version)
  same('url', app)
  same('path', app)
  same('sha512', createHash('sha512').update(readFileSync(path.join(dir, app))).digest('base64'))
  same('size', statSync(path.join(dir, app)).size)
}

/** The files of release `version` in `dir`; throws with what is wrong. Every system's, or those of `system` alone (the job
 *  that made them). `source`: ffmpeg's source must be there. */
export function releaseFiles(dir, version, { source = false, system } = {}) {
  if (system !== undefined && !Object.hasOwn(SYSTEMS, system)) throw new Error(`there is no release for ${system}`)
  const names = readdirSync(dir).sort()
  const wanted = []
  const missing = []
  const checks = []
  for (const of of system ? [system] : Object.keys(SYSTEMS)) {
    const s = SYSTEMS[of](version)
    const feeds = s.feeds.filter((f) => names.includes(f))
    wanted.push(s.app, ...s.with, ...feeds)
    missing.push(...[s.app, ...s.with].filter((n) => !names.includes(n)), ...(feeds.length ? [] : [s.feeds[0]]))
    checks.push(...feeds.map((f) => () => checkFeed(dir, f, version, s.app)))
  }
  const sources = names.filter((n) => SOURCE.test(n))
  wanted.push(...sources)
  if (source && !sources.length) missing.push("ffmpeg's source (ffmpeg-*.tar)")
  const extra = names.filter((n) => !wanted.includes(n))
  const wrong = [missing.length && `the release has no ${missing.join(', ')}`, extra.length && `the release holds files it should not: ${extra.join(', ')}`].filter(Boolean)
  if (wrong.length) throw new Error(wrong.join('; '))
  for (const check of checks) check()
  return wanted.map((n) => path.join(dir, n))
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const [dir, version, flag, system, ...rest] = process.argv.slice(2)
  try {
    // A word it does not know stops it: a check left out must not pass for one that was made.
    const known = flag === '--only' ? !!system : (!flag || flag === '--with-source') && !system
    if (!dir || !version || !known || rest.length) throw new Error('usage: node scripts/release-files.mjs <folder> <version> [--with-source | --only <system>]')
    console.log(releaseFiles(dir, version, { source: flag === '--with-source', system }).join('\n'))
  } catch (e) {
    console.error(String(e?.message ?? e))
    process.exit(1)
  }
}

#!/usr/bin/env node
// What a release holds, checked: the installer, its blockmap (updates fetch only what changed), latest.yml (where the
// installed app reads the newest version) and, once the installer packs our own ffmpeg, that ffmpeg's source. Used by
// .github/workflows/release.yml: the build job checks what it made, the publish job checks what arrived before it
// uploads. Any other file, a missing one, or an installer that is not the one latest.yml describes stops the release.
// Node built-ins only: the publish job installs nothing.
//
//   node scripts/release-files.mjs <folder> <version>     prints the files, one path per line
import { createHash } from 'node:crypto'
import { readdirSync, readFileSync, statSync } from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

const SOURCE = /^ffmpeg-[\w.+-]+\.tar(\.xz|\.gz)?$/

/** The files of release `version` in `dir`; throws with what is wrong. `source`: ffmpeg's source must be there. */
export function releaseFiles(dir, version, { source = false } = {}) {
  const exe = `Open-VFX-Studio-Setup-${version}.exe`
  const names = readdirSync(dir).sort()
  const feeds = names.filter((n) => /^(latest|beta)\.yml$/.test(n))
  const sources = names.filter((n) => SOURCE.test(n))
  const wanted = [exe, `${exe}.blockmap`, ...feeds, ...sources]
  const missing = [exe, `${exe}.blockmap`].filter((n) => !names.includes(n))
  if (!feeds.length) missing.push('latest.yml')
  if (source && !sources.length) missing.push("ffmpeg's source (ffmpeg-*.tar)")
  if (missing.length) throw new Error(`the release has no ${missing.join(', ')}`)
  const extra = names.filter((n) => !wanted.includes(n))
  if (extra.length) throw new Error(`the release holds files it should not: ${extra.join(', ')}`)
  const bytes = readFileSync(path.join(dir, exe))
  const sha512 = createHash('sha512').update(bytes).digest('base64')
  for (const f of feeds) {
    const yml = readFileSync(path.join(dir, f), 'utf8')
    // latest.yml as electron-builder writes it: plain `key: value` lines, the file's hash under `files` and again on top.
    const all = (key) => [...yml.matchAll(new RegExp(`^[ -]*${key}: *'?([^'\\s]+)'? *$`, 'gm'))].map((m) => m[1])
    const same = (key, want) => {
      const got = all(key)
      if (!got.length || got.some((v) => v !== String(want))) throw new Error(`${f} says ${key} ${got.join(', ') || '(nothing)'}, the release has ${want}`)
    }
    same('version', version)
    same('url', exe)
    same('path', exe)
    same('sha512', sha512)
    same('size', statSync(path.join(dir, exe)).size)
  }
  return wanted.map((n) => path.join(dir, n))
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const [dir, version, flag, ...rest] = process.argv.slice(2)
  try {
    // A word it does not know stops it: a check left out must not pass for one that was made.
    if (!dir || !version || (flag && flag !== '--with-source') || rest.length) throw new Error('usage: node scripts/release-files.mjs <folder> <version> [--with-source]')
    console.log(releaseFiles(dir, version, { source: flag === '--with-source' }).join('\n'))
  } catch (e) {
    console.error(String(e?.message ?? e))
    process.exit(1)
  }
}

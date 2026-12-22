// OVS's own ffmpeg: the pinned parts, the feature list and what is derived from them.
// Design: 2026-12-22-own-ffmpeg-design.md in the documents repository. Node built-ins only.
import { createHash } from 'node:crypto'
import { readFileSync, readdirSync, statSync } from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

export const HERE = path.dirname(fileURLToPath(import.meta.url))
const json = (name) => JSON.parse(readFileSync(path.join(HERE, name), 'utf8'))
export const recipe = json('sources.json')
export const features = json('features.json')

const forPlatform = (platform) => {
  const p = features.platforms[platform]
  if (!p) throw new Error(`no ffmpeg recipe for ${platform} (there are: ${Object.keys(features.platforms).join(', ')})`)
  return p
}

/** The sources and build tools one system needs. */
export function partsFor(platform) {
  forPlatform(platform)
  return [...recipe.sources, ...recipe.tools].filter((p) => !p.targets || p.targets.includes(platform))
}

/** A hash over everything that decides what comes out: pins, features, scripts, keys. Line endings do not count. */
export function recipeKey(dir = HERE) {
  const files = []
  const walk = (sub) => {
    for (const name of readdirSync(path.join(dir, sub)).sort()) {
      const rel = sub ? `${sub}/${name}` : name
      if (statSync(path.join(dir, rel)).isDirectory()) walk(rel)
      else if (!/\.test\.ts$|^check\.mjs$|^samples\//.test(rel)) files.push(rel) // these only look at the result
    }
  }
  walk('')
  const hash = createHash('sha256')
  for (const f of files) hash.update(`${f}\n${readFileSync(path.join(dir, f), 'latin1').replace(/\r\n/g, '\n')}\n`, 'latin1')
  return hash.digest('hex')
}

/** The build's name in the manifest of one that must not go out. */
export const NOT_FOR_RELEASE = `${recipe.build}-not-for-release`

export const sha256 = (file) => createHash('sha256').update(readFileSync(file)).digest('hex')

/** Throws unless the file is exactly the pinned one. */
export function checkFile(file, part) {
  if (!part.sha256) throw new Error(`${part.name}: no SHA-256 pinned`)
  const size = statSync(file).size
  const got = sha256(file)
  if (size !== part.size || got !== part.sha256) {
    throw new Error(`${part.name}: ${file} is ${size} bytes, sha256 ${got}; pinned are ${part.size} bytes, sha256 ${part.sha256}`)
  }
}

/** Reads gpg's --status-fd lines. A key that has expired since it signed is fine (the hash is pinned too); a revoked one is not. */
export function goodSignature(status, fingerprint) {
  if (/^\[GNUPG:\] (BADSIG|ERRSIG|REVKEYSIG)/m.test(status)) return false
  const valid = [...status.matchAll(/^\[GNUPG:\] VALIDSIG (.+)$/gm)].map((m) => m[1].trim().split(' ').at(-1))
  return valid.length > 0 && valid.every((fp) => fp === fingerprint)
}

/** ffmpeg's configure options. Without clang there is no scale_cuda: proxies are then scaled on the processor. */
export function configureFlags(platform, { clang }) {
  const p = forPlatform(platform)
  const only = (kind, names) => [`--disable-${kind}s`, `--enable-${kind}=${names.join(',')}`]
  return [
    '--disable-autodetect',
    '--disable-debug',
    '--disable-doc',
    '--disable-ffplay',
    '--disable-network',
    `--extra-version=${recipe.build.split('-').at(-1)}`,
    ...[...features.enable, ...p.enable].filter((x) => clang || x !== 'cuda-llvm').map((x) => `--enable-${x}`),
    ...only('encoder', [...features.encoders, ...p.encoders]),
    ...only('muxer', features.muxers),
    ...only('protocol', features.protocols),
    '--disable-devices',
    ...features.indevs.map((x) => `--enable-indev=${x}`),
    `--disable-filter=${features.noFilters.join(',')}`,
  ]
}

/** Names out of `ffmpeg -encoders`, `-muxers`, `-filters` and so on; "matroska,webm" also counts as each of the two. */
export function parseListing(text) {
  const names = new Set()
  for (const line of text.split(/\r?\n/)) {
    const m = line.match(/^\s*(?:[A-Z.|]{1,8}\s+)?([a-z0-9_,-]+)(?:\s|$)/i)
    if (!m) continue
    names.add(m[1])
    for (const n of m[1].split(',')) names.add(n)
  }
  return names
}

const shown = { libvpx_vp8: 'libvpx', libvpx_vp9: 'libvpx-vp9' }
const asPrinted = (name) => shown[name] ?? name.replace(/^pcm_(?=[fs]\d+le$)/, '')

/** What OVS uses and this build cannot do. */
export function missingFeatures(platform, have) {
  const p = forPlatform(platform)
  const on = features.usedOn[platform]
  const want = {
    encoder: [[...features.encoders, ...p.encoders].map((e) => shown[e] ?? e), have.encoders],
    muxer: [features.muxers.map(asPrinted), have.muxers],
    decoder: [features.used.decoders, have.decoders],
    demuxer: [features.used.demuxers, have.demuxers],
    filter: [[...features.used.filters, ...on.filters], have.filters],
    bsf: [features.used.bsfs, have.bsfs],
    'pixel format': [features.used.pixFmts, have.pixFmts],
    protocol: [features.protocols, have.protocols],
    hwaccel: [on.hwaccels, have.hwaccels],
  }
  return Object.entries(want).flatMap(([kind, [names, got]]) => names.filter((n) => !got.has(n)).map((n) => `${kind} ${n}`))
}

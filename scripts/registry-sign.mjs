// Signs the verified model list (Open-VFX-Studio-dev specs/2026-12-07-model-store-design.md).
//
//   node scripts/registry-sign.mjs --new-key <folder>
//       makes the maintainer key pair: <folder>/private.pem (secret; readable by this account only; refused inside a git
//       repository) and prints the public key as hex, for REGISTRY_PUBLIC_KEY in crates/ovs-core/src/models/registry.rs.
//   node scripts/registry-sign.mjs <recipes-dir> <out-dir> --key <private.pem> [--addons <dir>] [--blocked <file>]
//       writes <out-dir>/index.json (a card of every recipe, and its files with SHA-256), <out-dir>/index.json.sig (Ed25519 over the
//       exact index bytes, hex) and copies each recipe folder's recipe.json, adapters and package locks next to them.
//       (The model collection is signed in place by scripts/collection.mjs release, which uses this file.)
//       --addons <dir>: every <id>.json in it (the verified add-ons; `addons/` in the repository) is listed in the
//       index's `addons` and copied to <out-dir>/addons/. --blocked <file>: a JSON array of {sha256, why} (the
//       blocked file hashes; `addons/blocked.json`) goes into the index's `blocked`. Either one given makes the app
//       replace what it has of that list; leave both out and it keeps its add-ons and blocked hashes.
//
// Publish <out-dir> where OVS_REGISTRY_URL points (e.g. a GitHub repository's raw files).
import { execFileSync } from 'node:child_process'
import { createHash, createPrivateKey, createPublicKey, generateKeyPairSync, sign, verify } from 'node:crypto'
import { copyFileSync, existsSync, mkdirSync, readdirSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs'
import { userInfo } from 'node:os'
import path from 'node:path'
import { pathToFileURL } from 'node:url'

/** The files of a recipe folder that OVS fetches: the recipe, its family, its adapters, its package locks, and the licence and notice
 *  of the makers whose code an adapter follows (texts, which nothing runs or reads as code). */
export const entryFiles = (dir) => [
  'recipe.json',
  ...readdirSync(dir)
    .filter((f) => /^(family\.json|family\.py|adapter[a-z0-9-]*\.py|lock[a-z0-9-]*\.txt|LICENSE|NOTICE)$/.test(f))
    .sort(),
]

/** The builds that use the adapters and package locks of the entry `r`, whose folder has `names`: file → builds. A build
 *  that does not run uses none, and a file it names that is not there is not here either. */
export function usedBy(r, names) {
  const used = {}
  for (const [key, b] of Object.entries(r.builds ?? {})) {
    if (b.state === 'does-not-run') continue
    for (const f of [b.adapter ?? 'adapter.py', (b.python ?? r.python)?.lock]) if (names.includes(f)) (used[f] ??= []).push(key)
  }
  return used
}

/** What the packages of a lock weigh on each system, from the sizes in it. */
function lockBytes(text) {
  const out = { windows: 0, linux: 0, macos: 0 }
  const platform = { win32: 'windows', linux: 'linux', darwin: 'macos' }
  let on = []
  for (const line of text.replace(/\\\r?\n/g, ' ').split(/\r?\n/)) {
    const size = line.match(/^\s*# size (\d+)/)
    if (size) for (const s of on) out[s] += Number(size[1])
    else if (/^[A-Za-z0-9]/.test(line)) {
      const [, is, name] = line.match(/;\s*sys_platform\s*([!=]=)\s*['"](\w+)['"]/) ?? []
      on = Object.keys(out).filter((s) => !is || (platform[name] === s) === (is === '=='))
    }
  }
  return out
}

/** Of the runs `tried`, the newest on each system. */
function newestOf(tried) {
  const newest = {}
  for (const t of tried) if (!(newest[t.system]?.date >= t.date)) newest[t.system] = t
  return Object.values(newest)
}

/** What the list itself says of the entry `r` in `dir`: what a person or an agent chooses by, and what an install will
 *  fetch. The rest (the guide, the hints, the hashes of the weights) is in its recipe.json, which comes when it is installed. */
export function cardOf(r, dir) {
  const weights = (list) => list?.map(({ sha256, ...f }) => f)
  const python = (p) => (p?.lock && existsSync(path.join(dir, p.lock)) ? { ...p, lockBytes: lockBytes(readFileSync(path.join(dir, p.lock), 'utf8')) } : p)
  const { guide, ...card } = r
  if (r.files) card.files = weights(r.files)
  if (r.python) card.python = python(r.python)
  if (r.inputs) card.inputs = r.inputs.map(({ hint, ...i }) => i)
  if (r.builds)
    card.builds = Object.fromEntries(
      Object.entries(r.builds).map(([key, { settings, ...b }]) => {
        if (b.files) b.files = weights(b.files)
        if (b.versions) b.versions = b.versions.map(({ settings, ...v }) => ({ ...v, files: weights(v.files), ...(v.tried ? { tried: newestOf(v.tried) } : {}) }))
        if (b.python) b.python = python(b.python)
        if (b.tried) b.tried = newestOf(b.tried)
        return [key, b]
      }),
    )
  return card
}

/** The parts of the entry in `dir` and the sizes each comes in, as the list says them: `family.json` without the hashes. */
function partsOf(dir) {
  const file = path.join(dir, 'family.json')
  if (!existsSync(file)) return {}
  const f = JSON.parse(readFileSync(file, 'utf8'))
  const plain = ({ files: { sha256, ...files }, ...v }) => ({ ...v, files })
  const parts = Object.entries(f.parts).map(([name, p]) => [name, { ...p, variants: p.variants.map(plain) }])
  return { family: { ...f, parts: Object.fromEntries(parts) } }
}

/** The index for every recipe folder (sorted): its card, and its files, each with the builds it is for (none named: all). */
export function buildIndex(recipesDir, generated = new Date().toISOString()) {
  const recipes = []
  for (const id of readdirSync(recipesDir).sort()) {
    const dir = path.join(recipesDir, id)
    if (!existsSync(path.join(dir, 'recipe.json'))) continue
    const recipe = JSON.parse(readFileSync(path.join(dir, 'recipe.json'), 'utf8'))
    const names = entryFiles(dir)
    const used = usedBy(recipe, names)
    const running = Object.values(recipe.builds ?? {}).filter((b) => b.state !== 'does-not-run').length
    const files = names.map((f) => ({
      path: f,
      sha256: createHash('sha256').update(readFileSync(path.join(dir, f))).digest('hex'),
      ...(used[f] && used[f].length < running ? { for: used[f] } : {}),
    }))
    recipes.push({ id, ...(recipe.needsOvs ? { needsOvs: recipe.needsOvs } : {}), card: cardOf(recipe, dir), ...partsOf(dir), files })
  }
  return { version: 3, generated, recipes }
}

/** The bytes of a list: one line an entry, so that a change of one shows as one. */
export function indexBytes(index) {
  const fields = Object.entries(index).map(([k, v]) => `${JSON.stringify(k)}: ${k === 'recipes' ? `[\n${v.map((r) => JSON.stringify(r)).join(',\n')}\n]` : JSON.stringify(v)}`)
  return Buffer.from(`{\n${fields.join(',\n')}\n}\n`)
}

const BLOCKED = 'blocked.json'

/** The verified add-on files of a folder (`<id>.json`, not `blocked.json`), as index entries. */
export function addonEntries(addonsDir) {
  return readdirSync(addonsDir)
    .filter((f) => f.endsWith('.json') && f !== BLOCKED && !f.startsWith('.'))
    .sort()
    .map((f) => ({
      id: f.slice(0, -'.json'.length),
      files: [{ path: f, sha256: createHash('sha256').update(readFileSync(path.join(addonsDir, f))).digest('hex') }],
    }))
}

/** The blocked hashes of a file (an array of {sha256, why}), checked and lowercased. */
export function blockedList(file) {
  const list = JSON.parse(readFileSync(file, 'utf8'))
  if (!Array.isArray(list)) throw new Error(`${file}: expected an array of {sha256, why}`)
  return list.map((b) => {
    if (!/^[0-9a-fA-F]{64}$/.test(b?.sha256 ?? '')) throw new Error(`${file}: bad sha256 ${JSON.stringify(b?.sha256)}`)
    return { sha256: b.sha256.toLowerCase(), why: String(b.why ?? '') }
  })
}

export function signBytes(bytes, privatePem) {
  return sign(null, bytes, createPrivateKey(privatePem)).toString('hex')
}

/** The raw 32-byte public key (hex) of a private key. */
export function publicHex(privatePem) {
  const der = createPublicKey(createPrivateKey(privatePem)).export({ type: 'spki', format: 'der' })
  return der.subarray(der.length - 32).toString('hex')
}

export function verifyBytes(bytes, sigHex, privatePem) {
  return verify(null, bytes, createPublicKey(createPrivateKey(privatePem)), Buffer.from(sigHex, 'hex'))
}

/** Whether `file` lies in a git working tree (then it could be committed). */
export function inRepository(file) {
  let dir = path.resolve(file)
  while (!existsSync(dir)) dir = path.dirname(dir)
  for (dir = realpathSync(dir); ; dir = path.dirname(dir)) {
    if (existsSync(path.join(dir, '.git'))) return true
    if (dir === path.dirname(dir)) return false
  }
}

/** Leaves `file` to this account only: Windows takes no notice of a file's mode. */
function mineOnly(file) {
  if (process.platform !== 'win32') return
  const me = process.env.USERDOMAIN ? `${process.env.USERDOMAIN}\\${userInfo().username}` : userInfo().username
  execFileSync('icacls', [file, '/inheritance:r', '/grant:r', `${me}:F`], { stdio: 'ignore', windowsHide: true })
}

export function newKey(dir) {
  const file = path.join(dir, 'private.pem')
  if (inRepository(dir)) throw new Error('That folder is inside a git repository, where the key could be committed. Choose another one.')
  if (existsSync(file)) throw new Error('There is a key in that folder already; it is not replaced.')
  mkdirSync(dir, { recursive: true })
  const pem = generateKeyPairSync('ed25519').privateKey.export({ type: 'pkcs8', format: 'pem' })
  // Empty first, so that the key is never in a file others can read.
  writeFileSync(file, '', { mode: 0o600 })
  try {
    mineOnly(file)
    writeFileSync(file, pem)
  } catch (e) {
    rmSync(file, { force: true })
    throw e
  }
  return publicHex(pem)
}

export function writeSigned(recipesDir, outDir, privatePem, generated, extra = {}) {
  const index = buildIndex(recipesDir, generated)
  if (extra.addonsDir) index.addons = addonEntries(extra.addonsDir)
  if (extra.blockedFile) index.blocked = blockedList(extra.blockedFile)
  const bytes = indexBytes(index)
  mkdirSync(outDir, { recursive: true })
  writeFileSync(path.join(outDir, 'index.json'), bytes)
  writeFileSync(path.join(outDir, 'index.json.sig'), signBytes(bytes, privatePem) + '\n')
  for (const r of index.recipes) {
    mkdirSync(path.join(outDir, r.id), { recursive: true })
    for (const f of r.files) copyFileSync(path.join(recipesDir, r.id, f.path), path.join(outDir, r.id, f.path))
  }
  for (const a of index.addons ?? []) {
    mkdirSync(path.join(outDir, 'addons'), { recursive: true })
    copyFileSync(path.join(extra.addonsDir, a.files[0].path), path.join(outDir, 'addons', a.files[0].path))
  }
  return index
}

function main(argv) {
  if (argv[0] === '--new-key') {
    const dir = argv[1]
    if (!dir) throw new Error('usage: --new-key <folder>')
    const hex = newKey(dir)
    console.log('The key is in private.pem in the folder you gave. Show it to nobody.')
    console.log(`public key: ${hex}`)
    return
  }
  const [recipesDir, outDir] = argv
  const k = argv.indexOf('--key')
  if (!recipesDir || !outDir || k < 0 || !argv[k + 1])
    throw new Error('usage: <recipes-dir> <out-dir> --key <private.pem> [--addons <dir>] [--blocked <file>]')
  const opt = (name) => (argv.indexOf(name) >= 0 ? argv[argv.indexOf(name) + 1] : undefined)
  const index = writeSigned(recipesDir, outDir, readFileSync(argv[k + 1], 'utf8'), undefined, {
    addonsDir: opt('--addons'),
    blockedFile: opt('--blocked'),
  })
  console.log(
    `signed ${index.recipes.length} recipes, ${index.addons?.length ?? 0} add-ons, ${index.blocked?.length ?? 0} blocked hashes into ${outDir}`,
  )
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? '').href) main(process.argv.slice(2))

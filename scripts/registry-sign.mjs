// Signs the verified model list (Open-VFX-Studio-dev specs/2026-12-07-model-store-design.md).
//
//   node scripts/registry-sign.mjs --new-key <folder>
//       makes the maintainer key pair: <folder>/private.pem (secret; readable by this account only; refused inside a git
//       repository) and prints the public key as hex, for REGISTRY_PUBLIC_KEY in crates/ovs-core/src/models/registry.rs.
//   node scripts/registry-sign.mjs <recipes-dir> <out-dir> --key <private.pem> [--addons <dir>] [--blocked <file>]
//       writes <out-dir>/index.json (every recipe's files with SHA-256), <out-dir>/index.json.sig (Ed25519 over the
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

/** The files of a recipe folder that OVS fetches: the recipe, its adapters, its package locks, and the licence and notice
 *  of the makers whose code an adapter follows (texts, which nothing runs or reads as code). */
export const entryFiles = (dir) => [
  'recipe.json',
  ...readdirSync(dir)
    .filter((f) => /^(adapter[a-z0-9-]*\.py|lock[a-z0-9-]*\.txt|LICENSE|NOTICE)$/.test(f))
    .sort(),
]

/** The index for every recipe folder (sorted), and the files it lists. */
export function buildIndex(recipesDir, generated = new Date().toISOString()) {
  const recipes = []
  let entries = false
  for (const id of readdirSync(recipesDir).sort()) {
    const dir = path.join(recipesDir, id)
    if (!existsSync(path.join(dir, 'recipe.json'))) continue
    const files = entryFiles(dir).map((f) => ({
      path: f,
      sha256: createHash('sha256').update(readFileSync(path.join(dir, f))).digest('hex'),
    }))
    const recipe = JSON.parse(readFileSync(path.join(dir, 'recipe.json'), 'utf8'))
    if (recipe.builds) entries = true
    recipes.push({ id, ...(recipe.needsOvs ? { needsOvs: recipe.needsOvs } : {}), files })
  }
  // 2: entries of the collection, which an OVS from before them must not read as plain recipes.
  return { version: entries ? 2 : 1, generated, recipes }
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
  const bytes = Buffer.from(JSON.stringify(index, null, 2) + '\n')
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

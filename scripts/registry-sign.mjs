// Signs the verified model list (Open-VFX-Studio-dev specs/2026-12-07-model-store-design.md).
//
//   node scripts/registry-sign.mjs --new-key <folder>
//       makes the maintainer key pair: <folder>/private.pem (keep it secret, back it up; never commit it) and prints
//       the public key as hex, for REGISTRY_PUBLIC_KEY in crates/ovs-core/src/models/registry.rs.
//   node scripts/registry-sign.mjs <recipes-dir> <out-dir> --key <private.pem> [--addons <dir>] [--blocked <file>]
//       writes <out-dir>/index.json (every recipe's files with SHA-256), <out-dir>/index.json.sig (Ed25519 over the
//       exact index bytes, hex) and copies each recipe folder's recipe.json and adapter.py next to them.
//       --addons <dir>: every <id>.json in it (the verified add-ons; `addons/` in the repository) is listed in the
//       index's `addons` and copied to <out-dir>/addons/. --blocked <file>: a JSON array of {sha256, why} (the
//       blocked file hashes; `addons/blocked.json`) goes into the index's `blocked`. Either one given makes the app
//       replace what it has of that list; leave both out and it keeps its add-ons and blocked hashes.
//
// Publish <out-dir> where OVS_REGISTRY_URL points (e.g. a GitHub repository's raw files).
import { createHash, createPrivateKey, createPublicKey, generateKeyPairSync, sign, verify } from 'node:crypto'
import { copyFileSync, existsSync, mkdirSync, readdirSync, readFileSync, writeFileSync } from 'node:fs'
import path from 'node:path'
import { pathToFileURL } from 'node:url'

const FILES = ['recipe.json', 'adapter.py']

/** The index for every recipe folder (sorted), and the files it lists. */
export function buildIndex(recipesDir, generated = new Date().toISOString()) {
  const recipes = []
  for (const id of readdirSync(recipesDir).sort()) {
    const dir = path.join(recipesDir, id)
    if (!existsSync(path.join(dir, 'recipe.json'))) continue
    const files = FILES.filter((f) => existsSync(path.join(dir, f))).map((f) => ({
      path: f,
      sha256: createHash('sha256').update(readFileSync(path.join(dir, f))).digest('hex'),
    }))
    recipes.push({ id, files })
  }
  return { version: 1, generated, recipes }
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
    const file = path.join(dir, 'private.pem')
    if (existsSync(file)) throw new Error(`${file} exists; not replacing a key`)
    mkdirSync(dir, { recursive: true })
    const { privateKey } = generateKeyPairSync('ed25519')
    const pem = privateKey.export({ type: 'pkcs8', format: 'pem' })
    writeFileSync(file, pem, { mode: 0o600 })
    console.log(`private key: ${file} (keep it secret, back it up)`)
    console.log(`public key: ${publicHex(pem)}`)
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

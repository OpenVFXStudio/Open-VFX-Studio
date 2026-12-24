// Gets the pinned parts, proves they are the right ones, and unpacks them. Only with `download` does it touch the network.
import { spawnSync } from 'node:child_process'
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, renameSync, rmSync, writeFileSync } from 'node:fs'
import path from 'node:path'
import { HERE, checkFile, goodSignature, partsFor } from './lib.mjs'

const run = (cmd, args, opts = {}) => {
  const r = spawnSync(cmd, args, { encoding: 'utf8', ...opts })
  if (r.error) throw r.error
  return r
}

/** Twice from the maker's address, then twice from the maker's second one if there is one. `check` decides, not the address: it throws
 *  when the file is not the right one, and the next address is asked. */
export async function get(url, file, mirror, check) {
  const from = [url, url, ...(mirror ? [mirror, mirror].map((m) => new URL(path.basename(new URL(url).pathname), m).href) : [])]
  const wrong = []
  for (const u of from) {
    try {
      const res = await fetch(u, { redirect: 'follow', signal: AbortSignal.timeout(180_000) })
      if (!res.ok) throw new Error(`${res.status} ${res.statusText}`)
      if (!res.url.startsWith('https://')) throw new Error(`led to ${res.url}, which is not https`)
      const bytes = Buffer.from(await res.arrayBuffer())
      mkdirSync(path.dirname(file), { recursive: true })
      writeFileSync(`${file}.part`, bytes)
      renameSync(`${file}.part`, file)
      check(file)
      return
    } catch (e) {
      rmSync(file, { force: true })
      wrong.push(`${u}: ${e.cause?.message ?? e.message}`)
    }
  }
  throw new Error(`could not fetch it:\n${wrong.join('\n')}`)
}

const signatureFile = (dir, part) => path.join(dir, part.name, path.basename(new URL(part.signature.url).pathname))

/** The signature is checked against the key kept in this repository, in a keyring made for this one check. */
function checkSignature(dir, part) {
  const here = path.join(dir, part.name)
  const ring = mkdtempSync(path.join(here, 'ring-'))
  try {
    cpSync(path.join(HERE, 'keys', part.signature.key), path.join(ring, 'key.asc'))
    const home = ['--homedir', `./${path.basename(ring)}`, '--batch', '--no-autostart']
    run('gpg', [...home, '--import', `./${path.basename(ring)}/key.asc`], { cwd: here })
    const r = run('gpg', [...home, '--status-fd', '1', '--verify', path.basename(signatureFile(dir, part)), part.file], { cwd: here })
    if (!goodSignature(r.stdout, part.signature.fingerprint)) {
      throw new Error(`${part.name}: the signature is not from ${part.signature.fingerprint}\n${r.stdout}${r.stderr}`)
    }
  } finally {
    rmSync(ring, { recursive: true, force: true })
  }
}

/** Every part of this system is in `dir`, with the pinned size, hash and, where the maker signs, signature. */
export async function getSources(platform, dir, { download = false, log = console.log } = {}) {
  const parts = partsFor(platform)
  for (const part of parts) {
    const file = path.join(dir, part.name, part.file)
    const wanted = [[part.url, file, () => checkFile(file, part)]]
    if (part.signature) wanted.push([part.signature.url, signatureFile(dir, part), () => checkSignature(dir, part)])
    for (const [url, to, check] of wanted) {
      if (existsSync(to)) continue
      if (!download) throw new Error(`${to} is missing; --download fetches it from ${url}`)
      log(`fetching ${url}`)
      await get(url, to, part.mirror, check)
    }
    checkFile(file, part)
    if (part.signature) checkSignature(dir, part)
    log(`${part.name} ${part.version}: hash${part.signature ? ' and signature' : ''} good`)
  }
  return parts
}

/** Fresh copies, one folder per part, so that nothing of an earlier build is left in them. */
export function unpack(parts, dir, to) {
  rmSync(to, { recursive: true, force: true })
  mkdirSync(to, { recursive: true })
  for (const part of parts) {
    const tmp = path.join(to, `.${part.name}`)
    mkdirSync(tmp)
    const file = path.resolve(dir, part.name, part.file)
    // Windows' own tar reads zip files too; Git's does not, and it takes "C:" for the name of a machine.
    const tar = process.platform === 'win32' ? path.join(process.env.SystemRoot ?? 'C:\\Windows', 'System32', 'tar.exe') : 'tar'
    const r = run(tar, ['-xf', file], { cwd: tmp })
    const inside = readdirSync(tmp)
    // A symbolic link that Windows may not make is no loss as long as the folder is there; the build would notice.
    if (!inside.includes(part.folder)) throw new Error(`${part.file}: no folder ${part.folder} inside (${inside.join(', ')}) ${r.stderr}`)
    if (r.status !== 0) console.warn(`${part.file}: ${r.stderr.trim()}`)
    renameSync(path.join(tmp, part.folder), path.join(to, part.name))
    rmSync(tmp, { recursive: true, force: true })
    writeFileSync(path.join(to, part.name, '.ovs-version'), part.version)
  }
}

/** The licence text of a part; out of a header file it is the comment at the top. */
export function licenceText(srcDir, part) {
  return part.licenceFiles
    .map((f) => {
      const text = readFileSync(path.join(srcDir, part.name, f), 'utf8').replace(/\r\n/g, '\n')
      return f.endsWith('.h') ? text.slice(0, text.indexOf('*/') + 2) : text.trim()
    })
    .join('\n\n')
}

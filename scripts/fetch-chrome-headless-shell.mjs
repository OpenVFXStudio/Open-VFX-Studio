#!/usr/bin/env node
// Fetches the pinned Chrome for Testing chrome-headless-shell for this platform into
// .cache/chrome-headless-shell/<platform>/ (ruling P20). The Rust core finds it there in dev
// (crates/ovs-render/src/scene/browser.rs); installers place the same folder next to the ovs binary.
//
// Pinned: the Stable channel of https://googlechromelabs.github.io/chrome-for-testing/last-known-good-versions-with-downloads.json
// on 2026-12-06. Downloads come from the official storage.googleapis.com/chrome-for-testing-public bucket and are
// checked against the SHA-256 values below before anything is unpacked. Idempotent: does nothing when the pinned
// version is already in place. Node built-ins only (fetch, zlib, crypto).
//
// Usage: node scripts/fetch-chrome-headless-shell.mjs [--platform win64|mac-arm64|mac-x64|linux64] [--force]
import { createHash } from 'node:crypto'
import { createWriteStream, existsSync } from 'node:fs'
import { chmod, mkdir, open, readFile, rename, rm, symlink, writeFile } from 'node:fs/promises'
import path from 'node:path'
import { Readable } from 'node:stream'
import { pipeline } from 'node:stream/promises'
import { fileURLToPath } from 'node:url'
import { inflateRawSync } from 'node:zlib'

export const VERSION = '158.0.8127.107'
const BASE = 'https://storage.googleapis.com/chrome-for-testing-public'

/** Zip size (bytes) and SHA-256 per platform, measured on 2026-12-06 from the official bucket. */
export const ZIPS = {
  win64: { size: 129064493, sha256: '8d16d67cab7cd6a45a90af8cb56446c02afad7e5d6f2e3741f026054607b7de8' },
  'mac-arm64': { size: 105065585, sha256: '9ab7c86e4bee7ad5d0d6ae4eb7f23ebf82392cb404ed1e92664095bd152265e7' },
  'mac-x64': { size: 111826542, sha256: '342b6f94805bc36cfd19118e34991d8416956d79189cf027c6c1fd74d75b91b7' },
  linux64: { size: 132004236, sha256: 'a471489f6d63a8bf235009d2a74f4465e9adff3c79eb8620602775a284b999af' },
}

export function currentPlatform() {
  const { platform, arch } = process
  if (platform === 'win32' && arch === 'x64') return 'win64'
  if (platform === 'darwin') return arch === 'arm64' ? 'mac-arm64' : 'mac-x64'
  if (platform === 'linux' && arch === 'x64') return 'linux64'
  throw new Error(`chrome-headless-shell: no Chrome for Testing build for ${platform}/${arch}`)
}

const binName = (p) => (p === 'win64' ? 'chrome-headless-shell.exe' : 'chrome-headless-shell')

async function download(url, dest, want) {
  const res = await fetch(url)
  if (!res.ok || !res.body) throw new Error(`download failed: ${res.status} ${res.statusText} (${url})`)
  const hash = createHash('sha256')
  let size = 0
  const src = Readable.fromWeb(res.body)
  src.on('data', (b) => {
    hash.update(b)
    size += b.length
  })
  await pipeline(src, createWriteStream(dest))
  const got = hash.digest('hex')
  if (size !== want.size || got !== want.sha256) {
    await rm(dest, { force: true })
    throw new Error(`checksum mismatch for ${url}: got ${size} bytes sha256 ${got}, want ${want.size} bytes sha256 ${want.sha256}`)
  }
}

/** Minimal ZIP reader (stored + deflate; no zip64, which these archives do not need). */
async function unzip(zipFile, outDir, stripFirst) {
  const buf = await readFile(zipFile)
  let eocd = -1
  for (let i = buf.length - 22; i >= Math.max(0, buf.length - 22 - 0xffff); i--) {
    if (buf.readUInt32LE(i) === 0x06054b50) {
      eocd = i
      break
    }
  }
  if (eocd < 0) throw new Error('not a zip file')
  const count = buf.readUInt16LE(eocd + 10)
  let p = buf.readUInt32LE(eocd + 16)
  if (count === 0xffff || p === 0xffffffff) throw new Error('zip64 archives are not supported')
  const root = path.resolve(outDir)
  for (let n = 0; n < count; n++) {
    if (buf.readUInt32LE(p) !== 0x02014b50) throw new Error('bad zip central directory')
    const method = buf.readUInt16LE(p + 10)
    const csize = buf.readUInt32LE(p + 20)
    const nameLen = buf.readUInt16LE(p + 28)
    const extraLen = buf.readUInt16LE(p + 30)
    const commentLen = buf.readUInt16LE(p + 32)
    const madeBy = buf.readUInt16LE(p + 4) >> 8
    const attrs = buf.readUInt32LE(p + 38)
    const local = buf.readUInt32LE(p + 42)
    let name = buf.toString('utf8', p + 46, p + 46 + nameLen).replace(/\\/g, '/')
    p += 46 + nameLen + extraLen + commentLen
    if (stripFirst) name = name.split('/').slice(1).join('/')
    if (!name) continue
    const dest = path.resolve(root, name)
    if (dest !== root && !dest.startsWith(root + path.sep)) throw new Error(`zip entry escapes the target folder: ${name}`)
    if (name.endsWith('/')) {
      await mkdir(dest, { recursive: true })
      continue
    }
    if (buf.readUInt32LE(local) !== 0x04034b50) throw new Error('bad zip local header')
    const dataStart = local + 30 + buf.readUInt16LE(local + 26) + buf.readUInt16LE(local + 28)
    const raw = buf.subarray(dataStart, dataStart + csize)
    const data = method === 0 ? raw : method === 8 ? inflateRawSync(raw) : null
    if (!data) throw new Error(`unsupported zip compression ${method} for ${name}`)
    await mkdir(path.dirname(dest), { recursive: true })
    const mode = madeBy === 3 ? attrs >>> 16 : 0
    if ((mode & 0o170000) === 0o120000) {
      const target = data.toString('utf8')
      const resolved = path.resolve(path.dirname(dest), target)
      if (!resolved.startsWith(root + path.sep)) throw new Error(`zip symlink escapes the target folder: ${name}`)
      await symlink(target, dest)
      continue
    }
    const fh = await open(dest, 'w')
    try {
      await fh.writeFile(data)
    } finally {
      await fh.close()
    }
    if (process.platform !== 'win32' && mode & 0o777) await chmod(dest, mode & 0o777)
  }
}

export async function fetchChromeHeadlessShell({ platform = currentPlatform(), force = false, repoRoot } = {}) {
  const want = ZIPS[platform]
  if (!want) throw new Error(`unknown platform ${platform} (one of ${Object.keys(ZIPS).join(', ')})`)
  const root = repoRoot ?? path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..')
  const cache = path.join(root, '.cache', 'chrome-headless-shell')
  const dir = path.join(cache, platform)
  const stamp = path.join(dir, '.ovs-version')
  const bin = path.join(dir, binName(platform))
  if (!force && existsSync(bin) && existsSync(stamp) && (await readFile(stamp, 'utf8')).trim() === VERSION) {
    console.log(`chrome-headless-shell ${VERSION} (${platform}) already at ${dir}`)
    return dir
  }
  await mkdir(cache, { recursive: true })
  const url = `${BASE}/${VERSION}/${platform}/chrome-headless-shell-${platform}.zip`
  const zip = path.join(cache, `chrome-headless-shell-${platform}-${VERSION}.zip`)
  const tmp = path.join(cache, `${platform}.tmp-${process.pid}`)
  try {
    console.log(`downloading ${url} (${(want.size / 1e6).toFixed(1)} MB)`)
    await download(url, zip, want)
    console.log(`sha256 ok (${want.sha256})`)
    await rm(tmp, { recursive: true, force: true })
    // The archive holds one folder (chrome-headless-shell-<platform>/): its contents, LICENSE included, go to <dir>.
    await unzip(zip, tmp, true)
    if (!existsSync(path.join(tmp, binName(platform)))) throw new Error(`archive has no ${binName(platform)}`)
    await writeFile(path.join(tmp, '.ovs-version'), VERSION + '\n')
    await rm(dir, { recursive: true, force: true })
    await rename(tmp, dir)
  } finally {
    await rm(tmp, { recursive: true, force: true })
    await rm(zip, { force: true })
  }
  console.log(`chrome-headless-shell ${VERSION} (${platform}) → ${dir}`)
  return dir
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const args = process.argv.slice(2)
  const i = args.indexOf('--platform')
  const platform = i >= 0 ? args[i + 1] : undefined
  fetchChromeHeadlessShell({ platform, force: args.includes('--force') }).catch((e) => {
    console.error(String(e?.message ?? e))
    process.exit(1)
  })
}

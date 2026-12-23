import { createHash } from 'node:crypto'
import { cpSync, existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import path from 'node:path'
import { describe, expect, it } from 'vitest'
// @ts-expect-error plain .mjs without types
import { HERE, checkFile, configureFlags, features, goodSignature, missingFeatures, parseListing, partsFor, recipe, recipeKey } from './lib.mjs'

type Part = { name: string; file: string; url: string; sha256: string; size: number; folder: string; signature?: { key: string; fingerprint: string; url: string } }
const parts: Part[] = [...recipe.sources, ...recipe.tools]

describe('ffmpeg recipe', () => {
  // The app packs only the build pinned there; the file comes with the app's side of this change.
  const pin = path.join(HERE, '..', '..', 'apps', 'desktop', 'ffmpeg.json')
  it.skipIf(!existsSync(pin))('is the one apps/desktop/ffmpeg.json pins (after a change: node scripts/ffmpeg/build.mjs --key)', () => {
    expect(JSON.parse(readFileSync(pin, 'utf8'))).toEqual({ build: recipe.build, recipe: recipeKey() })
  })
  it('pins every part: https address, size and SHA-256', () => {
    for (const p of parts) {
      expect(p.url, p.name).toMatch(/^https:\/\//)
      expect(p.sha256, p.name).toMatch(/^[0-9a-f]{64}$/)
      expect(p.size, p.name).toBeGreaterThan(0)
      expect(p.url.endsWith(p.file) || p.name === 'amf-headers', p.name).toBe(true)
    }
  })
  it('has the key and full fingerprint for each signed part', () => {
    const signed = parts.filter((p) => p.signature)
    expect(signed.map((p) => p.name).sort()).toEqual(['dav1d', 'ffmpeg', 'freetype', 'make', 'zlib'])
    for (const p of signed) {
      expect(p.signature!.fingerprint, p.name).toMatch(/^[0-9A-F]{40}$/)
      expect(readFileSync(path.join(HERE, 'keys', p.signature!.key), 'utf8')).toContain('BEGIN PGP PUBLIC KEY BLOCK')
    }
  })
  it('gives a system only the parts it needs', () => {
    const names = (p: string) => partsFor(p).map((x: Part) => x.name)
    expect(names('win32-x64')).toEqual(expect.arrayContaining(['nasm', 'make', 'amf-headers', 'nv-codec-headers']))
    expect(names('darwin-arm64')).not.toEqual(expect.arrayContaining(['amf-headers']))
    expect(names('darwin-arm64')).toContain('dav1d')
    expect(() => partsFor('win32-ia32')).toThrow(/win32-ia32/)
  })
  it('never asks for GPL, nonfree or a part that is not pinned', () => {
    for (const platform of Object.keys(features.platforms)) {
      const flags: string[] = configureFlags(platform, { clang: true })
      expect(flags.join(' ')).not.toMatch(/gpl|nonfree|version3|libx26|openh264|libopus/)
      expect(flags).toContain('--disable-autodetect')
      expect(flags).toContain('--disable-network')
      for (const e of features.encoders) expect(flags.join(' ')).toContain(e)
    }
  })
  it('lets FreeType take nothing from the system it is built on', () => {
    // What it finds there is linked into it, and ffmpeg's configure then ends with "freetype2 not found" (HVF: Apple's).
    const from = readFileSync(path.join(HERE, 'build.sh'), 'utf8').split('build_freetype() {')[1]!.split('\n}')[0]!
    for (const part of ['ZLIB', 'BZIP2', 'PNG', 'HARFBUZZ', 'BROTLI', 'HVF']) expect(from).toContain(`-DFT_DISABLE_${part}=ON`)
  })
  it('leaves scale_cuda out only when there is no clang', () => {
    expect(configureFlags('win32-x64', { clang: true })).toContain('--enable-cuda-llvm')
    expect(configureFlags('win32-x64', { clang: false })).not.toContain('--enable-cuda-llvm')
  })
  it('knows the recipe by its content, not by line endings', () => {
    const dir = mkdtempSync(path.join(tmpdir(), 'ovs-ffrecipe-'))
    try {
      cpSync(HERE, dir, { recursive: true })
      expect(recipeKey(dir)).toBe(recipeKey())
      const f = path.join(dir, 'build.sh')
      const text = readFileSync(f, 'utf8').replace(/\r/g, '')
      writeFileSync(f, text.replace(/\n/g, '\r\n'))
      expect(recipeKey(dir)).toBe(recipeKey())
      writeFileSync(f, `${text}# x\n`)
      expect(recipeKey(dir)).not.toBe(recipeKey())
    } finally {
      rmSync(dir, { recursive: true, force: true })
    }
  })
})

describe('checking what was fetched', () => {
  it('refuses a file with another size or hash', () => {
    const dir = mkdtempSync(path.join(tmpdir(), 'ovs-fffile-'))
    try {
      const f = path.join(dir, 'a')
      writeFileSync(f, 'abc')
      const sha256 = createHash('sha256').update('abc').digest('hex')
      expect(() => checkFile(f, { name: 'a', size: 3, sha256 })).not.toThrow()
      expect(() => checkFile(f, { name: 'a', size: 4, sha256 })).toThrow(/a: /)
      expect(() => checkFile(f, { name: 'a', size: 3, sha256: '0'.repeat(64) })).toThrow(/a: /)
      expect(() => checkFile(f, { name: 'a', size: 3, sha256: null })).toThrow(/a: /)
    } finally {
      rmSync(dir, { recursive: true, force: true })
    }
  })
  it('takes a signature only from the pinned key', () => {
    const fp = 'A'.repeat(40)
    const valid = (primary: string) => `[GNUPG:] VALIDSIG ${'B'.repeat(40)} 2026-01-01 1 0 4 0 1 10 00 ${primary}`
    expect(goodSignature(valid(fp), fp)).toBe(true)
    expect(goodSignature(valid('C'.repeat(40)), fp)).toBe(false)
    expect(goodSignature(`[GNUPG:] BADSIG AAAA x\n${valid(fp)}`, fp)).toBe(false)
    expect(goodSignature(`[GNUPG:] REVKEYSIG AAAA x\n${valid(fp)}`, fp)).toBe(false)
    expect(goodSignature('[GNUPG:] NO_PUBKEY AAAA', fp)).toBe(false)
  })
})

describe('what a finished ffmpeg can do', () => {
  it('reads the lists ffmpeg prints', () => {
    const text = [' DE  matroska,webm   Matroska / WebM', '  E  mp4             MP4', ' V....D h264_nvenc           NVIDIA', ' ... scale             V->V       Scale'].join('\n')
    expect([...parseListing(text)]).toEqual(expect.arrayContaining(['matroska,webm', 'matroska', 'webm', 'mp4', 'h264_nvenc', 'scale']))
  })
  it('names what is missing, by ffmpeg’s own names', () => {
    const none = { encoders: new Set(), muxers: new Set(), decoders: new Set(), demuxers: new Set(), filters: new Set(), bsfs: new Set(), pixFmts: new Set(), protocols: new Set(), hwaccels: new Set() }
    const missing: string[] = missingFeatures('win32-x64', none)
    expect(missing).toEqual(expect.arrayContaining(['encoder libvpx-vp9', 'encoder libvpx', 'encoder h264_mf', 'muxer f32le', 'filter scale_cuda', 'hwaccel cuda', 'decoder libdav1d']))
    expect(missingFeatures('darwin-arm64', none)).not.toContain('filter scale_cuda')
  })
})

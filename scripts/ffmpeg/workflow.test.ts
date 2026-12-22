import { readFileSync } from 'node:fs'
import path from 'node:path'
import { expect, it } from 'vitest'
// @ts-expect-error plain .mjs without types
import { HERE, features, missingFeatures } from './lib.mjs'

const yml = readFileSync(path.join(HERE, '..', '..', '.github', 'workflows', 'ffmpeg.yml'), 'utf8')

it('may only read, and uses only GitHub’s own actions at a commit', () => {
  expect(yml).toMatch(/^permissions:\r?\n {2}contents: read\r?$/m)
  expect(yml).not.toMatch(/: write/)
  const uses = [...yml.matchAll(/uses: (.+)/g)].map((m) => m[1]!.trim())
  expect(uses.length).toBeGreaterThan(0)
  for (const u of uses) expect(u).toMatch(/^actions\/[a-z-]+@[0-9a-f]{40} # v\d+\.\d+\.\d+$/)
})
it('keeps nothing between runs and is not started by a tag', () => {
  expect(yml).not.toMatch(/actions\/cache|\n {2}push:/)
})
it('lets nothing be missing: no build without clang, none that went on from a stopped one', () => {
  expect(yml).toMatch(/run: node scripts\/ffmpeg\/build\.mjs --download\r?\n/)
  expect(yml).toMatch(/run: node scripts\/ffmpeg\/check\.mjs\r?\n/)
  // check.mjs compares the finished ffmpeg's own lists with features.json.
  expect(features.usedOn['win32-x64'].filters).toContain('scale_cuda')
  const have = Object.fromEntries(Object.entries(features.used).map(([k, v]) => [k, new Set(v as string[])]))
  expect(missingFeatures('win32-x64', { ...have, encoders: new Set(), muxers: new Set(), protocols: new Set(), hwaccels: new Set() })).toContain('filter scale_cuda')
})

import { readFileSync } from 'node:fs'
import path from 'node:path'
import { expect, it } from 'vitest'
// @ts-expect-error plain .mjs without types
import { HERE } from './lib.mjs'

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

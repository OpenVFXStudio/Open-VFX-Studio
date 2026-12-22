// The contract tests build no core themselves (tests/contract/global-setup.ts): they say what to build.
import { mkdirSync, mkdtempSync, rmSync, utimesSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import path from 'node:path'
import { afterEach, beforeEach, expect, it } from 'vitest'
import { notToTest } from '../tests/contract/global-setup'

let repo = ''
beforeEach(() => {
  repo = mkdtempSync(path.join(tmpdir(), 'ovs contract '))
})
afterEach(() => rmSync(repo, { recursive: true, force: true }))

it('names the build when the core is missing or older than its source, and takes a fresh one', () => {
  const bin = path.join(repo, 'ovs.exe')
  const src = path.join(repo, 'crates', 'ovs', 'src')
  expect(notToTest(bin, repo)).toContain('cargo build --release -p ovs')
  mkdirSync(src, { recursive: true })
  writeFileSync(path.join(src, 'main.rs'), '')
  writeFileSync(bin, '')
  utimesSync(bin, 1000, 1000)
  expect(notToTest(bin, repo)).toMatch(/main\.rs changed since.*cargo build --release -p ovs/)
  utimesSync(bin, new Date(), new Date(Date.now() + 5000))
  expect(notToTest(bin, repo)).toBeNull()
})

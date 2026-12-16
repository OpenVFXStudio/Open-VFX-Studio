// Each crate's integration tests are one binary (tests/all.rs; `autotests = false`), so Cargo no longer finds a test
// file by itself: one left out of all.rs, and not a [[test]] of its own, would never be built or run.
import { existsSync, readdirSync, readFileSync } from 'node:fs'
import path from 'node:path'
import { describe, expect, it } from 'vitest'

const root = path.resolve(__dirname, '..')
const crates = readdirSync(path.join(root, 'crates')).filter((c) => existsSync(path.join(root, 'crates', c, 'tests')))

describe('Rust integration tests', () => {
  it.each(crates)('%s: every tests/*.rs is a module of tests/all.rs or a [[test]] of its own', (crate) => {
    const dir = path.join(root, 'crates', crate)
    const all = readFileSync(path.join(dir, 'tests', 'all.rs'), 'utf8')
    const cargo = readFileSync(path.join(dir, 'Cargo.toml'), 'utf8')
    expect(cargo).toMatch(/^autotests = false$/m)
    expect(cargo).toContain('path = "tests/all.rs"')
    const modules = new Set([...all.matchAll(/^mod (\w+);/gm)].map((m) => m[1]))
    const own = new Set([...cargo.matchAll(/^path = "tests\/(\w+)\.rs"$/gm)].map((m) => m[1]))
    const files = readdirSync(path.join(dir, 'tests'))
      .filter((f) => f.endsWith('.rs') && f !== 'all.rs')
      .map((f) => f.slice(0, -3))
    const missing = files.filter((f) => !modules.has(f) && !own.has(f))
    expect(missing).toEqual([])
    // A file with a process of its own is not also a module (it would run twice).
    expect([...own].filter((f) => f !== 'all' && modules.has(f))).toEqual([])
  })
})

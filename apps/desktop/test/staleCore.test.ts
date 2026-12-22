import { mkdirSync, mkdtempSync, rmSync, utimesSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import path from 'node:path'
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { staleCore } from '../src/staleCore.js'

let root: string
const bin = () => path.join(root, 'target', 'release', 'ovs.exe')
/** A file of the workspace, last changed at second `at`. */
const file = (rel: string, at: number, text = '') => {
  const f = path.join(root, rel)
  mkdirSync(path.dirname(f), { recursive: true })
  writeFileSync(f, text)
  utimesSync(f, at, at)
  return f
}
/** What Cargo writes beside the binary: every file it is made from, spaces escaped. */
const depFile = (...files: string[]) => file('target/release/ovs.d', 100, `${bin()}: ${files.map((f) => f.replace(/ /g, '\\ ')).join(' ')}\n`)

beforeEach(() => {
  root = mkdtempSync(path.join(tmpdir(), 'ovs 내 소스-'))
  file('target/release/ovs.exe', 100)
})
afterEach(() => rmSync(root, { recursive: true, force: true }))

describe('a core built from the source', () => {
  it('is fine when nothing it is made from changed since', () => {
    depFile(file('crates/ovs/src/main.rs', 90), file('crates/ovs-tools/src/tools.json', 100))
    expect(staleCore(bin(), root)).toBeNull()
  })

  it('is old when a file it is made from is newer; the one line says which and what builds it', () => {
    depFile(file('crates/ovs/src/main.rs', 90), file('crates/ovs-tools/src/tools.json', 101))
    const said = staleCore(bin(), root)!
    expect(said).toContain(path.join('crates', 'ovs-tools', 'src', 'tools.json'))
    expect(said).toContain('cargo build --release -p ovs')
    expect(said).not.toContain('\n')
  })

  it('is old when a file it is made from is gone', () => {
    depFile(file('crates/ovs/src/main.rs', 90), path.join(root, 'crates/ovs/src/adapter.rs'))
    expect(staleCore(bin(), root)).toContain('adapter.rs')
  })

  it('a file it is not made from does not count: Cargo would not build again for it', () => {
    depFile(file('crates/ovs/src/main.rs', 90))
    file('crates/ovs/src/only_on_linux.rs', 500)
    file('crates/ovs/tests/all.rs', 500)
    expect(staleCore(bin(), root)).toBeNull()
  })

  it('without Cargo’s list (a copied binary) the Rust source decides', () => {
    file('crates/ovs/src/main.rs', 90)
    file('crates/ovs/tests/all.rs', 500)
    expect(staleCore(bin(), root)).toBeNull()
    file('crates/ovs-core/src/chat/mod.rs', 101)
    expect(staleCore(bin(), root)).toContain('mod.rs')
  })

  it('no core at all is not this question', () => {
    rmSync(bin())
    file('crates/ovs/src/main.rs', 500)
    expect(staleCore(bin(), root)).toBeNull()
  })
})

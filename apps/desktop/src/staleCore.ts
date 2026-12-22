// A run from the source starts target/release/ovs as it finds it. One built before the last change does what the source
// no longer does (an old core once installed a package the source had dropped), so it is not started.
import { existsSync, readdirSync, readFileSync, statSync } from 'node:fs'
import path from 'node:path'

const changed = (f: string): number | null => statSync(f, { throwIfNoEntry: false })?.mtimeMs ?? null

/** The files Cargo made `bin` from: its list beside the binary (`ovs.d`), else every Rust file of the crates. */
function madeFrom(bin: string, repoRoot: string): string[] {
  const list = bin.replace(/\.exe$/, '') + '.d'
  if (existsSync(list)) {
    const text = readFileSync(list, 'utf8').split(/\r?\n/)[0]!
    return text
      .slice(text.indexOf(': ') + 2)
      .split(/(?<!\\) +/)
      .filter(Boolean)
      .map((f) => f.replace(/\\ /g, ' '))
  }
  const crates = path.join(repoRoot, 'crates')
  if (!existsSync(crates)) return []
  return readdirSync(crates).flatMap((c) => {
    const src = path.join(crates, c, 'src')
    return existsSync(src) ? readdirSync(src, { recursive: true, encoding: 'utf8' }).filter((f) => f.endsWith('.rs')).map((f) => path.join(src, f)) : []
  })
}

/** Why the core at `bin` is not to be started, in one line; null when it is as new as what it is made from (or not there). */
export function staleCore(bin: string, repoRoot: string): string | null {
  const built = changed(bin)
  if (built === null) return null
  const newer = madeFrom(bin, repoRoot).find((f) => (changed(f) ?? Infinity) > built)
  return newer === undefined ? null : `older than the source (${path.relative(repoRoot, newer)} changed since). Build it: cargo build --release -p ovs`
}

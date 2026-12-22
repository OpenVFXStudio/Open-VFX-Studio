// Joins the MCP tool lists of two branches during a merge. Both lists grow in every branch, so git's line merge clashes
// nearly every time; this one works tool by tool, field by field, and sentence by sentence in a description.
//
//   git merge <branch>                 (clashes in the tool lists)
//   node scripts/merge-tools.mjs       writes and stages both lists, or names what both branches changed differently
//   node scripts/merge-tools.mjs --with fixes.json     {"generate/description": "the text to use", ...}
import { execFileSync } from 'node:child_process'
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'

const LISTS = ['crates/ovs-tools/src/tools.json', 'crates/ovs-mcp/tests/ts-tools-list.json']
const git = (...a) => execFileSync('git', a, { encoding: 'utf8', maxBuffer: 1 << 28, stdio: ['ignore', 'pipe', 'pipe'] })
const at = process.argv.indexOf('--with')
const fixes = at > 0 ? JSON.parse(readFileSync(process.argv[at + 1], 'utf8')) : {}
const clashes = []
const same = (a, b) => JSON.stringify(a) === JSON.stringify(b)
const isObject = (v) => v !== null && typeof v === 'object' && !Array.isArray(v)
const isNamed = (v) => Array.isArray(v) && v.length > 0 && v.every((x) => isObject(x) && typeof x.name === 'string')

/** `ours` with what `theirs` changed since `base`; undefined is "not there". */
function merge(base, ours, theirs, path) {
  if (same(ours, theirs) || same(base, theirs)) return ours
  if (same(base, ours)) return theirs
  // The second list keeps its tools under `tools`.
  const key = path.join('/').replace(/^tools\//, '')
  if (key in fixes) return fixes[key]
  if (isObject(ours) && isObject(theirs)) return keyed(isObject(base) ? base : {}, ours, theirs, path)
  if (isNamed(ours) && isNamed(theirs)) {
    const by = (l) => Object.fromEntries((l ?? []).map((t) => [t.name, t]))
    return Object.values(keyed(by(base), by(ours), by(theirs), path))
  }
  const plain = (v) => Array.isArray(v) && v.every((x) => !isObject(x) && !Array.isArray(x))
  if (plain(base) && plain(ours) && plain(theirs)) {
    return [...ours.filter((x) => theirs.includes(x) || !base.includes(x)), ...theirs.filter((x) => !base.includes(x) && !ours.includes(x))]
  }
  if ([base, ours, theirs].every((v) => typeof v === 'string')) {
    const text = sentences(base, ours, theirs)
    if (text !== undefined) return text
  }
  clashes.push({ key, base, ours, theirs })
  return ours
}

/** Two objects key by key, in our order; a key only they have goes after the one it follows there. */
function keyed(base, ours, theirs, path) {
  const order = Object.keys(ours)
  let after = -1
  for (const k of Object.keys(theirs)) {
    const i = order.indexOf(k)
    if (i >= 0) after = i
    else order.splice(++after, 0, k)
  }
  const out = {}
  for (const k of order) {
    const v = merge(base[k], ours[k], theirs[k], [...path, k])
    if (v !== undefined) out[k] = v
  }
  return out
}

/** A text three ways, a sentence a line (git's own merge); undefined when both changed the same one. */
function sentences(...texts) {
  const dir = mkdtempSync(join(tmpdir(), 'ovs-tools-'))
  try {
    const files = texts.map((t, i) => {
      const f = join(dir, String(i))
      writeFileSync(f, t.replace(/([.:;)]) (?=\S)/g, '$1 \n') + '\n')
      return f
    })
    const out = execFileSync('git', ['merge-file', '-p', '-q', files[1], files[0], files[2]], { encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] })
    return out.replace(/\r?\n/g, '')
  } catch {
    return undefined
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
}

process.chdir(git('rev-parse', '--show-toplevel').trim())
const theirsRef = process.env.THEIRS ?? 'MERGE_HEAD'
const baseRef = git('merge-base', 'HEAD', theirsRef).trim()
const out = LISTS.map((f) => {
  const [b, o, t] = [baseRef, 'HEAD', theirsRef].map((r) => JSON.parse(git('show', `${r}:${f}`)))
  return JSON.stringify(merge(b, o, t, []), null, 2) + '\n'
})
if (clashes.length > 0) {
  const seen = new Set()
  for (const c of clashes) {
    if (seen.has(c.key)) continue
    seen.add(c.key)
    console.error(`\nBoth changed ${c.key}\n  before: ${JSON.stringify(c.base)}\n  ours:   ${JSON.stringify(c.ours)}\n  theirs: ${JSON.stringify(c.theirs)}`)
  }
  console.error('\nNothing written. Give each one in a file: --with fixes.json {"tool/field": value}')
  process.exit(1)
}
LISTS.forEach((f, i) => writeFileSync(f, out[i]))
const [a, b] = LISTS.map((f) => JSON.parse(readFileSync(f, 'utf8')))
if (!same(a, b.tools)) console.error('The two lists differ from each other: look at them.')
git('add', '--', ...LISTS)
console.log(`${a.length} tools`)

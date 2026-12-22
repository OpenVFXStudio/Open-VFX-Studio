// Which words stand on the studio's buttons, read from the source (button-words.test.ts): every message inside a
// <button>, and those handed over as a button's words.
import { readdirSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import { en } from '../src/i18n/en'

const SRC = join(__dirname, '../src')
const files = (dir: string): string[] => readdirSync(dir, { withFileTypes: true }).flatMap((e) => (e.isDirectory() ? files(join(dir, e.name)) : /\.tsx?$/.test(e.name) ? [join(dir, e.name)] : []))

export const at = (dict: unknown, path: string): unknown => path.split('.').reduce<unknown>((o, k) => (o && typeof o === 'object' && Object.hasOwn(o, k) ? (o as Record<string, unknown>)[k] : undefined), dict)

/** The end of the tag that starts at `i` ('<'), past its attributes. */
function tagEnd(s: string, i: number): number {
  let depth = 0
  for (let j = i + 1; j < s.length; j++) {
    if (s[j] === '{') depth++
    else if (s[j] === '}') depth--
    else if (s[j] === '>' && !depth && s[j - 1] !== '=') return j
  }
  return s.length
}
/** JSX without its tags: what is left is text and expressions. */
function untagged(s: string): string {
  let out = ''
  for (let i = 0; i < s.length; i++) {
    if (s[i] === '<' && /[A-Za-z/>]/.test(s[i + 1] ?? '')) i = tagEnd(s, i)
    else out += s[i]
  }
  return out
}
/** The arguments of the call whose "(" is at `i`. */
function args(s: string, i: number): string[] {
  const out = ['']
  let depth = 0
  for (let j = i; j < s.length; j++) {
    const c = s[j]!
    if ('([{'.includes(c) && depth++ === 0) continue
    if (')]}'.includes(c) && --depth === 0) break
    if (c === ',' && depth === 1) out.push('')
    else out[out.length - 1] += c
  }
  return out
}

/** What a name stands for in a file: `const m = useT().looks`, `const c = m.recipe`, `(m: Messages)`. */
function names(s: string): Map<string, Set<string>> {
  const to = new Map<string, Set<string>>()
  const add = (n: string, p: string) => to.set(n, (to.get(n) ?? new Set()).add(p))
  for (const m of s.matchAll(/\bconst (\w+)(?:: \w+)? = (?:useT|t|words)\(\)((?:\.\w+)*)/g)) add(m[1]!, m[2]!.slice(1))
  for (const m of s.matchAll(/\b(\w+): Messages((?:\['\w+'\])*)/g)) add(m[1]!, m[2]!.replace(/\]\[/g, '.').replace(/[[\]']/g, ''))
  for (const m of s.matchAll(/\bconst (\w+) = (\w+)((?:\.\w+)+)\s*$/gm)) for (const p of [...(to.get(m[2]!) ?? [])]) add(m[1]!, `${p}${m[3]}`.replace(/^\./, ''))
  return to
}

const NOT_BUTTONS = /role="(?:radio|tab|menuitem\w*|option|treeitem)"/

/** Message paths on buttons, each with the files it is used in. */
export function buttonWords(): Map<string, Set<string>> {
  const found = new Map<string, Set<string>>()
  for (const file of files(SRC)) {
    if (/[\\/]i18n[\\/]/.test(file)) continue
    const s = readFileSync(file, 'utf8')
    const to = names(s)
    const said: string[] = []
    for (const m of s.matchAll(/<button\b/g)) {
      const open = tagEnd(s, m.index)
      if (s[open - 1] === '/' || NOT_BUTTONS.test(s.slice(m.index, open))) continue
      said.push(untagged(s.slice(open + 1, s.indexOf('</button>', open))))
    }
    for (const m of s.matchAll(/\baskConfirm\(/g)) said.push(...args(s, m.index + 'askConfirm'.length).slice(1, 3))
    for (const m of s.matchAll(/\bbuttons\(/g)) said.push(...args(s, m.index + 'buttons'.length).slice(1))
    for (const m of s.matchAll(/\bok=\{([^{}]*)\}/g)) said.push(m[1]!)
    for (const text of said)
      for (const c of text.matchAll(/(?<![\w.'"`])(\w+)(\(\))?((?:\.\w+)+)/g)) {
        const bases = c[2] ? ['useT', 't', 'words'].includes(c[1]!) ? [''] : [] : [...(to.get(c[1]!) ?? [])]
        for (const b of bases) {
          const path = `${b}${c[3]}`.replace(/^\./, '')
          const v = at(en, path)
          if (typeof v === 'string' || typeof v === 'function') found.set(path, (found.get(path) ?? new Set()).add(file.slice(SRC.length + 1).replace(/\\/g, '/')))
          else if (v && typeof v === 'object') for (const [k, x] of Object.entries(v)) if (typeof x === 'string') found.set(`${path}.${k}`, (found.get(`${path}.${k}`) ?? new Set()).add(file.slice(SRC.length + 1).replace(/\\/g, '/')))
        }
      }
  }
  return found
}

/** A message as it is read, its names and numbers as short as they can be. */
export function said(v: unknown): string {
  if (typeof v !== 'function') return String(v)
  const f = v as (...a: unknown[]) => string
  return f(...Array.from({ length: Math.max(f.length, 1) }, () => 1))
}

// Which English each translated text was made from. Every language has a list in apps/studio/src/i18n/made-from/<id>.json:
// a text's place in the words, and a short hash of the English it was made from. A test (apps/studio/test/made-from.test.ts)
// names each text whose English has changed since. Who changes an English text changes the other languages with it, then
// marks them as made again:
//
//   node scripts/words.mjs                          what is stale, in every language
//   node scripts/words.mjs all menu.file            these are right again, in every language
//   node scripts/words.mjs de menu.file closing     these, or all under them, in one language
//   node scripts/words.mjs ko --all                 a whole language, after reading it
//
// The words are the studio's (`menu.file`), the desktop shell's (`shell:dialogs.quit`) and those of the page after signing
// in (`page:done.title`).
import { createHash } from 'node:crypto'
import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { createRequire } from 'node:module'
import path from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..')
const MADE = path.join(ROOT, 'apps/studio/src/i18n/made-from')

/** What a text says: a string, or the pieces of text in a function that makes one, whatever its quotes. */
function said(v) {
  if (typeof v !== 'function') return String(v)
  const code = v.toString()
  const out = []
  // Reads quoted text from `i` up to its end; `${…}` in a template is code again.
  const text = (i) => {
    const q = code[i++]
    let s = ''
    while (i < code.length && code[i] !== q) {
      if (code[i] === '\\') {
        const m = /^\\(?:u\{([0-9a-fA-F]+)\}|u([0-9a-fA-F]{4})|x([0-9a-fA-F]{2})|([\s\S]))/.exec(code.slice(i, i + 12))
        const hex = m[1] ?? m[2] ?? m[3]
        s += hex ? String.fromCodePoint(parseInt(hex, 16)) : ({ n: '\n', t: '\t', r: '\r' }[m[4]] ?? m[4])
        i += m[0].length
      } else if (q === '`' && code[i] === '$' && code[i + 1] === '{') {
        s += '{}'
        i = script(i + 2, '}')
      } else s += code[i++]
    }
    if (s) out.push(s)
    return i + 1
  }
  const script = (i, end) => {
    for (let depth = 0; i < code.length; ) {
      const c = code[i]
      if (c === end && depth === 0) return i + 1
      if (c === '{') depth++
      if (c === '}') depth--
      if (c === '"' || c === "'" || c === '`') i = text(i)
      else i++
    }
    return i
  }
  script(0, '')
  return out.sort().join('\n')
}

/** Every text by its place: { 'menu.file': 'File', … }. */
export function flatten(words, at = '') {
  if (typeof words !== 'object' || words === null) return { [at]: said(words) }
  return Object.assign({}, ...Object.entries(words).map(([k, v]) => flatten(v, at ? `${at}${at.endsWith(':') ? '' : '.'}${k}` : k)))
}

export const hash = (text) => createHash('sha256').update(text).digest('hex').slice(0, 8)

/** All of a language: the studio's words, the shell's, the sign-in page's. */
export const texts = ({ studio, shell, page }) => ({ ...flatten(studio), ...flatten(shell, 'shell:'), ...flatten(page, 'page:') })

/** The places whose English changed since the text was made, or that the list does not know. */
export const stale = (english, made) => Object.entries(english).filter(([k, v]) => made[k] !== hash(v)).map(([k]) => k)

export const madeFrom = (id) => {
  const file = path.join(MADE, `${id}.json`)
  return existsSync(file) ? JSON.parse(readFileSync(file, 'utf8')) : {}
}
export const page = (id) => JSON.parse(readFileSync(path.join(ROOT, `crates/ovs-core/assets/signed-in/${id}.json`), 'utf8'))

/** The English of everything and the languages there are, read from the sources with the esbuild the shell is built with. */
async function load() {
  const { build } = createRequire(path.join(ROOT, 'apps/desktop/package.json'))('esbuild')
  const r = await build({
    stdin: {
      contents: `export { MESSAGES } from './apps/studio/src/i18n/prefs'
        export { shellWords, LANGS } from './apps/desktop/src/shellWords'`,
      resolveDir: ROOT,
      loader: 'ts',
    },
    bundle: true,
    write: false,
    platform: 'node',
    format: 'esm',
    charset: 'utf8',
    // The words as they are written, also when this runs on a Mac (i18n/computer.ts changes them there).
    define: { 'navigator.platform': '""' },
  })
  const { MESSAGES, shellWords } = await import(`data:text/javascript;base64,${Buffer.from(r.outputFiles[0].contents).toString('base64')}`)
  return { english: texts({ studio: MESSAGES.en, shell: shellWords('en'), page: page('en') }), langs: Object.keys(MESSAGES).filter((l) => l !== 'en') }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const [which, ...places] = process.argv.slice(2)
  const { english, langs } = await load()
  if (which && which !== 'all' && !langs.includes(which)) throw new Error(`no language ${which}: ${langs.join(', ')}`)
  if (which && !places.length) throw new Error('say which texts are right again, or --all')
  for (const p of places) if (p !== '--all' && !Object.keys(english).some((k) => k === p || k.startsWith(`${p}.`) || (p.endsWith(':') && k.startsWith(p)))) throw new Error(`no text ${p}`)
  for (const id of which && which !== 'all' ? [which] : langs) {
    const made = madeFrom(id)
    if (which) {
      const again = (k) => places.some((p) => p === '--all' || k === p || k.startsWith(`${p}.`) || (p.endsWith(':') && k.startsWith(p)))
      const next = Object.fromEntries(Object.entries(english).flatMap(([k, v]) => (again(k) ? [[k, hash(v)]] : k in made ? [[k, made[k]]] : [])))
      mkdirSync(MADE, { recursive: true })
      writeFileSync(path.join(MADE, `${id}.json`), `${JSON.stringify(next, null, 1)}\n`)
    }
    const left = stale(english, madeFrom(id))
    console.log(left.length ? `${id}: ${left.length} stale\n  ${left.join('\n  ')}` : `${id}: all ${Object.keys(english).length} texts are made from today's English`)
  }
}

// Every translated text says today's English (scripts/words.mjs keeps which English each was made from).
import { describe, expect, it } from 'vitest'
import { hash, flatten, madeFrom, page, stale, texts } from '../../../scripts/words.mjs'
import { LANGS, shellWords } from '../../desktop/src/shellWords'
import { LANGUAGES, MESSAGES } from '../src/i18n/prefs'
import waiting from '../src/i18n/made-from/waiting.json'

const others = LANGUAGES.map((l) => l.id).filter((id) => id !== 'en')
const all = (id: (typeof LANGUAGES)[number]['id']) => texts({ studio: MESSAGES[id], shell: shellWords(id), page: page(id) })

describe('the words of every language', () => {
  it('are in the studio, the shell and the page after signing in alike', () => {
    expect([...LANGS].sort()).toEqual(LANGUAGES.map((l) => l.id).sort())
    for (const id of others) expect(Object.keys(all(id)).sort(), id).toEqual(Object.keys(all('en')).sort())
  })

  it.each(others)('%s: none is made from an English text that has changed since (translate it, then `node scripts/words.mjs <language> <text>`)', (id) => {
    // Korean comes with the English; the others may wait (src/i18n/waiting.ts).
    expect(stale(all('en'), madeFrom(id)).sort()).toEqual(id === 'ko' ? [] : waiting)
  })

  it.each(others)('%s: its list holds no text that is gone', (id) => {
    const now = all('en')
    expect(Object.keys(madeFrom(id)).filter((k) => !(k in now))).toEqual([])
  })
})

describe('what counts as changed', () => {
  const words = { a: 'Export', b: { files: (n: number) => (n === 1 ? '1 file' : `${n} files`), it: ["It's", 'x'] } }
  const made = Object.fromEntries(Object.entries(flatten(words)).map(([k, v]) => [k, hash(v)]))
  it('a text, one in a function, and a new one', () => {
    expect(stale(flatten(words), made)).toEqual([])
    expect(stale(flatten({ ...words, a: 'Export video' }), made)).toEqual(['a'])
    expect(stale(flatten({ ...words, b: { ...words.b, files: (n: number) => (n === 1 ? '1 clip' : `${n} files`) } }), made)).toEqual(['b.files'])
    expect(stale(flatten({ ...words, c: 'New' }), made)).toEqual(['c'])
  })
  it('not how a function is written', () => {
    const files = (count: number) => {
      if (count === 1) return "1 file"
      return `${count} files`
    }
    expect(stale(flatten({ ...words, b: { ...words.b, files } }), made)).toEqual([])
    expect(flatten({ q: () => `a ${[1].map(() => `b\n${'c'}`).join('')} \u00e9` }).q).toBe(['b\n{}', 'c', 'a {} é'].sort().join('\n'))
  })
})

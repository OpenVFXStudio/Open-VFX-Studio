// What keeps OVS able to speak a further language: no code asks which one it is, or writes a number, a date or a list
// the way one of them does.
import { readdirSync, readFileSync } from 'node:fs'
import { join, relative } from 'node:path'
import { describe, expect, it } from 'vitest'
import { formatsOf, typedNumber } from '../src/i18n/format'
import { longer, longWords } from '../src/i18n/long'
import { LANGUAGES } from '../src/i18n/prefs'
import { KNOWN } from '../src/i18n/tags'

const ROOT = join(__dirname, '../../..')
const files = (dir: string): string[] =>
  readdirSync(join(ROOT, dir), { recursive: true, encoding: 'utf8' })
    .filter((f) => /\.tsx?$/.test(f) && !/\.d\.ts$/.test(f))
    .map((f) => relative(ROOT, join(ROOT, dir, f)).replaceAll('\\', '/'))
const SOURCES = ['apps/studio/src', 'apps/desktop/src', ...readdirSync(join(ROOT, 'packages')).map((p) => `packages/${p}/src`)].flatMap((d) => {
  try {
    return files(d)
  } catch {
    return []
  }
})

/** Lines of the sources that match, "file:line text"; comments left out. */
const found = (rule: RegExp, not: readonly string[] = []): string[] =>
  SOURCES.filter((f) => !not.includes(f)).flatMap((f) =>
    readFileSync(join(ROOT, f), 'utf8')
      .split(/\r?\n/)
      .flatMap((line, i) => (!/^\s*(\/\/|\/?\*)/.test(line) && rule.test(line) ? [`${f}:${i + 1} ${line.trim()}`] : [])),
  )
const TAGS = KNOWN.map((l) => l.id).filter((id) => id !== 'en')

describe('the sources', () => {
  it('are read', () => {
    expect(SOURCES.length).toBeGreaterThan(200)
    for (const f of ['apps/studio/src/cardWords.ts', 'apps/desktop/src/language.ts', 'packages/scene/src/effect-header.ts']) expect(SOURCES).toContain(f)
  })

  it('never ask whether the language is Korean, or any one of them (say it in the dictionary, or by language in format.ts)', () => {
    const tag = `['"\`](?:${TAGS.join('|')})['"\`]`
    expect(found(new RegExp(`[=!]==?\\s*${tag}|${tag}\\s*[=!]==?|case ${tag}\\s*:`))).toEqual([])
  })

  it("read a page's older Korean words in three places only: its header's readers and cardWords.ts", () => {
    expect(found(/\.ko\b|\[['"]ko['"]\]/, ['packages/scene/src/effect-header.ts', 'apps/studio/src/cardWords.ts', 'apps/studio/src/words/fields.ts'])).toEqual([])
  })

  it('write lists, dates and numbers through i18n/format.ts', () => {
    const dictionaries = readdirSync(join(ROOT, 'apps/studio/src/i18n')).map((f) => `apps/studio/src/i18n/${f}`)
    // Dates and numbers of the browser with no language, or one of its own; ", " between names.
    expect(found(/\.toLocale(String|DateString|TimeString)\(|new Intl\./, dictionaries).filter((l) => l.startsWith('apps/studio'))).toEqual([])
    expect(found(/\.join\(', '\)/, dictionaries).filter((l) => l.startsWith('apps/studio'))).toEqual([])
  })
})

describe('formats', () => {
  const f = Object.fromEntries(KNOWN.map((l) => [l.id, formatsOf(l.id)])) as Record<(typeof KNOWN)[number]['id'], ReturnType<typeof formatsOf>>
  const plain = (s: string) => s.replace(/[\u00a0\u202f]/g, ' ')

  it('numbers and sizes: the point or the comma, and the unit apart', () => {
    expect([f.en.num(1234.56), f.de.num(1234.56), plain(f.fr.num(1234.56))]).toEqual(['1,234.6', '1.234,6', '1 234,6'])
    expect([f.en.num(4, 1, true), f.de.num(4, 1, true)]).toEqual(['4.0', '4,0'])
    expect([f.en.gb(4.32), f.ko.gb(4.32), f.ja.gb(4.32), f.de.gb(4.32), f.fr.gb(4.32)]).toEqual(['4.3\u00a0GB', '4.3\u00a0GB', '4.3\u00a0GB', '4,3\u00a0GB', '4,3\u00a0Go'])
    expect([f.en.gb(24, 1, true), f.en.mb(12), f.en.kb(3)]).toEqual(['24.0\u00a0GB', '12\u00a0MB', '3\u00a0KB'])
    expect([f.en.kb(850), f.en.mb(34)]).toEqual(['850\u00a0KB', '34\u00a0MB'])
    expect([f.en.percent(45.4), f.ko.percent(45), plain(f.de.percent(45))]).toEqual(['45%', '45%', '45 %'])
  })

  it('a size to decide by: one short number, small ones in MB', () => {
    expect([33.5, 10, 9.949, 3.514, 1, 0.9996, 0.9, 0.0098, 0.001, 0.0004].map(f.en.size).map(plain)).toEqual(['34 GB', '10 GB', '9.9 GB', '3.5 GB', '1 GB', '1 GB', '900 MB', '10 MB', '1 MB', '< 1 MB'])
    expect([f.de.size(3.514), f.fr.size(3.514), f.fr.size(0.0098), f.ko.size(3.514)].map(plain)).toEqual(['3,5 GB', '3,5 Go', '10 Mo', '3.5 GB'])
  })

  it('lists', () => {
    expect([f.en.list(['a', 'b', 'c']), f.ko.list(['a', 'b']), f.ja.list(['a', 'b']), f['zh-Hans'].list(['a', 'b']), f.fr.list([])]).toEqual(['a, b, c', 'a, b', 'a、b', 'a、b', ''])
    expect([f.de.and(['a', 'b', 'c']), f.es.and(['a', 'b'])]).toEqual(['a, b und c', 'a y b'])
  })

  it('days: a short name, unless that is one letter', () => {
    const wed = new Date(2026, 11, 23, 15, 30)
    expect(KNOWN.map((l) => f[l.id].weekday(wed))).toEqual(['Wed', '수요일', '水曜日', '周三', '週三', 'mié', 'qua.', 'mer.', 'Mi'])
    expect([f.en.date(wed), f.en.date(wed, 'short'), f.de.date(wed, 'short'), f.ko.date(wed)]).toEqual(['Dec 23, 2026', 'Dec 23', '23. Dez.', '2026년 12월 23일'])
    expect([plain(f.en.time(wed)), f.de.time(wed)]).toEqual(['3:30 PM', '15:30'])
  })

  it('counts by the plural rules', () => {
    const clip = { one: 'clip', other: 'clips' }
    expect([0, 1, 2].map((n) => f.fr.count(n, clip))).toEqual(['clip', 'clip', 'clips'])
    expect(f.en.count(1_000_000, clip)).toBe('clips')
    expect(f.ko.count(1, { other: '개' })).toBe('개')
  })

  it('puts sentences one after another as the language does, and ends one that has no end', () => {
    expect(formatsOf('en').sentences(['One', 'Two.', 'Kept:', 'a, b'])).toBe('One. Two. Kept: a, b')
    expect(formatsOf('de').sentences(['Eins.', null, 'Zwei.'])).toBe('Eins. Zwei.')
    expect(formatsOf('ja').sentences(['一つ', '二つ。', '残り：', 'a'])).toBe('一つ。二つ。残り：a')
    expect(formatsOf('zh-Hans').sentences(['一（12 GB）', '二。', ''])).toBe('一（12 GB）。二。')
  })

  it('quotes a word as the language does', () => {
    expect(['en', 'ko', 'es', 'zh-Hans', 'zh-Hant', 'ja', 'de', 'fr'].map((l) => formatsOf(l).quote('a'))).toEqual(['“a”', '“a”', '“a”', '“a”', '「a」', '「a」', '„a“', '«\u00a0a\u00a0»'])
  })

  it('a typed number: a comma or a point for the decimals', () => {
    expect(['1.5', '1,5', '-,5', '+2', ' 3 ', '1e3', '0,', '−3,5'].map(typedNumber)).toEqual([1.5, 1.5, -0.5, 2, 3, 1000, 0, -3.5])
    for (const bad of ['', ' ', '-', ',', '1,2,3', '1.234,5', 'a']) expect(typedNumber(bad), bad).toBeNaN()
  })
})

describe('fields for a number', () => {
  it('are never the browser\'s own, which takes the comma or the point of its own language only (ui/NumberField.tsx)', () => {
    expect(found(/type=["']number["']/)).toEqual([])
    expect(found(/Number\(.*replace\(',', '\.'\)/)).toEqual([])
  })
})

describe('the long language', () => {
  it('is 40 % longer, with what a text is given and its places as they are', () => {
    const say = longWords({ a: 'Export video', b: (name: string, n: number) => `${name}: ${n} clips of {version}`, c: ['Save'] })
    expect(say.a).toBe(longer('Export video'))
    expect(say.a.normalize('NFD').replace(/[^a-z ]/gi, '')).toMatch(/^Ee+xpo+rt vi+de+o+$/)
    expect(say.b('Eine Datei', 3)).toContain('Eine Datei: 3 c')
    expect(say.b('x.mp4', 3)).toContain('{version}')
    for (const t of ['Export', 'Open the settings of this project', 'Undo']) expect(longer(t).length).toBeGreaterThanOrEqual(Math.floor(t.length * 1.35))
    expect(longer('4K · 60')).toBe('4K · 60')
  })
  it('is never offered', () => {
    expect(LANGUAGES.map((l) => l.id)).not.toContain('en-x-long')
    expect(() => new Intl.NumberFormat('en-x-long')).not.toThrow()
  })
})

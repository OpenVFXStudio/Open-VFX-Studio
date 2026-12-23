// Numbers, sizes, dates and lists as a language writes them, from the browser's Intl. The studio's code calls
// `formats()` (format.ts); a dictionary (de.ts …) and the desktop shell use `formatsOf('de')`. Never `.join(', ')`, `toFixed`
// or a bare toLocaleString in a text people read (test/languages.test.ts finds some of them).

type When = Date | number | string
export type Formats = {
  /** 1234.5 → "1,234.5"; at most `digits` after the point (1), `fixed`: exactly that many. */
  num(n: number, digits?: number, fixed?: boolean): string
  /** "4.3 GB", "4,3 Go": a no-break space between, so the unit never starts a line. */
  gb(n: number, digits?: number, fixed?: boolean): string
  mb(n: number): string
  /** A size to decide by, from GB: "3.5 GB", "33 GB", "10 MB", "< 1 MB". */
  size(gb: number): string
  kb(n: number): string
  /** 0-100 → "45%", "45 %". */
  percent(n: number): string
  /** Names side by side, no "and": "a, b", "a、b". */
  list(parts: readonly string[]): string
  /** "a, b and c". */
  and(parts: readonly string[]): string
  /** "Dec 23, 2026"; without the year for `short`. */
  date(t: When, short?: 'short'): string
  dateTime(t: When): string
  /** "3:30 PM". */
  time(t: When): string
  /** "Wed", "수요일": the short name, the full one where that is a single letter. */
  weekday(t: When): string
  /** Sentences one after another: a space between, none after "。"; one without an end gets it. Empty ones are left out. */
  sentences(parts: readonly (string | false | null | undefined)[]): string
  /** A name or a word of another language inside a sentence, in this one's quotes: “a”, „a“, « a », 「a」. */
  quote(s: string): string
  /** The name of a language, by its tag: "ko" → "Korean". */
  language(tag: string): string
  /** For sorting names: "Clip 2" before "Clip 10". */
  compare(a: string, b: string): number
  /** The word for a number of things: `count(n, { one: 'clip', other: 'clips' })` ("many" and others where a language has them). */
  count(n: number, words: Partial<Record<Intl.LDMLPluralRule, string>> & { other: string }): string
}

/** The quotes of the languages that do not write “a”. */
const QUOTES: Record<string, readonly [string, string]> = { de: ['„', '“'], fr: ['«\u00a0', '\u00a0»'], ja: ['「', '」'], 'zh-Hant': ['「', '」'] }

/** The languages that write "。" and no space after it. */
const FULL_WIDTH = ['ja', 'zh-Hans', 'zh-Hant']

function make(lang: string): Formats {
  const quotes = QUOTES[lang] ?? ['“', '”']
  const once = <T>(f: () => T) => {
    let v: T | undefined
    return () => (v ??= f())
  }
  const day = (o: Intl.DateTimeFormatOptions) => once(() => new Intl.DateTimeFormat(lang, o))
  const num = (n: number, digits = 1, fixed = false) => new Intl.NumberFormat(lang, { maximumFractionDigits: digits, minimumFractionDigits: fixed ? digits : 0 }).format(n)
  // The unit's own name (GB, Go), always apart from the number: Intl writes "4.3GB" in Korean.
  const unitName = (unit: string) => once(() => new Intl.NumberFormat(lang, { style: 'unit', unit }).formatToParts(1).find((p) => p.type === 'unit')?.value ?? unit)
  const [gb, mb, kb] = [unitName('gigabyte'), unitName('megabyte'), unitName('kilobyte')]
  const mega = (n: number) => `${num(n)}\u00a0${mb()}`
  const and = once(() => new Intl.ListFormat(lang, { type: 'conjunction' }))
  // Between the first two of three: a comma in most, "、" in Japanese and Chinese.
  const between = once(() => new Intl.ListFormat(lang, { type: 'conjunction' }).formatToParts(['a', 'b', 'c'])[1]!.value)
  const percent = once(() => new Intl.NumberFormat(lang, { style: 'percent' }))
  const plural = once(() => new Intl.PluralRules(lang))
  const [full, short, both, time, week, weekday] = [day({ year: 'numeric', month: 'short', day: 'numeric' }), day({ month: 'short', day: 'numeric' }), day({ dateStyle: 'medium', timeStyle: 'short' }), day({ hour: 'numeric', minute: '2-digit' }), day({ weekday: 'short' }), day({ weekday: 'long' })]
  const names = once(() => new Intl.Collator(lang, { numeric: true, sensitivity: 'base' }))
  const languages = once(() => new Intl.DisplayNames(lang, { type: 'language' }))
  const at = (t: When) => (t instanceof Date ? t : new Date(t))
  return {
    num,
    gb: (n, digits, fixed) => `${num(n, digits, fixed)}\u00a0${gb()}`,
    mb: mega,
    size: (n) => (n >= 0.9995 ? `${num(n, n >= 9.95 ? 0 : 1)}\u00a0${gb()}` : n >= 0.001 ? mega(Math.round(n * 1000)) : `<\u00a0${mega(1)}`),
    kb: (n) => `${num(n)}\u00a0${kb().replace('kB', 'KB')}`,
    percent: (n) => percent().format(n / 100),
    list: (parts) => parts.join(between()),
    and: (parts) => and().format(parts),
    date: (t, s) => (s ? short() : full()).format(at(t)),
    dateTime: (t) => both().format(at(t)),
    time: (t) => time().format(at(t)),
    weekday: (t) => {
      const s = week().format(at(t))
      return s.length > 1 ? s : weekday().format(at(t))
    },
    sentences: (parts) => {
      const all = parts.filter((p): p is string => !!p)
      const [end, space] = FULL_WIDTH.includes(lang) ? ['。', ''] : ['.', ' ']
      return all.map((p, i) => (i === all.length - 1 ? p : (/[.!?…:。！？：]$/.test(p) ? p : p + end) + (/[。！？：]$/.test(p) ? '' : /[.!?…:]$/.test(p) ? ' ' : space))).join('')
    },
    quote: (s) => quotes[0] + s + quotes[1],
    language: (tag) => languages().of(tag) ?? tag,
    compare: (a, b) => names().compare(a, b),
    count: (n, words) => words[plural().select(n)] ?? words.other,
  }
}

const made = new Map<string, Formats>()
export function formatsOf(lang: string): Formats {
  let f = made.get(lang)
  if (!f) made.set(lang, (f = make(lang)))
  return f
}

/** A number somebody typed, with a point or a comma for the decimals; NaN when it is none. Every field of the studio reads
 *  through this one (ui/NumberField.tsx has the plain ones), and they show the point. */
export const typedNumber = (text: string): number => {
  const typed = text.trim().replace(/^[−–]/, '-')
  const n = typed === '' ? NaN : Number(typed.replace(/^([+-]?\d*),(\d*)$/, '$1.$2'))
  return Number.isFinite(n) ? n : NaN
}

const signs = new Intl.Segmenter('en', { granularity: 'grapheme' })
/** The letters of a text as a reader counts them: an emoji, or a letter with its marks, is one. */
export const letters = (text: string): string[] => [...signs.segment(text)].map((g) => g.segment)

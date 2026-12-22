// Numbers, sizes, dates and lists as a language writes them, from the browser's Intl. Code calls `formats()` at
// the moment it needs one (a component with `useT()` is drawn again when the language changes); a dictionary (de.ts …) uses `formatsOf('de')`. Never `.join(', ')`,
// `toFixed` or a bare toLocaleString in a text people read (test/languages.test.ts finds some of them).
import { useStudio } from '../store'

type When = Date | number | string
export type Formats = {
  /** 1234.5 → "1,234.5"; at most `digits` after the point (1), `fixed`: exactly that many. */
  num(n: number, digits?: number, fixed?: boolean): string
  /** "4.3 GB", "4,3 Go". */
  gb(n: number, digits?: number): string
  mb(n: number): string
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
  /** For sorting names: "Clip 2" before "Clip 10". */
  compare(a: string, b: string): number
  /** The word for a number of things: `count(n, { one: 'clip', other: 'clips' })` ("many" and others where a language has them). */
  count(n: number, words: Partial<Record<Intl.LDMLPluralRule, string>> & { other: string }): string
}

function make(lang: string): Formats {
  const once = <T>(f: () => T) => {
    let v: T | undefined
    return () => (v ??= f())
  }
  const day = (o: Intl.DateTimeFormatOptions) => once(() => new Intl.DateTimeFormat(lang, o))
  const num = (n: number, digits = 1, fixed = false) => new Intl.NumberFormat(lang, { maximumFractionDigits: digits, minimumFractionDigits: fixed ? digits : 0 }).format(n)
  // The unit's own name (GB, Go), always apart from the number: Intl writes "4.3GB" in Korean.
  const unitName = (unit: string) => once(() => new Intl.NumberFormat(lang, { style: 'unit', unit }).formatToParts(1).find((p) => p.type === 'unit')?.value ?? unit)
  const [gb, mb, kb] = [unitName('gigabyte'), unitName('megabyte'), unitName('kilobyte')]
  const and = once(() => new Intl.ListFormat(lang, { type: 'conjunction' }))
  // Between the first two of three: a comma in most, "、" in Japanese and Chinese.
  const between = once(() => new Intl.ListFormat(lang, { type: 'conjunction' }).formatToParts(['a', 'b', 'c'])[1]!.value)
  const percent = once(() => new Intl.NumberFormat(lang, { style: 'percent' }))
  const plural = once(() => new Intl.PluralRules(lang))
  const [full, short, both, time, week, weekday] = [day({ year: 'numeric', month: 'short', day: 'numeric' }), day({ month: 'short', day: 'numeric' }), day({ dateStyle: 'medium', timeStyle: 'short' }), day({ hour: 'numeric', minute: '2-digit' }), day({ weekday: 'short' }), day({ weekday: 'long' })]
  const names = once(() => new Intl.Collator(lang, { numeric: true, sensitivity: 'base' }))
  const at = (t: When) => (t instanceof Date ? t : new Date(t))
  return {
    num,
    gb: (n, digits) => `${num(n, digits)} ${gb()}`,
    mb: (n) => `${num(n)} ${mb()}`,
    kb: (n) => `${num(n)} ${kb().replace('kB', 'KB')}`,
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

/** For the language shown now. */
export const formats = (): Formats => formatsOf(useStudio.getState().lang)

/** A number somebody typed, with a point or a comma for the decimals; NaN when it is none. Fields show the point. */
export const typedNumber = (text: string): number => (text.trim() === '' ? NaN : Number(text.trim().replace(/^([+-]?\d*),(\d+)$/, '$1.$2')))

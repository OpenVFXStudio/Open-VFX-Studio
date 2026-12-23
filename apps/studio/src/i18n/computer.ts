// What the computer and its keys are called: the dictionaries say PC, Ctrl and Alt; on a Mac they are a Mac, ⌘ and ⌥. One function for every language, so that no
// translation is written twice; how each ends a word after it is in ENDINGS.

/** Korean endings follow the sound before them: PC (피시) ends open, Mac (맥) closed. */
const ENDINGS: Record<string, string> = { 는: '은', 가: '이', 를: '을', 와: '과', 로: '으로', 예: '이에', 라: '이라' }
const PC = /\bPC(?![A-Za-z0-9_])([는가를와로예라])?/g
const asMac = (s: string): string =>
  s
    .replace(PC, (_, end?: string) => `Mac${end ? ENDINGS[end] : ''}`)
    .replace(/\b(Ctrl|Strg)\+/g, '⌘')
    .replace(/\bAlt([+-])/g, '⌥$1')

/** Stands for the PC in a name somebody gave (a model, a file) while the sentence around it is changed. */
const HELD = '\uE000'
const hold = (v: unknown): unknown => (typeof v === 'string' ? v.replaceAll('PC', HELD) : v)

/** Texts that mean another computer than this one. */
const OTHERS = new Set(['elsewhere'])

export function forComputer<T>(words: T, mac: boolean): T {
  if (!mac) return words
  const walk = (v: unknown): unknown => {
    if (typeof v === 'string') return asMac(v)
    if (typeof v === 'function') {
      return (...args: unknown[]) => {
        const said: unknown = (v as (...a: unknown[]) => unknown)(...args.map(hold))
        return typeof said === 'string' ? asMac(said).replaceAll(HELD, 'PC') : said
      }
    }
    if (Array.isArray(v)) return v.map(walk)
    if (v && typeof v === 'object' && Object.getPrototypeOf(v) === Object.prototype) return Object.fromEntries(Object.entries(v).map(([k, x]) => [k, OTHERS.has(k) ? x : walk(x)]))
    return v
  }
  return walk(words) as T
}

// A made-up language to see whether the screens have room (docs/DESIGN.md §7 of Open-VFX-Studio-dev): the English, 40 % longer, with
// accents. For us only, never in Settings: with `localStorage['ovs.devLong'] = '1'` the studio starts in it (main.tsx).
import { useStudio } from '../store'
import { en } from './en'
import { MESSAGES, type Lang } from './prefs'

/** A tag Intl takes, so numbers and dates are the English ones. */
const LONG = 'en-x-long'
const ACCENT: Record<string, string> = { a: 'á', e: 'é', i: 'í', o: 'ö', u: 'ü', A: 'Á', E: 'É', I: 'Í', O: 'Ö', U: 'Ü' }

/** "Export video" → "Éxpöörrt vídéöö": every vowel with its mark, some again until it is 40 % longer; `{…}` and `keep` stay. */
export function longer(text: string, keep: readonly string[] = []): string {
  const kept = [...keep.filter((k) => /[a-z]/i.test(k)), '\\{[^}]*\\}'].map((k, i, all) => (i === all.length - 1 ? k : k.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')))
  return text
    .split(new RegExp(`(${kept.join('|')})`))
    .map((part, i) => (i % 2 ? part : stretched(part)))
    .join('')
}
function stretched(text: string): string {
  const letters = [...text]
  const at = letters.flatMap((c, i) => (c in ACCENT ? [i] : []))
  if (!at.length) return text
  const more = Math.ceil([...text.replace(/[^a-z]/gi, '')].length * 0.4)
  const times = new Map<number, number>()
  for (let k = 0; k < more; k++) times.set(at[k % at.length]!, (times.get(at[k % at.length]!) ?? 0) + 1)
  return letters.map((c, i) => (c in ACCENT ? ACCENT[c]! + ACCENT[c]!.toLowerCase().repeat(times.get(i) ?? 0) : c)).join('')
}

export function longWords<T>(words: T): T {
  if (typeof words === 'string') return longer(words) as T
  if (typeof words === 'function')
    return ((...args: unknown[]) => {
      const out: unknown = words(...args)
      return typeof out === 'string' ? longer(out, args.flat().filter((a): a is string => typeof a === 'string' && a.length > 1)) : out
    }) as T
  if (Array.isArray(words)) return words.map(longWords) as T
  if (typeof words === 'object' && words !== null) return Object.fromEntries(Object.entries(words).map(([k, v]) => [k, longWords(v)])) as T
  return words
}

export function startLong(): void {
  const all = MESSAGES as Record<string, typeof en>
  all[LONG] = longWords(en)
  useStudio.setState({ lang: LONG as Lang })
  document.documentElement.lang = LONG
}

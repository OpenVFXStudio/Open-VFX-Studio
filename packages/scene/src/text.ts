// Text helpers: type-on, splitting into words and letters (graphemes), counters.
const segmenter =
  typeof Intl !== 'undefined' && 'Segmenter' in Intl ? new Intl.Segmenter(undefined, { granularity: 'grapheme' }) : null

/** Letters as the reader sees them (emoji and Hangul stay whole). */
export function splitLetters(text: string): string[] {
  return segmenter ? Array.from(segmenter.segment(text), (s) => s.segment) : Array.from(text)
}

export function splitWords(text: string): string[] {
  return text.trim().split(/\s+/).filter(Boolean)
}

/** The part of `text` typed so far at progress 0..1. */
export function typeOn(text: string, progress: number): string {
  const letters = splitLetters(text)
  const n = Math.floor(Math.min(1, Math.max(0, progress)) * letters.length + 1e-9)
  return letters.slice(0, n).join('')
}

/** A number counting from `from` to `to`, formatted. */
export function countUp(
  from: number,
  to: number,
  progress: number,
  opts: { decimals?: number; separator?: string } = {},
): string {
  const p = Math.min(1, Math.max(0, progress))
  const fixed = (from + (to - from) * p).toFixed(opts.decimals ?? 0)
  if (!opts.separator) return fixed
  const [int, frac] = fixed.split('.')
  const grouped = int!.replace(/\B(?=(\d{3})+(?!\d))/g, opts.separator)
  return frac === undefined ? grouped : `${grouped}.${frac}`
}

// A project's name as the wall shows it: one to three lines of large letters that fill the room they have. Only numbers;
// home/Still.tsx writes it as text, home/stage as solid letters.

import { letters } from '../i18n/format'

export type NameLine = {
  text: string
  /** The size of its letters in px, and how far its middle is above the middle of the whole. */
  size: number
  y: number
  width: number
}
export type SetName = { lines: NameLine[]; width: number; height: number }

/** How wide a text is in letters of size 1. */
export type Measure = (text: string) => number
/** How far a text goes over the height of its letters and under its line, in letters of size 1. */
export type Reach = (text: string) => { up: number; down: number }

/** Of a line's size, what its letters are high (a line of Hangul or Latin, without the room under it). */
export const TALL = 0.92
const GAP = 0.1
/** No longer word than this stays whole (graphemes), and no longer name than MOST is written out. */
const LONG_WORD = 14
const MOST = 48

/** The words of a name; one longer than a line can bear is cut, and a script that writes none (Japanese, Chinese) may
 *  break between any two of its letters. */
function pieces(name: string): { text: string; space: boolean }[] {
  return name.split(/\s+/).filter(Boolean).flatMap((word) => {
    const all = letters(word)
    if (all.length > 5 && /[\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}]/u.test(word)) {
      // A small kana, a long mark or a closing mark never begins a line.
      const parts: string[] = []
      for (const l of all) {
        if (parts.length && /^[ぁぃぅぇぉっゃゅょァィゥェォッャュョー、。，．！？」』）\p{Script=Latin}\p{N}]/u.test(l)) parts[parts.length - 1] += l
        else parts.push(l)
      }
      return parts.map((text, i) => ({ text, space: i === 0 }))
    }
    if (all.length <= LONG_WORD) return [{ text: word, space: true }]
    return Array.from({ length: Math.ceil(all.length / 12) }, (_, i) => ({ text: all.slice(i * 12, i * 12 + 12).join(''), space: i === 0 }))
  })
}

const join = (p: { text: string; space: boolean }[]) => p.map((x, i) => (i && x.space ? ' ' : '') + x.text).join('')

/** Every way to put the pieces on `n` lines. */
function* ways(p: { text: string; space: boolean }[], n: number): Generator<string[]> {
  if (n === 1) return void (yield [join(p)])
  for (let i = 1; i <= p.length - n + 1; i++) for (const rest of ways(p.slice(i), n - 1)) yield [join(p.slice(0, i)), ...rest]
}

/**
 * The name in a room of `width` × `height` px. On one line wherever its letters are then at least `large` px; else on as
 * many as make them largest (at most three), set to one width where their sizes stay near each other. `tallness`: how
 * high a letter is, of its size. `reach`: what stands over a letter gets room of its own, in the first line and between two.
 */
export function setName(name: string, room: { width: number; height: number }, large: number, measure: Measure, tallness = TALL, reach: Reach = () => ({ up: 0, down: 0 })): SetName {
  const all = letters(name.trim())
  const text = all.length > MOST ? `${all.slice(0, MOST - 1).join('').trim()}…` : all.join('')
  const words = pieces(text)
  /** The room over each line, for lines of these sizes; `gap`: between two where no mark stands. */
  const over = (lines: string[], sizes: number[], gap: number) =>
    lines.map((l, i) => {
      const up = reach(l).up * sizes[i]!
      return i && up ? Math.max(gap, up + (reach(lines[i - 1]!).down * sizes[i - 1]!) + 0.05 * sizes[i]!) : i ? gap : up
    })
  const sum = (n: number[]) => n.reduce((a, b) => a + b, 0)
  const fit = (lines: string[]) => {
    const w = Math.max(...lines.map(measure), 0.01)
    return Math.min(room.width / w, room.height / (lines.length * tallness + sum(over(lines, lines.map(() => 1), GAP))))
  }
  const whole = join(words)
  let best = { lines: [whole], size: fit([whole]) }
  if (best.size < large) {
    let points = best.size
    for (let n = 2; n <= Math.min(3, words.length); n++)
      for (const lines of ways(words.length > 24 ? words.reduce<typeof words>((s, w, i) => (i % 2 && s.length ? [...s.slice(0, -1), { ...s.at(-1)!, text: s.at(-1)!.text + (w.space ? ' ' : '') + w.text }] : [...s, w]), []) : words, n)) {
        const size = fit(lines)
        const wide = lines.map(measure)
        // Lines much shorter than others look torn; one line more has to be worth it.
        const p = size * (1 - 0.12 * (1 - Math.min(...wide) / Math.max(...wide))) * (1 - 0.04 * (n - 1))
        if (p > points) {
          points = p
          best = { lines, size }
        }
      }
  }
  const wide = best.lines.map(measure)
  const gap = GAP * best.size
  let sizes = best.lines.map(() => best.size)
  if (best.lines.length > 1 && Math.max(...wide) / Math.min(...wide) <= 1.75) {
    const tall = wide.reduce((n, w) => n + tallness / w, 0)
    let width = Math.min(room.width, (room.height - gap * (wide.length - 1)) / tall)
    const high = () => sum(over(best.lines, wide.map((w) => width / w), gap)) + width * tall
    // With marks the room between the lines grows with them.
    for (let i = 0; i < 12 && high() > room.height + 0.1; i++) width *= room.height / high()
    sizes = wide.map((w) => width / w)
  }
  const above = over(best.lines, sizes, gap)
  const height = sizes.reduce((n, s) => n + s * tallness, 0) + sum(above)
  let y = height / 2
  const lines = best.lines.map((l, i) => {
    const size = sizes[i]!
    y -= above[i]!
    const line = { text: l, size, y: y - (size * tallness) / 2, width: wide[i]! * size }
    y -= size * tallness
    return line
  })
  return { lines, width: Math.max(...lines.map((l) => l.width)), height }
}

/** The heavy letters of the system, by language: none of our own is shipped for any script. */
const BY_LANG: Record<string, string> = {
  ko: "'Malgun Gothic', 'Apple SD Gothic Neo'",
  ja: "'Yu Gothic UI', 'Hiragino Sans', 'Noto Sans CJK JP'",
  'zh-Hans': "'Microsoft YaHei UI', 'PingFang SC', 'Noto Sans CJK SC'",
  'zh-Hant': "'Microsoft JhengHei UI', 'PingFang TC', 'Noto Sans CJK TC'",
}
export const nameFont = (lang: string): string => {
  const own = BY_LANG[lang]
  const rest = Object.values(BY_LANG).filter((f) => f !== own)
  return `'Segoe UI Variable Display', 'Segoe UI', -apple-system, BlinkMacSystemFont, ${own ? `${own}, ` : ''}${String(rest)}, system-ui, sans-serif`
}

let pen: CanvasRenderingContext2D | null | undefined
/** Measures with the system's letters; without a canvas (tests) about what they are. */
export function measureIn(font: string): Measure {
  pen ??= typeof document === 'undefined' ? null : document.createElement('canvas').getContext('2d')
  const p = pen
  if (!p) return (text) => letters(text).reduce((n, l) => n + (/[ -~]/.test(l) ? 0.58 : 0.95), 0)
  return (text) => {
    p.font = `800 100px ${font}`
    return (p.measureText(text).width / 100) * 0.95
  }
}

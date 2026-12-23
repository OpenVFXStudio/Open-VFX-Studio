// The chapter markers of a video as the list YouTube makes its chapters from, and what YouTube would not take. Pure; the
// Rust `chapters.rs` (ovs-project) says the same, and conformance/plan/chapters.json pins both.
import type { Marker } from './schema.js'

/** YouTube's rules: this many chapters at least, each this many seconds or longer. */
export const CHAPTERS_MIN = 3
export const CHAPTER_SEC = 10

/** Why YouTube shows no chapters: too few; the first is not at 00:00; one without a name, or shorter than 10 s (`at`: its
 *  time, as written in the list). */
export type ChapterProblem = { why: 'few' | 'first' } | { why: 'name' | 'short'; at: string }
export type Chapters = { text: string; problem?: ChapterProblem }

/** `sec` whole seconds as YouTube reads them: 01:05, and 1:01:05 from an hour on. */
function said(sec: number): string {
  const two = (n: number) => String(n).padStart(2, '0')
  const [h, m, s] = [Math.floor(sec / 3600), Math.floor(sec / 60) % 60, sec % 60]
  return h > 0 ? `${h}:${two(m)}:${two(s)}` : `${two(m)}:${two(s)}`
}

/**
 * The chapters of the part `[from, to)` (frames) of a video, one a line, or null when it has none. The part begins with the
 * chapter that runs there. Times are cut to whole seconds, never rounded up past the chapter's start.
 */
export function chaptersOf(markers: readonly Marker[], fps: number, from: number, to: number): Chapters | null {
  const all = markers.filter((m) => m.kind === 'chapter' && m.at < to).sort((a, b) => a.at - b.at)
  // Of those at or before the part's start only the last one still runs.
  const first = Math.max(0, all.filter((m) => m.at <= from).length - 1)
  const list = all.slice(first).map((m) => ({ sec: Math.floor((Math.max(m.at, from) - from) / fps + 1e-6), name: m.label.replace(/\s+/g, ' ').trim() }))
  if (list.length === 0) return null
  const text = list.map((c) => `${said(c.sec)} ${c.name}`.trimEnd()).join('\n')
  const problem = ((): ChapterProblem | undefined => {
    if (list.length < CHAPTERS_MIN) return { why: 'few' }
    if (list[0]!.sec !== 0) return { why: 'first' }
    const nameless = list.find((c) => c.name === '')
    if (nameless) return { why: 'name', at: said(nameless.sec) }
    const end = Math.floor((to - from) / fps + 1e-6)
    const short = list.find((c, i) => (list[i + 1]?.sec ?? end) - c.sec < CHAPTER_SEC)
    return short && { why: 'short', at: said(short.sec) }
  })()
  return { text, ...(problem ? { problem } : {}) }
}

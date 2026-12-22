// The words of a caption with their times (`CaptionItem.words`): pieces of its text, in order, that together are the text
// exactly, spaces included. A piece is what the speech model gave, never found by looking for spaces: Japanese and Chinese
// have none, and a Korean word keeps its particle. Times are frames from the caption's start, so a move changes nothing; they
// may lie outside the caption (a trim and its way back lose nothing). The Rust twin is ovs-project caption_words.rs;
// conformance/captions/words.json pins both, so nothing here goes by a rule only one of the two languages has.
export type CaptionWord = { text: string; start: number; end: number }

const within = (c: number, ranges: readonly (readonly [number, number])[]) => ranges.some(([a, b]) => c >= a && c <= b)
const isSpace = (c: number) => within(c, [[9, 13], [32, 32], [0xa0, 0xa0], [0x1680, 0x1680], [0x2000, 0x200a], [0x2028, 0x2029], [0x202f, 0x202f], [0x205f, 0x205f], [0x3000, 0x3000]])
const isHiragana = (c: number) => within(c, [[0x3040, 0x309f]])
/** Chinese characters and katakana: with hiragana, what is written without spaces between words. */
const isHan = (c: number) => within(c, [[0x3005, 0x3007], [0x30a0, 0x30ff], [0x31f0, 0x31ff], [0x3400, 0x4dbf], [0x4e00, 0x9fff], [0xf900, 0xfaff], [0xff66, 0xff9f], [0x20000, 0x3ffff]])
const isMark = (c: number) => within(c, [[33, 47], [58, 64], [91, 96], [123, 126], [0xa1, 0xa1], [0xab, 0xab], [0xb7, 0xb7], [0xbb, 0xbb], [0xbf, 0xbf], [0x2010, 0x2027], [0x2030, 0x205e], [0x3001, 0x3003], [0x3008, 0x3011], [0x3014, 0x301f], [0xff01, 0xff0f], [0xff1a, 0xff20], [0xff3b, 0xff40], [0xff5b, 0xff65]])
const OPENS = new Set([...'([{<¿¡«“‘‹「『（［｛〈《【〔'].map((c) => c.codePointAt(0)!))
const unspaced = (c: number) => isHan(c) || isHiragana(c)
const isLetter = (c: number) => !isSpace(c) && !isMark(c)

const blank = (s: string): boolean => codes(s).every(isSpace)
const codes = (s: string): number[] => [...s].map((c) => c.codePointAt(0)!)
const text = (cs: readonly number[]): string => {
  let out = ''
  for (const c of cs) out += String.fromCodePoint(c)
  return out
}
/** A capital as its small letter, one for one. */
const small = (c: number): number => {
  const l = [...String.fromCodePoint(c).toLowerCase()]
  return l.length === 1 ? l[0]!.codePointAt(0)! : c
}

function piecesOf(cs: readonly number[]): number[][] {
  const japanese = cs.some(isHiragana)
  const out: number[][] = []
  let now: number[] = []
  /** The last character that is no space, of the piece being made; -1: it has none yet. */
  let last = -1
  const begins = (c: number, before: number): boolean => {
    if (last < 0) return false
    if (isSpace(before)) return !isSpace(c)
    if (isSpace(c) || OPENS.has(last)) return false
    if (OPENS.has(c)) return unspaced(last) || isMark(last)
    if (isMark(c)) return false
    // Between a script without spaces and one with them; within one, where a phrase begins.
    if (isMark(last)) return unspaced(c)
    if (unspaced(c) !== unspaced(last)) return true
    return japanese ? isHan(c) && isHiragana(last) : isHan(c)
  }
  cs.forEach((c, i) => {
    if (i > 0 && begins(c, cs[i - 1]!)) {
      // The spaces before a word are its own.
      let keep = now.length
      while (keep > 0 && isSpace(now[keep - 1]!)) keep--
      out.push(now.slice(0, keep))
      now = now.slice(keep)
      last = -1
    }
    now.push(c)
    if (!isSpace(c)) last = c
  })
  if (last < 0 && out.length) out[out.length - 1]!.push(...now)
  else if (now.length) out.push(now)
  return out
}

/** `s` in pieces to give times to when no model says what its words are: at its spaces, and in Japanese and Chinese where a
 *  phrase or a character begins. A piece has the spaces before it. */
export const wordPieces = (s: string): string[] => piecesOf(codes(s)).map(text)

/** Shares the frames from `from` to `to` out by how many letters each piece has. */
function spread(pieces: readonly number[][], from: number, to: number): CaptionWord[] {
  const letters = pieces.map((p) => Math.max(1, p.filter(isLetter).length))
  const all = letters.reduce((a, b) => a + b, 0)
  const len = Math.max(0, to - from)
  let said = 0
  const at = () => from + Math.floor((2 * len * said + all) / (2 * all))
  return pieces.map((p, i) => {
    const start = at()
    said += letters[i]!
    return { text: text(p), start, end: at() }
  })
}

/** Words for a caption nobody measured: its time shared out evenly. None for a text with nothing but spaces. */
export const evenWords = (s: string, duration: number): CaptionWord[] | null => (blank(s) ? null : spread(piecesOf(codes(s)), 0, duration))

/** What a word is known by: its letters, small, without the marks and spaces around them. */
function coreOf(cs: readonly number[]): number[] {
  let [a, b] = [0, cs.length]
  while (a < b && !isLetter(cs[a]!)) a++
  while (b > a && !isLetter(cs[b - 1]!)) b--
  return cs.slice(a, b).map(small)
}

/** Whether two characters side by side belong to one word of a script with spaces. */
const oneWord = (a: number | undefined, b: number | undefined): boolean => a !== undefined && b !== undefined && isLetter(a) && isLetter(b) && !(unspaced(a) || unspaced(b))

type Found = { word: number; from: number; to: number }
/** More places than this to look at, and the text is taken as a new one. */
const MOST_PLACES = 4000

/** The words that are still in the new text, in order, as many letters of them as there can be. */
function stay(cores: readonly number[][], now: readonly number[]): Found[] {
  const low = now.map(small)
  const places: Found[] = []
  cores.forEach((core, word) => {
    if (!core.length) return
    for (let from = 0; from + core.length <= low.length; from++) {
      const to = from + core.length
      if (core.every((c, i) => low[from + i] === c) && !oneWord(low[from - 1], low[from]) && !oneWord(low[to - 1], low[to])) places.push({ word, from, to })
    }
  })
  if (places.length > MOST_PLACES) return []
  const best: { letters: number; before: number }[] = []
  let end = -1
  places.forEach((p, i) => {
    let [letters, before] = [0, -1]
    for (let j = 0; j < i; j++) if (places[j]!.word < p.word && places[j]!.to <= p.from && best[j]!.letters > letters) [letters, before] = [best[j]!.letters, j]
    best.push({ letters: letters + p.to - p.from, before })
    if (end < 0 || best[i]!.letters > best[end]!.letters) end = i
  })
  const out: Found[] = []
  for (; end >= 0; end = best[end]!.before) out.unshift(places[end]!)
  return out
}

/**
 * The words of a caption whose text is now `now`: those that stay keep their times; what was written in place of others gets
 * theirs, one for one when there are as many, else shared out; what is new between two words gets the time between them, or
 * where there is none a part of the word beside it. Null for a text with nothing but spaces.
 */
export function retext(words: readonly CaptionWord[], now: string, duration: number): CaptionWord[] | null {
  if (blank(now)) return null
  if (!words.length) return evenWords(now, duration)
  const cs = codes(now)
  const kept = stay(words.map((w) => coreOf(codes(w.text))), cs)
  const out: { piece: number[]; start: number; end: number }[] = []
  const put = (pieces: readonly number[][], times: readonly { start: number; end: number }[]) => pieces.forEach((piece, i) => out.push({ piece, start: times[i]!.start, end: times[i]!.end }))
  let at = 0
  for (let k = 0; k <= kept.length; k++) {
    const here = kept[k]
    const to = here ? here.from : cs.length
    // The marks right after a word are its own, and those right before the next one, with its spaces, are that one's.
    if (k > 0) while (at < to && !isSpace(cs[at]!) && !unspaced(cs[at]!) && !OPENS.has(cs[at]!)) out[out.length - 1]!.piece.push(cs[at++]!)
    let lead = to
    if (here) {
      while (lead > at && isMark(cs[lead - 1]!)) lead--
      while (lead > at && isSpace(cs[lead - 1]!)) lead--
    }
    const fresh = cs.slice(at, lead)
    let next = here ? words[here.word]! : undefined
    const last = out[out.length - 1]
    if (fresh.some(isLetter)) {
      const gone = words.slice(k > 0 ? kept[k - 1]!.word + 1 : 0, here ? here.word : words.length)
      const pieces = piecesOf(fresh)
      const from = gone.length ? gone[0]!.start : last ? last.end : Math.min(0, next!.start)
      const until = gone.length ? gone[gone.length - 1]!.end : next ? next.start : Math.max(duration, from)
      if (gone.length === pieces.length) put(pieces, gone)
      else if (until - from >= pieces.length || (!last && !next)) put(pieces, spread(pieces, from, until))
      else if (last) {
        const share = [last.piece, ...pieces]
        out.pop()
        put(share, spread(share, last.start, Math.max(until, last.end)))
      } else {
        const times = spread([...pieces, cs.slice(lead, here!.to)], from, next!.end)
        put(pieces, times)
        next = times[times.length - 1]!
      }
    } else if (last) last.piece.push(...fresh)
    else if (here) lead = at
    else put([fresh], [{ start: words[0]!.start, end: words[words.length - 1]!.end }])
    if (here) {
      out.push({ piece: cs.slice(lead, here.to), start: next!.start, end: next!.end })
      at = here.to
    }
  }
  return out.map((o) => ({ text: text(o.piece), start: o.start, end: o.end }))
}

/** The words `by` frames later in their caption (its start moved that much earlier). */
export const shiftWords = (words: readonly CaptionWord[], by: number): CaptionWord[] => words.map((w) => ({ ...w, start: w.start + by, end: w.end + by }))

/** The words with the frames `from` to `to` (of the caption) taken out: what follows them comes that much sooner. */
export function cutWords(words: readonly CaptionWord[], from: number, to: number): CaptionWord[] {
  const at = (t: number) => (t <= from ? t : t < to ? from : t - (to - from))
  return words.map((w) => ({ ...w, start: at(w.start), end: at(w.end) }))
}

const trimmed = (words: readonly CaptionWord[]): { text: string; words: CaptionWord[] } => {
  const out = words.map((w) => ({ ...w }))
  const [first, last] = [out[0]!, out[out.length - 1]!]
  const strip = (w: CaptionWord, end: 0 | -1) => {
    const cs = codes(w.text)
    while (cs.length && isSpace(cs.at(end)!)) cs.splice(end, 1)
    w.text = text(cs)
  }
  strip(first, 0)
  strip(last, -1)
  return { text: out.map((w) => w.text).join(''), words: out }
}

/** A caption cut in two at frame `at`: each word goes with its middle. Null when all of them are on one side: then both
 *  pieces keep the whole text. */
export function splitWords(words: readonly CaptionWord[], at: number): [{ text: string; words: CaptionWord[] }, { text: string; words: CaptionWord[] }] | null {
  const k = words.findIndex((w) => w.start + w.end >= 2 * at)
  if (k <= 0) return null
  return [trimmed(words.slice(0, k)), trimmed(shiftWords(words.slice(k), -at))]
}

/** A word on the timeline as it is drawn: it is the one being said from frame `at` until the next one is. */
export type SaidWord = { text: string; at: number }

/** Whether a look shows which word is said. */
export const followsWords = (look: { spoken?: string | undefined; reveal?: boolean | undefined } | undefined): boolean => look?.reveal === true || (look?.spoken ?? 'none') !== 'none'

/** The words of a caption that starts at `start`, for a look that shows which one is said; undefined for any other. */
export const saidWords = (look: Parameters<typeof followsWords>[0], words: readonly CaptionWord[] | undefined, start: number): SaidWord[] | undefined =>
  words && followsWords(look) ? words.map((w) => ({ text: w.text, at: start + w.start })) : undefined

/** Which word is being said at a frame; -1 before the first. */
export function wordAt(words: readonly SaidWord[], frame: number): number {
  let k = words.length - 1
  while (k >= 0 && words[k]!.at > frame) k--
  return k
}

/** Why these are no words of `s`; null when they are. */
export function wordsIssue(words: readonly CaptionWord[], s: string): string | null {
  if (words.map((w) => w.text).join('') !== s) return "the words must make the caption's text exactly, spaces included"
  if (words.some((w) => w.text === '')) return 'a word has a text'
  if (words.some((w, i) => w.end < w.start || (i > 0 && w.start < words[i - 1]!.start))) return 'words go in the order they are spoken, each from its start to its end'
  return null
}

import { readFileSync } from 'node:fs'
import { describe, expect, it } from 'vitest'
import { cutWords, evenWords, ItemSchema, retext, splitWords, wordPieces, wordsIssue, type CaptionWord } from '../src/index.js'

type W = [text: string, start: number, end: number]
const words = (ws: readonly W[]): CaptionWord[] => ws.map(([text, start, end]) => ({ text, start, end }))
const short = (ws: readonly CaptionWord[] | null): W[] | null => ws && ws.map((w) => [w.text, w.start, w.end])
const cases = JSON.parse(readFileSync(new URL('../../../conformance/captions/words.json', import.meta.url), 'utf8')) as {
  pieces: { text: string; pieces: string[] }[]
  even: { text: string; duration: number; words: W[] | null }[]
  retexts: { words: W[]; text: string; duration: number; to: W[] | null }[]
  splits: { words: W[]; at: number; to: [string, W[]][] | null }[]
  cuts: { words: W[]; from: number; to: number; left: W[] }[]
}
const en: W[] = [['One', 0, 15], [' two', 15, 30], [' three', 45, 60], [' four.', 60, 75]]

describe('the words of a caption', () => {
  it('are as the shared cases say', () => {
    for (const c of cases.pieces) expect(wordPieces(c.text)).toEqual(c.pieces)
    for (const c of cases.even) expect(short(evenWords(c.text, c.duration))).toEqual(c.words)
    for (const c of cases.retexts) expect([c.text, short(retext(words(c.words), c.text, c.duration))]).toEqual([c.text, c.to])
    for (const c of cases.splits) expect(splitWords(words(c.words), c.at)?.map((p) => [p.text, short(p.words)]) ?? null).toEqual(c.to)
    for (const c of cases.cuts) expect(short(cutWords(words(c.words), c.from, c.to))).toEqual(c.left)
  })

  it('always make the text exactly, in order, whatever is written', () => {
    for (const c of cases.retexts) {
      const to = retext(words(c.words), c.text, c.duration)
      if (to) expect([c.text, wordsIssue(to, c.text)]).toEqual([c.text, null])
    }
    // A seeded walk over what people do: words dropped, put in, swapped, marks and spaces.
    let seed = 7
    const next = (n: number) => (seed = (seed * 48271) % 2147483647) % n
    const bits = ['one', 'two', ' ', '  ', ',', '.', '"', '가나', '東京', 'に', 'three', '(', ')', 'x', '\n']
    for (let i = 0; i < 400; i++) {
      const text = Array.from({ length: next(12) }, () => bits[next(bits.length)]!).join('')
      const from = evenWords(Array.from({ length: 1 + next(8) }, () => bits[next(bits.length)]!).join(' '), next(60)) ?? words(en)
      const to = retext(from, text, 60)
      if (to) expect([text, wordsIssue(to, text)]).toEqual([text, null])
      else expect(text.trim()).toBe('')
    }
  })

  it('keep their times through a new spelling, and what is new goes between', () => {
    const to = (t: string) => short(retext(words(en), t, 90))
    expect(to('One two, tree four.')).toEqual([['One', 0, 15], [' two,', 15, 30], [' tree', 45, 60], [' four.', 60, 75]])
    expect(to('One two and a three four.')).toEqual([['One', 0, 15], [' two', 15, 30], [' and', 30, 41], [' a', 41, 45], [' three', 45, 60], [' four.', 60, 75]])
    expect(to('three four')).toEqual([['three', 45, 60], [' four', 60, 75]])
    expect(to('   ')).toBeNull()
  })

  it('go in the project file as they are', () => {
    const item = { id: 'k', type: 'caption', start: 0, duration: 90, text: 'One two three four.', style: 'default', words: words(en) }
    expect(ItemSchema.parse({ ...item, version: 1 })).toMatchObject({ words: item.words })
    expect(ItemSchema.safeParse({ ...item, version: 1, text: 'One' }).success).toBe(false)
  })
})

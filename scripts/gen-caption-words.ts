// Writes conformance/captions/words.json: what packages/project/src/caption-words.ts does to a caption's words. See
// conformance/README.md for the format.
//
//   pnpm exec tsx scripts/gen-caption-words.ts          (re-running must leave `git diff` empty)
import { mkdirSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { cutWords, evenWords, retext, splitWords, wordPieces, type CaptionWord } from '../packages/project/src/index.js'

type W = [text: string, start: number, end: number]
const words = (ws: readonly W[]): CaptionWord[] => ws.map(([text, start, end]) => ({ text, start, end }))
const short = (ws: readonly CaptionWord[] | null): W[] | null => ws && ws.map((w) => [w.text, w.start, w.end])

const pieces = [
  'One two  three, four! ', '오늘은 학교에 "안" 갔어요.', '今日は東京タワーに行きました。「楽しかった」！', '今天天气很好，我们去公园吧。', 'AI技術で動画を作る', '(yes) no — maybe…', 'สวัสดี ครับ', 'a\nb', '👍🏽 ok',
].map((text) => ({ text, pieces: wordPieces(text) }))
const even = ([['One two three', 60], ['가 나다라', 7], ['   ', 30], ['… !', 30], ['a b c d e', 2]] as const).map(([text, duration]) => ({ text, duration, words: short(evenWords(text, duration)) }))

const en: W[] = [['One', 0, 15], [' two', 15, 30], [' three', 45, 60], [' four.', 60, 75]]
const ko: W[] = [['학교', 2, 10], [' 갔다', 10, 20]]
const ja: W[] = [['今日は', 0, 10], ['東京に', 10, 20], ['行きます', 20, 40]]
const texts: [W[], string][] = [
  ...['One two three four.', 'one TWO, three four!', 'One two, tree four.', 'One two and a three four.', 'One two three and four.', 'three four', 'So one two', 'Something else', 'Totally new words here now', 'One two three four. Bye now', 'A one two three four', 'One — two three four', '(One) two "three" four', 'Two one four three', 'One two three four.  ', '  ', '...', 'Four', 'Ones twos threes'].map((t): [W[], string] => [en, t]),
  [ko, '학교에 갔다'], [ko, '학교 안 갔다'], [ko, '어제 학교 갔다'],
  [ja, '今日東京に行きます'], [ja, '今日は大阪に行きます'], [ja, '今日は東京に行きます。'],
  [[['a', 0, 0], [' b', 0, 0]], 'x a b'], [[['go', -20, -5], [' on', -5, 200]], 'go right on'],
  [[['la', 0, 10], [' la', 10, 20], [' la', 20, 30]], 'la la'],
]
const retexts = texts.map(([ws, text]) => ({ words: ws, text, duration: 90, to: short(retext(words(ws), text, 90)) }))
const splits = [40, 22, 23, 1, 80, 60].map((at) => ({ words: en, at, to: splitWords(words(en), at)?.map((p) => [p.text, short(p.words)]) ?? null }))
const cuts = ([[10, 50], [0, 5], [70, 100]] as const).map(([from, to]) => ({ words: en, from, to, left: short(cutWords(words(en), from, to)) }))

const OUT = join(dirname(fileURLToPath(import.meta.url)), '..', 'conformance', 'captions')
mkdirSync(OUT, { recursive: true })
const list = (name: string, cases: object[]) => `  ${JSON.stringify(name)}: [\n${cases.map((c) => `    ${JSON.stringify(c)}`).join(',\n')}\n  ]`
writeFileSync(join(OUT, 'words.json'), `{\n${Object.entries({ pieces, even, retexts, splits, cuts }).map(([k, v]) => list(k, v)).join(',\n')}\n}\n`)

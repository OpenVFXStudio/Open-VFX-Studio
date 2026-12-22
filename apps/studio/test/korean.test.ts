// Korean as DESIGN.md §7 has it: no particle that leaves the choice to the reader after a name or a number, and one word
// for each thing.
import { expect, it } from 'vitest'
import { MESSAGES } from '../src/i18n/prefs'

const all: [string, string][] = []
const walk = (o: object, at: string) => {
  for (const [k, v] of Object.entries(o)) v && typeof v === 'object' ? walk(v, `${at}${k}.`) : all.push([at + k, String(v)])
}
walk(MESSAGES.ko, '')
const holding = (what: RegExp) => all.filter(([, text]) => what.test(text)).map(([k, text]) => `${k}: ${text}`)

it('never writes both particles', () => {
  expect(holding(/이\(가\)|가\(이\)|을\(를\)|를\(을\)|은\(는\)|는\(은\)|[와과]\([과와]\)|\(으\)로|\(이\)[라나며]/)).toEqual([])
})

it('puts the right one after a number', () => {
  const said = [2, 3, 10].map((n) => MESSAGES.ko.techniques.exists('x', n))
  expect(said.map((s) => s.slice(s.indexOf('이것을')))).toEqual([
    '이것을 버전 3으로 저장할까요? 버전 2는 남아 있어요.',
    '이것을 버전 4로 저장할까요? 버전 3은 남아 있어요.',
    '이것을 버전 11로 저장할까요? 버전 10은 남아 있어요.',
  ])
  expect([1, 4].map((n) => MESSAGES.ko.techniques.pinned(n))).toEqual(['이 프로젝트는 버전 1을 써요.', '이 프로젝트는 버전 4를 써요.'])
})

it('has one word for the playhead, and one for stop', () => {
  expect(holding(/재생 위치|플레이헤드|재생선/)).toEqual([])
  expect(all.filter(([k, text]) => /(^|\.)(stop|stopped)$/.test(k) && /중지|멈춤/.test(text))).toEqual([])
})

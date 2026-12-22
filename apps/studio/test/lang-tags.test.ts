// Which language a computer gets: the system's tags, in their order, and only languages that have a dictionary.
import { describe, expect, it } from 'vitest'
import { LANGUAGES, MESSAGES, resolveLang } from '../src/i18n/prefs'
import { firstOf, KNOWN, langOfTag } from '../src/i18n/tags'

const ALL = KNOWN.map((l) => l.id)

describe('system language tags', () => {
  it.each([
    ['ja', 'ja'], ['ja-JP', 'ja'],
    ['zh', 'zh-Hans'], ['zh-CN', 'zh-Hans'], ['zh-SG', 'zh-Hans'], ['zh-Hans-HK', 'zh-Hans'],
    ['zh-TW', 'zh-Hant'], ['zh-HK', 'zh-Hant'], ['zh-MO', 'zh-Hant'], ['zh-Hant-CN', 'zh-Hant'], ['zh_TW', 'zh-Hant'],
    ['es-419', 'es'], ['es-ES', 'es'], ['pt', 'pt-BR'], ['pt-PT', 'pt-BR'], ['pt-BR', 'pt-BR'],
    ['fr-CA', 'fr'], ['de-AT', 'de'], ['ko-KR', 'ko'], ['en-GB', 'en'],
  ])('%s leads to %s', (tag, id) => expect(langOfTag(tag)).toBe(id))

  it('one it does not know leads nowhere', () => {
    expect(langOfTag('it-IT')).toBeNull()
    expect(langOfTag('')).toBeNull()
  })

  it('the first in the order of the system wins, English last', () => {
    expect(firstOf(['it-IT', 'de-CH', 'fr'], ALL)).toBe('de')
    expect(firstOf(['it-IT'], ALL)).toBe('en')
    expect(firstOf(['en-US', 'ja'], ALL)).toBe('en')
    // Known, but without a dictionary: the next one.
    expect(firstOf(['ja-JP', 'ko-KR'], ['en', 'ko'])).toBe('ko')
  })
})

it('only languages with a dictionary are offered, each by its own name', () => {
  expect(LANGUAGES.map((l) => l.id)).toEqual(ALL.filter((id) => id in MESSAGES))
  for (const id of ALL) if (!(id in MESSAGES)) expect(resolveLang('system', [id])).toBe('en')
})

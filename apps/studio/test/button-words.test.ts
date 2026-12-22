// A button is one or two words, the action alone (DESIGN.md §0 and §6): what else has to be known stands beside it or in
// its tooltip, and only a menu's commands end in "…".
import { describe, expect, it } from 'vitest'
import { shellText } from '../../desktop/src/language'
import { en } from '../src/i18n/en'
import { ko } from '../src/i18n/ko'
import { at, buttonWords, said } from './button-words'

/** On a button, and longer or with "…" all the same. */
const EXCEPT: Record<string, string> = {
  'welcome.format': 'a value: the size and frame rate a new project gets',
  'colour.matching': 'what the button is doing, while it does it',
  'chat.connecting': 'what the button is doing, while it does it',
  'conversations.earlier': 'the heading of a part that folds away, with its counts',
  'chat.keepInOvs': 'an answer in the agent’s setup',
  'chat.useKeyInstead': 'an answer in the agent’s setup',
  'chat.handOver': 'an answer in the agent’s setup',
}
/** Headings that fold a section or name a value, and what their tooltips say: not commands. */
const HEADINGS = /^properties\./

const SHELL = ['showCrashReports', 'quit', 'stopAndSave', 'keepRecording', 'tryAgain', 'later'] as const

const tooLong = (lang: 'en' | 'ko', text: string): boolean => /…|\.\.\./.test(text) || (lang === 'ko' ? [...text].length > 10 : text.trim().split(/\s+/).length > 3)

describe('the words on buttons', () => {
  const words = [...buttonWords()].filter(([k]) => !HEADINGS.test(k))

  it('are found in the source', () => {
    expect(words.length).toBeGreaterThan(200)
    for (const k of ['addons.retry', 'recovery.undo', 'control.keepEditing', 'approvals.install', 'updates.restart']) expect(words.map(([p]) => p)).toContain(k)
  })

  for (const [lang, dict] of [['en', en], ['ko', ko]] as const)
    it(`are one or two, without "…" (${lang})`, () => {
      const long = words.filter(([k]) => !(k in EXCEPT)).map(([k, files]) => ({ k, text: said(at(dict, k)), files: [...files].join(', ') }))
      expect(long.filter((w) => tooLong(lang, w.text)).map((w) => `${w.k} (${w.files}): ${w.text}`)).toEqual([])
      expect(SHELL.map((k) => shellText(lang)[k]).filter((x) => tooLong(lang, x))).toEqual([])
    })

  it('has no exception that nothing uses', () => {
    const used = new Set(words.map(([k]) => k))
    expect(Object.keys(EXCEPT).filter((k) => !used.has(k))).toEqual([])
  })
})

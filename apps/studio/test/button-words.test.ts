// A button is one or two words, the action alone (DESIGN.md §0 and §6): what else has to be known stands beside it or in
// its tooltip, and only a menu's commands end in "…".
import { describe, expect, it } from 'vitest'
import { shellText } from '../../desktop/src/language'
import { LANGUAGES, MESSAGES, type Lang } from '../src/i18n/prefs'
import { at, buttonWords, said } from './button-words'

/** On a button, and longer or with "…" all the same. */
const EXCEPT: Record<string, string> = {
  'welcome.format': 'a value: the size and frame rate a new project gets',
  'colour.matching': 'what the button is doing, while it does it',
  'conversations.earlier': 'the heading of a part that folds away, with its counts',
}
/** Headings that fold a section or name a value, and what their tooltips say: not commands. */
const HEADINGS = /^properties\./

const SHELL = ['showCrashReports', 'quit', 'stopAndSave', 'keepRecording', 'tryAgain', 'later'] as const

/** How wide it is, in Latin letters: one of Chinese or Japanese is nearly two. */
const width = (text: string): number => [...text].reduce((n, c) => n + (/[\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}ー]/u.test(c) ? 1.8 : 1), 0)
/** The other languages need more letters for the same two words: what counts is the room, a third more than the English. */
const tooLong = (lang: Lang, text: string): boolean =>
  /…|\.\.\./.test(text) || (lang === 'en' ? text.trim().split(/\s+/).length > 3 : lang === 'ko' ? [...text].length > 10 : width(text) > 24)

describe('the words on buttons', () => {
  const words = [...buttonWords()].filter(([k]) => !HEADINGS.test(k))

  it('are found in the source', () => {
    expect(words.length).toBeGreaterThan(200)
    for (const k of ['addons.retry', 'recovery.undo', 'control.keepEditing', 'approvals.install', 'updates.restart']) expect(words.map(([p]) => p)).toContain(k)
  })

  for (const { id: lang } of LANGUAGES)
    it(`are one or two, without "…" (${lang})`, () => {
      const long = words.filter(([k]) => !(k in EXCEPT)).map(([k, files]) => ({ k, text: said(at(MESSAGES[lang], k)), files: [...files].join(', ') }))
      expect(long.filter((w) => tooLong(lang, w.text)).map((w) => `${w.k} (${w.files}): ${w.text}`)).toEqual([])
      expect(SHELL.map((k) => shellText(lang)[k]).filter((x) => tooLong(lang, x))).toEqual([])
    })

  it('has no exception that nothing uses', () => {
    const used = new Set(words.map(([k]) => k))
    expect(Object.keys(EXCEPT).filter((k) => !used.has(k))).toEqual([])
  })
})

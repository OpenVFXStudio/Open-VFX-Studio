// Languages: the setting (System, English, 한국어), where it is kept, the dictionaries, and who is told on a change.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, render, screen } from '@testing-library/react'
import { en } from '../src/i18n/en'
import { ko } from '../src/i18n/ko'
import { LANGUAGES, MESSAGES, loadLangPref, resolveLang, saveLangPref } from '../src/i18n/prefs'
import { startLanguage, t, useT } from '../src/i18n'
import { useStudio } from '../src/store'
import waiting from '../src/i18n/made-from/waiting.json'

beforeEach(() => {
  localStorage.clear()
  useStudio.setState({ language: 'system', lang: 'en' })
})
afterEach(() => {
  cleanup()
  delete (window as any).ovsDesktop
  document.documentElement.removeAttribute('lang')
})

/** Every leaf path with its kind: 'string', or 'fn/<arity>'. */
function shape(o: unknown, at = ''): string[] {
  if (typeof o === 'string') return [`${at}:string`]
  if (typeof o === 'function') return [`${at}:fn/${o.length}`]
  return Object.entries(o as object).flatMap(([k, v]) => shape(v, `${at}.${k}`))
}

describe('language setting', () => {
  it('System follows the OS languages (first one OVS has), else English', () => {
    expect(resolveLang('system', ['ko-KR', 'en-US'])).toBe('ko')
    expect(resolveLang('system', ['cy-GB', 'ko'])).toBe('ko')
    expect(resolveLang('system', ['cy-GB'])).toBe('en')
    expect(resolveLang('system', [])).toBe('en')
    expect(resolveLang('en', ['ko-KR'])).toBe('en')
    expect(resolveLang('ko', ['en-US'])).toBe('ko')
  })

  it('lists each language by its own name', () => {
    expect(LANGUAGES.slice(0, 2)).toEqual([
      { id: 'en', name: 'English' },
      { id: 'ko', name: '한국어' },
    ])
  })

  it('is remembered, and anything unknown reads as System', () => {
    expect(loadLangPref(localStorage)).toBe('system')
    saveLangPref('ko', localStorage)
    expect(loadLangPref(localStorage)).toBe('ko')
    localStorage.setItem('ovs.language', 'klingon')
    expect(loadLangPref(localStorage)).toBe('system')
  })

  it('in the desktop app, the choice the shell kept wins', () => {
    saveLangPref('en', localStorage)
    ;(window as any).ovsDesktop = { shell: 'electron', languagePref: 'ko' }
    expect(loadLangPref(localStorage)).toBe('ko')
    ;(window as any).ovsDesktop = { shell: 'electron', languagePref: 'bogus' }
    expect(loadLangPref(localStorage)).toBe('en')
  })

  it('the recorder window (the recording bar) takes the choice its preload kept', () => {
    saveLangPref('en', localStorage)
    ;(window as any).ovsRecorder = { languagePref: 'ko' }
    try {
      expect(loadLangPref(localStorage)).toBe('ko')
    } finally {
      delete (window as any).ovsRecorder
    }
  })

  it('the recording bar follows a language change made in the studio while it is up', () => {
    let tell: ((pref: unknown) => void) | null = null
    const off = vi.fn()
    ;(window as any).ovsRecorder = { languagePref: 'ko', onLanguage: (cb: (pref: unknown) => void) => ((tell = cb), off) }
    try {
      useStudio.setState({ language: 'ko' })
      const stop = startLanguage(useStudio, ['ko-KR'])
      expect(useStudio.getState().lang).toBe('ko')
      act(() => tell!('en'))
      expect(useStudio.getState().lang).toBe('en')
      expect(document.documentElement.lang).toBe('en')
      act(() => tell!('bogus'))
      expect(useStudio.getState().lang).toBe('en')
      stop()
      expect(off).toHaveBeenCalled()
    } finally {
      delete (window as any).ovsRecorder
    }
  })

  it('marks the page language, tells the desktop shell, and switches the dictionary', () => {
    const setLanguage = vi.fn()
    ;(window as any).ovsDesktop = { shell: 'electron', setLanguage }
    const stop = startLanguage(useStudio, ['ko-KR'])
    expect(document.documentElement.lang).toBe('ko')
    expect(useStudio.getState().lang).toBe('ko')
    expect(setLanguage).toHaveBeenLastCalledWith('ko', 'system')
    expect(t()).toBe(ko)
    useStudio.getState().setLanguage('en')
    expect(document.documentElement.lang).toBe('en')
    expect(setLanguage).toHaveBeenLastCalledWith('en', 'en')
    expect(t()).toBe(en)
    expect(localStorage.getItem('ovs.language')).toBe('en')
    stop()
  })

  it('components re-render in the new language', () => {
    function Label() {
      return <span>{useT().menu.file}</span>
    }
    const stop = startLanguage(useStudio, ['en-US'])
    render(<Label />)
    expect(screen.getByText('File')).toBeTruthy()
    act(() => useStudio.getState().setLanguage('ko'))
    expect(screen.getByText('파일')).toBeTruthy()
    stop()
  })
})

/** Every text by its place. */
function leaves(o: unknown, at = ''): [string, unknown][] {
  return typeof o === 'object' && o ? Object.entries(o).flatMap(([k, v]) => leaves(v, at ? `${at}.${k}` : k)) : [[at, o]]
}
const EN = new Map(leaves(en))
/** Which of its arguments a function's text shows: each is given words and numbers nothing else would write. */
function shows(f: (...a: unknown[]) => unknown): boolean[] {
  const words = ['Qaq', 'Wbw', 'Xcx', 'Ydy', 'Zez']
  const numbers = [7111, 7222, 7333, 7444, 7555]
  // All words, all numbers, and either of them first.
  const tries = [words, numbers, words.map((w, i) => (i ? numbers[i]! : w)), numbers.map((n, i) => (i ? words[i]! : n)), words.map((w) => [w])]
  return Array.from({ length: f.length }, (_, i) =>
    tries.some((args) => {
      try {
        const text = String(f(...args.slice(0, f.length))).replace(/(\d)[.,\s\u00a0\u202f](?=\d{3})/g, '$1')
        // (A sentence set into another may begin small.)
        return text.toLowerCase().includes(words[i]!.toLowerCase()) || text.includes(String(numbers[i]))
      } catch {
        return false
      }
    }),
  )
}

const OTHERS = LANGUAGES.filter((l) => l.id !== 'en').map((l) => [l.name, MESSAGES[l.id]] as const)

describe('dictionaries', () => {
  it.each(OTHERS)('%s has every English string, with the same arguments', (_, words) => {
    expect(shape(words).sort()).toEqual(shape(en).sort())
  })

  it.each(OTHERS)('%s: no string is left empty or in English by mistake', (_, words) => {
    const wrong = leaves(words).filter(([k, v]) => {
      // (Those that wait for their translation: src/i18n/waiting.ts.)
      if (typeof v !== 'string' || (waiting as string[]).includes(k.replace(/^\./, ''))) return false
      // Names stay the same in every language (English, Open VFX Studio, Claude Code…), and so may sizes; sentences must not.
      return !v.trim() || (v === EN.get(k) && v.replace(/[^\p{L}\s]/gu, '').split(/\s+/).filter((w) => w.length > 1).length > 3)
    })
    expect(wrong).toEqual([])
  })

  it.each(OTHERS)('%s: keeps every {place} of a text, and shows every argument the English shows', (_, words) => {
    const places = (v: string) => (v.match(/\{\w+\}/g) ?? []).sort().join()
    const wrong = leaves(words).flatMap(([k, v]) => {
      const e = EN.get(k)
      if (typeof v === 'string' && typeof e === 'string') return places(v) === places(e) ? [] : [`${k}: ${v}`]
      if (typeof v !== 'function' || typeof e !== 'function') return []
      const [here, there] = [shows(v as never), shows(e as never)]
      return there.flatMap((yes, i) => (yes && !here[i] ? [`${k}: argument ${i + 1}`] : []))
    })
    expect(wrong).toEqual([])
  })

  it('plurals and numbers come from functions', () => {
    expect(en.chat.commentsIncluded(1)).toBe('1 comment from the preview will be included.')
    expect(en.chat.commentsIncluded(2)).toBe('2 comments from the preview will be included.')
    expect(ko.chat.commentsIncluded(2)).toContain('2')
  })
})

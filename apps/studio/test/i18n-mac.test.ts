// On a Mac the computer is called a Mac, in every language, by one function; on Windows and Linux nothing changes.
import { describe, expect, it } from 'vitest'
import { forComputer } from '../src/i18n/computer'
import { MESSAGES, type Lang } from '../src/i18n/prefs'
import { keyLabel } from '../src/timeline/commands'

const strings = (v: unknown, path = ''): [string, string][] =>
  typeof v === 'string' ? [[path, v]] : v && typeof v === 'object' ? Object.entries(v).flatMap(([k, x]) => strings(x, `${path}.${k}`)) : []

describe('the words for the computer', () => {
  it('are left alone on a PC', () => {
    expect(forComputer(MESSAGES.en, false)).toBe(MESSAGES.en)
  })

  it('say Mac on a Mac, in sentences with numbers too', () => {
    const m = forComputer(MESSAGES.en, true)
    expect(m.usage.group).toBe('This Mac')
    const why = (l: Lang) => Object.values(forComputer(MESSAGES[l], true).modelStore.because).map((f) => (typeof f === 'function' ? (f as (a: number, b: number) => string)(4, 21) : f)).join('\n')
    expect(why('en')).toMatch(/this Mac has/)
    // The Korean ending follows the sound of the word: PC는, but Mac은.
    expect(why('ko')).toMatch(/이 Mac은/)
    expect(why('ko')).not.toMatch(/PC|Mac는/)
  })

  it('name the keys a Mac has', () => {
    for (const l of Object.keys(MESSAGES) as Lang[]) {
      const m = forComputer(MESSAGES[l], true)
      expect(strings(m).filter(([, s]) => /\b(Ctrl|Strg|Alt)[+-]/.test(s)), l).toEqual([])
      expect(JSON.stringify(m), l).toContain('⌘')
      expect(JSON.stringify(m), l).toContain('⌥')
    }
  })

  it('keep a name a person gave', () => {
    const asked = forComputer(MESSAGES.en, true).modelStore.confirmBody('my PC model')
    expect(asked).toContain('my PC model runs its own Python code on this Mac')
  })

  it('leave no PC in any language but where another computer is meant', () => {
    expect(forComputer(MESSAGES.en, true).collection.elsewhere).toBe(MESSAGES.en.collection.elsewhere)
    for (const l of Object.keys(MESSAGES) as Lang[]) {
      const left = strings(forComputer(MESSAGES[l], true)).filter(([, s]) => /\bPC\b/.test(s))
      expect(left.filter(([p]) => !p.endsWith('.elsewhere')), l).toEqual([])
    }
  })
})

describe('keys as they are written', () => {
  it('on a Mac and elsewhere', () => {
    expect([keyLabel('mod+enter', false), keyLabel('mod+enter', true)]).toEqual(['Ctrl+Enter', '⌘Enter'])
    expect([keyLabel('shift+delete', false), keyLabel('shift+delete', true)]).toEqual(['Shift+Del', '⇧⌫'])
  })
})

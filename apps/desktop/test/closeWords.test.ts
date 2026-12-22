// The question before closing, when the shell has to ask it itself (closeWords.ts).
import { describe, expect, it } from 'vitest'
import { closeQuestion } from '../src/closeWords.js'
import type { Piece } from '../src/closing.js'
import { alertsEn, alertsKo } from '../../studio/src/i18n/alerts.js'
import { savingEn, savingKo } from '../../studio/src/i18n/saving.js'

const piece = (name: string, over: Partial<Piece> = {}): Piece => ({ id: name, kind: 'render', name, label: name, waiting: false, progress: 0.42, etaSec: null, fate: 'goesOn', ...over })

describe('closeQuestion', () => {
  it('one line for each job, its name and how far it is; only what is lost says so, and comes first', () => {
    const q = closeQuestion('close', [piece('a.mp4'), piece('b.mp4', { waiting: true }), piece('Wan 2.2', { kind: 'generate', fate: 'lost' })], 'en')
    expect(q.message).toBe('Still working. Close anyway?')
    expect(q.detail).toBe('• Wan 2.2 (42%): Progress lost if you close\n• a.mp4 (42%)\n• b.mp4 (waiting)')
    expect(q.buttons).toEqual(['Keep working', 'Close when done', 'Close anyway'])
    expect(closeQuestion('close', [piece('Codex', { kind: 'agent', fate: 'agentStops' })], 'ko')).toMatchObject({ message: '작업 중이에요. 닫을까요?', detail: '• Codex (작업 중)' })
  })
  it('edits that are not saved are named in its language', () => {
    for (const [lang, w] of [['en', savingEn.saves], ['ko', savingKo.saves]] as const)
      expect(closeQuestion('close', [{ ...piece('save', { kind: 'save', waiting: true, fate: 'lost' }), name: null }], lang).detail).toContain(`• ${w.unsaved} (`)
  })
  it('names three at most, then how many more', () => {
    const q = closeQuestion('update', Array.from({ length: 5 }, (_, i) => piece(`${i}.mp4`)), 'ko')
    expect(q.detail).toBe('• 0.mp4 (42%)\n• 1.mp4 (42%)\n• 2.mp4 (42%)\n외 2개')
  })
  it('says the same as the studio, in both languages', () => {
    for (const [lang, w] of [['en', alertsEn.closing], ['ko', alertsKo.closing]] as const)
      for (const why of ['close', 'update'] as const) {
        const q = closeQuestion(why, [], lang)
        expect(q).toEqual({ message: w.ask[why], detail: '', buttons: [w.keep, w.whenDone[why], w.now[why]] })
        for (const fate of ['lost', 'startsOver', 'restNotMade'] as const) expect(closeQuestion(why, [piece('a', { fate })], lang).detail).toBe(`• a (42%): ${w.lost[why]}`)
        for (const fate of ['goesOn', 'filesKept', 'byItself', 'agentStops', 'agentOutside'] as const) expect(closeQuestion(why, [piece('a', { fate })], lang).detail).toBe('• a (42%)')
        expect(closeQuestion(why, [piece('a', { waiting: true }), piece('b', { kind: 'agent' }), piece('c'), piece('d')], lang).detail).toBe(`• a (${w.waiting})\n• b (${w.working})\n• c (42%)\n${w.more(1)}`)
      }
  })
})

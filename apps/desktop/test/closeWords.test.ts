// The question before closing, when the shell has to ask it itself (closeWords.ts).
import { describe, expect, it } from 'vitest'
import { closeQuestion } from '../src/closeWords.js'
import type { Piece } from '../src/closing.js'
import { alertsEn, alertsKo } from '../../studio/src/i18n/alerts.js'

const piece = (name: string, over: Partial<Piece> = {}): Piece => ({ id: name, kind: 'render', name, label: name, waiting: false, progress: 0.42, etaSec: null, fate: 'goesOn', ...over })

describe('closeQuestion', () => {
  it('names the work, with what closing does once under each group', () => {
    const q = closeQuestion('close', [piece('a.mp4'), piece('b.mp4', { waiting: true }), piece('Codex', { kind: 'agent', fate: 'agentOutside' })], 'en')
    expect(q.detail).toBe(`• a.mp4 (42%)\n• b.mp4 (waiting)\n${alertsEn.closing.fates.goesOn}\n\n• Codex\n${alertsEn.closing.fates.agentOutside}`)
    expect(q.buttons).toEqual(['Keep working', 'Close when done', 'Close anyway'])
  })
  it('stays short for a long queue', () => {
    const q = closeQuestion('update', Array.from({ length: 30 }, (_, i) => piece(`${i}.mp4`)), 'ko')
    expect(q.detail.split('•')).toHaveLength(9)
    expect(q.detail).toContain('외 22개')
  })
  it('says the same as the studio, in both languages', () => {
    for (const [lang, w] of [['en', alertsEn.closing], ['ko', alertsKo.closing]] as const)
      for (const why of ['close', 'update'] as const) {
        const q = closeQuestion(why, [], lang)
        expect(q).toEqual({ message: w.ask[why], detail: '', buttons: [w.keep, w.whenDone[why], w.now[why]] })
        for (const [fate, says] of Object.entries(w.fates)) expect(closeQuestion(why, [piece('a', { fate: fate as Piece['fate'] })], lang).detail).toContain(says)
      }
  })
})

// The question before closing as a system dialog, for when the studio's page does not answer (closing.ts). The same
// words as the studio's own (apps/studio/src/i18n/alerts.ts, `closing`; saving.ts, `unsaved`): a line for each piece of work.
import { formatsOf } from '../../studio/src/i18n/intl.js'
import { loses, type CloseWhy, type Piece } from './closing.js'
import { wordsBy, type Lang } from './words/index.js'

const EN = {
  ask: { close: 'Still working. Close anyway?', update: 'Still working. Update anyway?' },
  keep: 'Keep working',
  whenDone: { close: 'Close when done', update: 'Update when done' },
  now: { close: 'Close anyway', update: 'Update anyway' },
  waiting: 'waiting',
  working: 'working',
  lost: { close: 'Progress lost if you close', update: 'Progress lost if you update' },
  more: (n: number) => `and ${n} more`,
  unsaved: 'Edits not saved yet',
}
const KO: typeof EN = {
  ask: { close: '작업 중이에요. 닫을까요?', update: '작업 중이에요. 업데이트할까요?' },
  keep: '계속 작업',
  whenDone: { close: '끝나면 닫기', update: '끝나면 업데이트' },
  now: { close: '그래도 닫기', update: '그래도 업데이트' },
  waiting: '대기 중',
  working: '작업 중',
  lost: { close: '닫으면 진행한 만큼 사라져요', update: '업데이트하면 진행한 만큼 사라져요' },
  more: (n) => `외 ${n}개`,
  unsaved: '저장 안 된 편집',
}

export type CloseWords = typeof EN
export const closeWords = wordsBy('closing', EN, KO)

/** The lines of the question: what closing loses first, at most three, then how many more. The page shows the same. */
const MOST = 3

export function closeQuestion(why: CloseWhy, pieces: Piece[], lang: Lang): { message: string; detail: string; buttons: [string, string, string] } {
  const w = closeWords(lang)
  const lines = [...pieces]
    .sort((a, b) => Number(loses(b.fate)) - Number(loses(a.fate)))
    .slice(0, MOST)
    .map((p) => {
      const far = p.waiting ? w.waiting : p.kind === 'agent' ? w.working : formatsOf(lang).percent(p.progress * 100)
      return `• ${p.name ?? (p.kind === 'save' ? w.unsaved : p.label)} (${far})${loses(p.fate) ? `: ${w.lost[why]}` : ''}`
    })
  if (pieces.length > MOST) lines.push(w.more(pieces.length - MOST))
  return { message: w.ask[why], detail: lines.join('\n'), buttons: [w.keep, w.whenDone[why], w.now[why]] }
}

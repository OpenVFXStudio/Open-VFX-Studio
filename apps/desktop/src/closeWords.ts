// The question before closing as a system dialog, for when the studio's page does not answer (closing.ts). The same
// words as the studio's own (apps/studio/src/i18n, `closing`), grouped the same way: what closing does, then to what.
import type { CloseWhy, Fate, Piece } from './closing.js'
import type { Lang } from './language.js'

const EN = {
  close: 'Work is still running. Close OVS?',
  update: 'Work is still running. Update OVS now?',
  keep: 'Keep working',
  whenDone: { close: 'Close when done', update: 'Update when done' },
  now: { close: 'Close anyway', update: 'Update anyway' },
  waiting: 'waiting',
  more: (n: number) => `and ${n} more`,
  fates: {
    goesOn: 'Finished parts are kept. OVS offers to go on when you open the project again.',
    lost: 'Stops, and nothing of it is kept. What is already finished stays.',
    filesKept: 'Stops. Files that are already here are kept: install it again to go on.',
    startsOver: 'Stops. Installing it again starts from the beginning.',
    byItself: 'Stops. It starts again by itself when you open OVS.',
    agentStops: 'Stops. The edits it has made stay.',
    agentOutside: 'The edits it has made stay. Its own app keeps running and may open OVS again.',
    restNotMade: 'Finished steps stay. The rest is not made.',
  } satisfies Record<Fate, string> as Record<Fate, string>,
}
const KO: typeof EN = {
  close: '아직 진행 중인 작업이 있어요. OVS를 닫을까요?',
  update: '아직 진행 중인 작업이 있어요. 지금 업데이트할까요?',
  keep: '계속 작업',
  whenDone: { close: '끝나면 닫기', update: '끝나면 업데이트' },
  now: { close: '그래도 닫기', update: '그래도 업데이트' },
  waiting: '대기 중',
  more: (n) => `외 ${n}개`,
  fates: {
    goesOn: '끝난 부분은 남아요. 프로젝트를 다시 열면 이어서 할지 물어봐요.',
    lost: '멈추고 남지 않아요. 이미 끝난 결과는 그대로 있어요.',
    filesKept: '멈춰요. 이미 받은 파일은 남아서, 다시 설치하면 이어서 받아요.',
    startsOver: '멈춰요. 다시 설치하면 처음부터 시작해요.',
    byItself: '멈춰요. OVS를 다시 열면 저절로 다시 시작해요.',
    agentStops: '멈춰요. 지금까지 편집한 내용은 남아요.',
    agentOutside: '지금까지 편집한 내용은 남아요. 에이전트 앱은 계속 켜져 있어서 OVS를 다시 열 수도 있어요.',
    restNotMade: '끝난 단계는 남아요. 나머지는 만들지 않아요.',
  },
}

const MOST = 8

export function closeQuestion(why: CloseWhy, pieces: Piece[], lang: Lang): { message: string; detail: string; buttons: [string, string, string] } {
  const w = lang === 'ko' ? KO : EN
  const shown = pieces.slice(0, MOST)
  const fates = [...new Set(shown.map((p) => p.fate))]
  const line = (p: Piece) => {
    const how = p.waiting ? w.waiting : p.kind === 'agent' ? '' : `${Math.round(p.progress * 100)}%`
    return `• ${p.name ?? p.label}${how ? ` (${how})` : ''}`
  }
  const parts = fates.map((f) => [...shown.filter((p) => p.fate === f).map(line), w.fates[f]].join('\n'))
  if (pieces.length > MOST) parts.push(w.more(pieces.length - MOST))
  return { message: w[why], detail: parts.join('\n\n'), buttons: [w.keep, w.whenDone[why], w.now[why]] }
}

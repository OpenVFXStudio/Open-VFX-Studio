// The words of transitions and fades (timeline/cuts.ts, panels/TransitionsPanel.tsx, panels/CutInspector.tsx).
import type { TransitionKind } from '@ovs/project'

type Align = 'start' | 'center' | 'end'
const n = (v: number, one: string, many: string): string => `${v} ${v === 1 ? one : many}`

export const cutsEn = {
  describeHint: 'Tell the agent what it should do',
  title: 'Transitions',
  /** The same on the library's rail, where some 11 letters fit. */
  rail: 'Transitions',
  /** One transition, in the inspector and its menu. */
  one: 'Transition',
  soundOne: 'Sound crossfade',
  fades: 'Fades',
  kinds: { dissolve: 'Dissolve', dip: 'Dip to colour', push: 'Push', wipe: 'Wipe', zoom: 'Zoom', whip: 'Whip' } as Record<TransitionKind, string>,
  /** What a kind does, under the pointer in the library. */
  about: {
    dissolve: 'One picture melts into the next',
    dip: 'Through a colour and out again',
    push: 'The next picture pushes this one away',
    wipe: 'An edge uncovers the next picture',
    zoom: 'Rushes in, and out of the next picture',
    whip: 'A quick blurred swing to the next picture',
  } as Record<TransitionKind, string>,
  settings: { color: 'Colour', direction: 'Direction', softness: 'Softness', amount: 'Strength', blur: 'Blur' } as Record<string, string>,
  directions: { left: 'Left', right: 'Right', up: 'Up', down: 'Down', 'up-left': 'Up left', 'up-right': 'Up right', 'down-left': 'Down left', 'down-right': 'Down right' } as Record<string, string>,
  kind: 'Kind',
  length: 'Length',
  seconds: 's',
  place: 'Place',
  align: { end: 'Before', center: 'Centre', start: 'After' } as Record<Align, string>,
  sound: 'Crossfade the sound',
  fadeIn: 'Fade in',
  fadeOut: 'Fade out',
  fadeTag: (dir: 'in' | 'out', time: string) => `${dir === 'in' ? 'Fade in' : 'Fade out'} ${time}`,
  remove: 'Remove transition',
  several: (count: number) => `${n(count, 'transition', 'transitions')} chosen: a change goes to all of them`,
  /** In place of a chosen one that is not on a cut any more. */
  between: (from: string, to: string) => `${from} → ${to}`,
  shortened: (time: string) => `The clips leave room for ${time} only.`,
  /** A picture without footage past its edge. `sec`: seconds, already written. */
  heldBoth: (a: string, b: string) => `No footage left past the cut: the clips stand still for ${a} s and ${b} s.`,
  heldFrom: (a: string) => `No footage left after the first clip: it stands still for ${a} s.`,
  heldTo: (b: string) => `No footage left before the second clip: it stands still for ${b} s.`,
  holds: (still: number, of: number) => (of === 1 ? 'A clip has no footage left past the cut, so its edge frame stands still. Trim it to give it some.' : `At ${n(still, 'cut', 'cuts')} of ${of} a clip has no footage left, so its edge frame stands still.`),
  /** An agent's transition (a page) put on a cut into a scene. */
  notOnScenes: 'This transition does not work on scenes, so it dissolves here.',
  noCut: 'No cut here. Two clips have to touch for a transition.',
  locked: 'That track is locked. Unlock it to change its transitions.',
  menu: 'Actions for this cut',
  asDefault: 'Use as the default',
  isDefault: 'Default',
  openSettings: 'Settings',
  /** The library. */
  hint: 'Drag one onto a cut in the timeline',
  addTo: (count: number) => (count === 1 ? 'Add to the cut' : `Add to ${count} chosen cuts`),
  add: (name: string) => `Add ${name}`,
  /** The transitions an agent wrote. */
  pages: 'Made for you',
  describe: 'Make with agent',
  /** In the empty line where the user says what they want. */
  example: 'Such as: tears away like paper',
  /** The request, before what they said. `times`: of the cut, or cuts. */
  describeDraft: (times: string) => `Make a new transition page and put it on the cut at ${times}: `,
  /** What History calls the edits. */
  edit: { transition: 'Transition', transitionOff: 'Remove transition', fade: 'Fade' },
}

export const cutsKo: typeof cutsEn = {
  describeHint: '어떤 전환인지 에이전트에게 말해요',
  title: '전환',
  rail: '전환',
  one: '전환',
  soundOne: '소리 크로스페이드',
  fades: '페이드',
  kinds: { dissolve: '디졸브', dip: '색으로 디졸브', push: '밀기', wipe: '와이프', zoom: '줌', whip: '휩' },
  about: {
    dissolve: '한 화면이 다음 화면으로 녹아들어요',
    dip: '색을 거쳐 다음 화면으로 넘어가요',
    push: '다음 화면이 지금 화면을 밀어내요',
    wipe: '경계선이 지나가며 다음 화면이 드러나요',
    zoom: '빠르게 다가가며 다음 화면으로 이어져요',
    whip: '빠르고 흐릿하게 휙 넘어가요',
  },
  settings: { color: '색', direction: '방향', softness: '부드러움', amount: '세기', blur: '흐림' },
  directions: { left: '왼쪽', right: '오른쪽', up: '위', down: '아래', 'up-left': '왼쪽 위', 'up-right': '오른쪽 위', 'down-left': '왼쪽 아래', 'down-right': '오른쪽 아래' },
  kind: '종류',
  length: '길이',
  seconds: '초',
  place: '위치',
  align: { end: '앞', center: '가운데', start: '뒤' },
  sound: '소리도 크로스페이드',
  fadeIn: '페이드 인',
  fadeOut: '페이드 아웃',
  fadeTag: (dir, time) => `${dir === 'in' ? '페이드 인' : '페이드 아웃'} ${time}`,
  remove: '전환 삭제',
  several: (count) => `전환 ${count}개 선택: 바꾸면 모두 바뀌어요`,
  between: (from, to) => `${from} → ${to}`,
  shortened: (time) => `클립이 짧아서 ${time}만 들어가요.`,
  heldBoth: (a: string, b: string) => `컷 너머에 남은 영상이 없어서 앞 클립은 ${a}초, 뒤 클립은 ${b}초 멈춰 있어요.`,
  heldFrom: (a: string) => `앞 클립 뒤에 남은 영상이 없어서 ${a}초 멈춰 있어요.`,
  heldTo: (b: string) => `뒤 클립 앞에 남은 영상이 없어서 ${b}초 멈춰 있어요.`,
  holds: (still, of) => (of === 1 ? '컷 너머에 남은 영상이 없어서 끝 프레임이 멈춰 있어요. 클립을 다듬으면 움직여요.' : `컷 ${of}곳 가운데 ${still}곳은 남은 영상이 없어서 끝 프레임이 멈춰 있어요.`),
  notOnScenes: '이 전환은 장면에는 안 돼서 여기서는 디졸브로 넘어가요.',
  noCut: '여기에는 컷이 없어요. 두 클립이 맞닿아 있어야 전환을 넣을 수 있어요.',
  locked: '잠긴 트랙이에요. 전환을 바꾸려면 잠금을 푸세요.',
  menu: '이 컷에서 할 일',
  asDefault: '기본 전환으로 쓰기',
  isDefault: '기본',
  openSettings: '설정',
  hint: '타임라인의 컷 위로 끌어다 놓으세요',
  addTo: (count) => (count === 1 ? '컷에 추가' : `선택한 컷 ${count}곳에 추가`),
  add: (name) => `추가: ${name}`,
  pages: '직접 만든 전환',
  describe: '에이전트로 만들기',
  example: '예: 종이처럼 찢어지며 넘어가기',
  describeDraft: (times: string) => `새 전환 페이지를 만들어서 ${times}의 컷에 넣어 주세요: `,
  edit: { transition: '전환', transitionOff: '전환 삭제', fade: '페이드' },
}

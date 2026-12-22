// The word being said in a caption (SpokenWord.tsx): how it stands out and where the words' times come from, in both
// languages (en.ts and ko.ts take them as `spoken`).
const n = (x: number, one: string, many: string) => `${x} ${x === 1 ? one : many}`

export const spokenEn = {
  title: 'Spoken word',
  shows: 'Highlight',
  ways: { none: 'None', color: 'Colour', box: 'Box', size: 'Size' },
  color: 'Highlight colour',
  reveal: 'Word by word',
  presets: { lit: 'Lit', wordBox: 'Word box', pop: 'Pop' },
  /** Lines nobody knows the times of the words of. */
  missing: (lines: number) => `${n(lines, 'line has', 'lines have')} no word times.`,
  /** The two ways to get them. */
  even: 'Spread evenly',
  evenHint: 'By the length of each word',
  sound: 'From sound',
  soundHint: (model: string) => `${model} listens and finds when each word is said`,
  /** What the edit is called in History. */
  edit: 'Word times',
}

export const spokenKo: typeof spokenEn = {
  title: '말하는 단어',
  shows: '강조',
  ways: { none: '없음', color: '색', box: '상자', size: '크기' },
  color: '강조 색',
  reveal: '한 단어씩',
  presets: { lit: '색 강조', wordBox: '단어 상자', pop: '커지는 말' },
  missing: (lines) => `단어 시간이 없는 자막이 ${lines}줄 있어요.`,
  even: '고르게 나누기',
  evenHint: '단어 길이에 맞춰 나눠요',
  sound: '소리에서 찾기',
  soundHint: (model) => `${model} 모델이 듣고 단어마다 언제 말하는지 찾아요`,
  edit: '단어 시간',
}

// The words of the search in what is said (workspace/SaidList.tsx).
export const saidEn = {
  /** Over the places found in speech. */
  title: 'Said',
  play: 'Play this part',
  stop: 'Stop',
  noFile: 'No file with that name',
  unheard: (n: number) => (n === 1 ? '1 file not listened to yet' : `${n} files not listened to yet`),
  /** The button that has a speech model listen to them. */
  listen: 'Find speech',
  listening: (n: number) => (n === 1 ? 'Listening to 1 file…' : `Listening to ${n} files…`),
}

export const saidKo: typeof saidEn = {
  title: '말한 내용',
  play: '이 부분 재생',
  stop: '멈추기',
  noFile: '그런 이름의 파일은 없어요',
  unheard: (n) => `아직 말을 찾지 않은 파일 ${n}개`,
  listen: '말 찾기',
  listening: (n) => `파일 ${n}개를 듣고 있어요…`,
}

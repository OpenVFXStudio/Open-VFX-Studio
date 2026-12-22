// The words of OVS's own effect pages (playbooks/effects) and text templates (playbooks/scenes/text-*), by their file's
// name. The English is a copy of what their first lines say (test/own-words.test.ts compares them); cardWords.ts looks here
// for the other languages. OVS's own transitions are in cuts.ts.
export const ownEn = {
  effects: {
    'chromatic-aberration': {
      title: 'Chromatic aberration',
      about: 'Pulls the red and blue colours apart along an angle (0 degrees is right, 90 is down), like a cheap lens that cannot focus every colour at one point.',
      labels: { amount: 'Amount (pixels)', angle: 'Angle (degrees, 0 = right, 90 = down)' },
    },
    'film-grain': {
      title: 'Film grain',
      about: 'Adds fine noise that changes on every frame, like grain on old film.',
      labels: { amount: 'Amount', size: 'Grain size', mono: 'Black and white grain' },
    },
    glitch: {
      title: 'Glitch',
      about: 'Slices the picture into bands and shoves some of them sideways with a colour split, like a broken signal.',
      labels: { strength: 'Strength', blocks: 'Bands', speed: 'Changes per second' },
    },
    vignette: {
      title: 'Vignette',
      about: 'Darkens, or tints, the corners of the picture so the eye stays in the middle.',
      labels: { amount: 'Amount', softness: 'Softness', color: 'Colour' },
    },
  },
  /** The fields several text templates have. */
  fields: { color: 'Colour', accent: 'Accent', font: 'Font', size: 'Size', inSec: 'Comes in over', outSec: 'Goes out over', place: 'Position', boxColor: 'Box colour' },
  /** The text templates; `fields` where one names a field its own way, `props` the words it starts with. */
  texts: {
    'text-chapter': {
      title: 'Chapter',
      fields: { label: 'Label', title: 'Title', background: 'Background' },
      props: { label: 'Part 1', title: 'How it started' },
    },
    'text-headline': {
      title: 'Headline',
      fields: { title: 'Headline', sub: 'Line under it' },
      props: { title: 'The big idea', sub: 'What it means for you' },
    },
    'text-hook': {
      title: 'Hook',
      fields: { text: 'Lines', accent: "Last line's box" },
      props: { text: 'Nobody tells you\nthis about\nvideo editing' },
    },
    'text-lower-third': {
      title: 'Name and role',
      fields: { name: 'Name', role: 'Role', plate: 'Plate', plateColor: 'Plate colour' },
      props: { name: 'Jamie Park', role: 'Director of Photography' },
    },
    'text-plain': {
      title: 'Text',
      fields: { text: 'Text', box: 'Box' },
      props: { text: 'Write something' },
    },
    'text-quote': {
      title: 'Quote',
      fields: { quote: 'Quote', author: 'Who said it', shade: 'Darken the picture' },
      props: { quote: 'Simplicity is the ultimate sophistication.', author: 'Leonardo da Vinci' },
    },
    'text-tag': {
      title: 'Place and time',
      fields: { where: 'Place', when: 'Time', pin: 'Pin' },
      props: { where: 'Seoul, Korea', when: '7:40 AM' },
    },
  },
}

export const ownKo: typeof ownEn = {
  effects: {
    'chromatic-aberration': {
      title: '색수차',
      about: '빨강과 파랑을 각도 방향으로 서로 반대쪽에 밀어요. 0도는 오른쪽, 90도는 아래예요. 초점이 맞지 않는 렌즈처럼 가장자리에 색 번짐이 생겨요.',
      labels: { amount: '양(픽셀)', angle: '각도(도, 0 = 오른쪽, 90 = 아래)' },
    },
    'film-grain': {
      title: '필름 그레인',
      about: '오래된 필름처럼 프레임마다 달라지는 고운 노이즈를 입혀요.',
      labels: { amount: '양', size: '입자 크기', mono: '흑백 입자' },
    },
    glitch: {
      title: '글리치',
      about: '화면을 띠로 잘라 일부를 옆으로 밀고 색을 어긋나게 해요. 신호가 깨진 것처럼 보여요.',
      labels: { strength: '세기', blocks: '띠 개수', speed: '초당 변화 횟수' },
    },
    vignette: {
      title: '비네트',
      about: '화면 모서리를 어둡게 하거나 색을 입혀서 시선이 가운데로 모이게 해요.',
      labels: { amount: '양', softness: '부드러움', color: '색' },
    },
  },
  fields: { color: '색', accent: '강조색', font: '글꼴', size: '크기', inSec: '나타나는 시간', outSec: '사라지는 시간', place: '위치', boxColor: '상자 색' },
  texts: {
    'text-chapter': {
      title: '챕터',
      fields: { label: '번호', title: '제목', background: '배경색' },
      props: { label: '1부', title: '모든 것의 시작' },
    },
    'text-headline': {
      title: '큰 제목',
      fields: { title: '제목', sub: '작은 제목' },
      props: { title: '한 줄로 말하는 제목', sub: '아래에 짧은 설명을 붙여요' },
    },
    'text-hook': {
      title: '첫 문구',
      fields: { text: '문구', accent: '마지막 줄 상자' },
      props: { text: '아무도 안 알려주는\n영상 편집\n진짜 비결' },
    },
    'text-lower-third': {
      title: '이름과 소개',
      fields: { name: '이름', role: '소개', plate: '배경판', plateColor: '배경판 색' },
      props: { name: '박지민', role: '촬영 감독' },
    },
    'text-plain': {
      title: '텍스트',
      fields: { text: '텍스트', box: '배경 상자' },
      props: { text: '내용을 입력하세요' },
    },
    'text-quote': {
      title: '인용구',
      fields: { quote: '인용문', author: '말한 사람', shade: '화면 어둡게' },
      props: { quote: '단순함이야말로\n궁극의 정교함이다', author: '레오나르도 다빈치' },
    },
    'text-tag': {
      title: '장소와 시간',
      fields: { where: '장소', when: '시간', pin: '핀' },
      props: { where: '서울 성수동', when: '오전 7시 40분' },
    },
  },
}

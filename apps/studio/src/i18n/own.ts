// The words of OVS's own effect pages (playbooks/effects), text templates (playbooks/scenes/text-*) and models (recipes/),
// by their file's name. The English is a copy of what those say (test/own-words.test.ts compares them); cardWords.ts looks
// here for the other languages. OVS's own transitions are in cuts.ts.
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
      labels: { amount: 'Amount', softness: 'Softness', color: 'Color' },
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
  /** The line under each of OVS's own models (recipes/<id>/recipe.json, `summary`). */
  models: {
    'big-lama': 'Paints an object out of a video. Frame by frame: busy backgrounds may flicker. Weights: TorchScript port of advimman/lama.',
    birefnet: 'Cuts out people and the main subject, hair included. Runs its own code from the download (reviewed by OVS, pinned).',
    'depth-anything-v2-small': 'Makes a depth picture from an image or video. Near is bright. For a depth ControlNet, or to find surface directions (normals).',
    dwpose: 'Finds people and their body, hand and face points. For a finer pose guide. Non-commercial: its training data (COCO-WholeBody) is CC BY-NC.',
    'grounding-dino-tiny': 'Finds things by words, like "trash can". Gives their boxes, so a click is not needed to pick them.',
    'sam2-hiera-large': 'Picks an object by a click and follows it. A box works too. The mask is for cut-outs, titles behind people and object removal.',
    vitpose: 'Finds people and their body joints. 17 points, to guide a ControlNet with their pose.',
    'whisper-turbo': 'Captions from speech, timed to each word. About 100 languages, Korean and English included.',
    'z-image-turbo': 'Images in a few seconds, with readable lettering. Photoreal or illustrated; letters in English and Chinese.',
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
  models: {
    'big-lama': '영상에서 물체를 지워요. 프레임마다 따로 칠해서 복잡한 배경은 깜빡일 수 있어요. 가중치: advimman/lama의 TorchScript 포트.',
    birefnet: '사람과 주인공을 머리카락까지 오려내요. 다운로드한 자체 코드를 실행해요(OVS가 검토하고 버전을 고정했어요).',
    'depth-anything-v2-small': '그림이나 영상에서 깊이 그림을 만들어요. 가까울수록 밝아요. 깊이 ControlNet이나 표면 방향(노멀)을 만들 때 써요.',
    dwpose: '사람의 몸, 손, 얼굴 위치를 찾아요. 포즈를 더 자세히 알려줄 때 써요. 학습 데이터(COCO-WholeBody)가 비상업용(CC BY-NC)이라 상업적으로는 쓸 수 없어요.',
    'grounding-dino-tiny': '"쓰레기통"처럼 말로 물체를 찾아요. 찾은 위치를 상자로 알려줘서 클릭하지 않아도 골라져요.',
    'sam2-hiera-large': '클릭한 물체를 골라 클립 내내 따라가요. 상자로도 골라요. 오려내기, 사람 뒤로 가는 자막, 물체 지우기에 쓰는 마스크예요.',
    vitpose: '사람을 찾아 몸의 관절을 알려줘요. 17곳이고, ControlNet에 포즈를 알려줄 때 써요.',
    'whisper-turbo': '말소리로 자막을 만들고, 단어마다 시간을 맞춰요. 한국어와 영어를 포함해 약 100개 언어를 알아들어요.',
    'z-image-turbo': '몇 초 만에 이미지를 만들고, 글자도 잘 써요. 사진 같은 그림과 일러스트, 영어와 중국어 글자에 강해요.',
  },
}

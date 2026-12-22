// The words of one colour only (colour/OneColour.tsx) and of motion blur in transitions (panels/CutInspector.tsx).
export const filtersEn = {
  oneColour: {
    title: 'One colour',
    hint: 'Colour changes reach only the parts near the colour you pick.',
    pickWhy: 'Click the colour to change, on the picture',
    pickHint: 'Click the colour to change. Esc to stop.',
    colour: 'Picked colour',
    invertWhy: 'Change everything but this colour',
    show: 'Show',
    showWhy: 'Show what is picked, in the preview only',
    /** A colour is picked, and nothing changes it yet. */
    next: 'Now change the colour.',
  },
  /** A transition's setting. */
  motionBlur: 'Motion blur',
}

export const filtersKo: typeof filtersEn = {
  oneColour: {
    title: '한 가지 색만',
    hint: '고른 색과 비슷한 부분에만 색 보정이 들어가요.',
    pickWhy: '화면에서 바꿀 색을 클릭해요',
    pickHint: '바꿀 색을 클릭하세요. 그만하려면 Esc를 누르세요.',
    colour: '고른 색',
    invertWhy: '이 색만 빼고 나머지를 바꿔요',
    show: '영역 보기',
    showWhy: '미리보기에서만 골라진 부분 보기',
    next: '이제 색을 바꿔 보세요.',
  },
  motionBlur: '움직임 흐림',
}

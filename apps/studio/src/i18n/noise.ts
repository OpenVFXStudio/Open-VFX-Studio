// The words of the Noise section of the Sound tab (sound/NoiseSection.tsx).
export const noiseEn = {
  title: 'Noise',
  /** Under Hum and hiss (sound.field.denoise). */
  humHint: 'For steady noise: a fan, air conditioning, mains hum, tape hiss.',
  /** Names the tool above it. */
  unsteady: 'The noise in this clip comes and goes. Remove noise is the tool for that.',
  before: 'Before',
  beforeHint: 'Plays the clip without the noise tools until you press it again',
}

export const noiseKo: typeof noiseEn = {
  title: '잡음',
  humHint: '선풍기, 에어컨, 전기 웅웅거림, 테이프 잡음처럼 계속 나는 소리를 줄여요.',
  unsteady: '이 클립의 잡음은 커졌다 작아졌다 해요. 이럴 때는 잡음 제거를 쓰세요.',
  before: '적용 전',
  beforeHint: '다시 누를 때까지 잡음 도구를 빼고 들려줘요',
}

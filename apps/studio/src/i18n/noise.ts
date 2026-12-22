// The words of the Noise section of the Sound tab (sound/NoiseSection.tsx).
export const noiseEn = {
  title: 'Noise',
  /** The tool a model does. Also the button that starts it. */
  remove: 'Remove noise',
  removeHint: 'Keeps the voices and takes the rest away: traffic, wind, typing, a crowd.',
  /** Part of the clip has no cleaned sound (it was made longer). */
  notCleaned: 'Part of this clip is not cleaned yet, so it plays as it was recorded.',
  /** Why an export stopped. */
  exportNotCleaned: 'A clip has a part that is not cleaned yet. Press Remove noise in its Sound tab, or reset its noise tools.',
  keep: 'Voices to keep',
  everyVoice: 'Every voice',
  mainVoice: 'Main voice',
  redo: 'Redo',
  redoHint: (model: string) => `Cleaned with another model. Do it again with ${model}`,
  onTrackHint: 'Removes the noise of every clip on this track the same way',
  /** Under Hum and hiss (sound.field.denoise). */
  humHint: 'For steady noise: hum and hiss.',
  /** Names the tool above it. */
  unsteady: 'The noise in this clip comes and goes. Remove noise is the tool for that.',
  before: 'Before',
  beforeHint: 'Plays the clip without the noise tools until you press it again',
}

/** Its jobs' names in the Jobs panel (jobs.kinds). */
export const noiseJobsEn = { 'clean-sound': (s: string) => `Remove noise: ${s}` }
export const noiseJobsKo: typeof noiseJobsEn = { 'clean-sound': (s) => `잡음 제거: ${s}` }

export const noiseKo: typeof noiseEn = {
  title: '잡음',
  remove: '잡음 제거',
  removeHint: '목소리만 남기고 차 소리, 바람, 타자, 사람들 소리 같은 잡음을 지워요.',
  notCleaned: '이 클립에 아직 잡음을 지우지 않은 부분이 있어서 원래 소리로 들려요.',
  exportNotCleaned: '아직 잡음을 지우지 않은 부분이 있는 클립이 있어요. 소리 탭에서 잡음 제거를 누르거나 잡음 도구를 초기화하세요.',
  keep: '남길 목소리',
  everyVoice: '모든 목소리',
  mainVoice: '주요 목소리',
  redo: '다시 하기',
  redoHint: (model) => `다른 모델로 지운 소리예요. ${model} 모델로 다시 해요`,
  onTrackHint: '이 트랙의 모든 클립에서 잡음을 똑같이 지워요',
  humHint: '계속 나는 웅웅거림과 치익 소리를 줄여요.',
  unsteady: '이 클립의 잡음은 커졌다 작아졌다 해요. 이럴 때는 잡음 제거를 쓰세요.',
  before: '적용 전',
  beforeHint: '다시 누를 때까지 잡음 도구를 빼고 들려줘요',
}

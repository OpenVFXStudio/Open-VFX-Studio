// The shell's own words (system dialogs) in the studio's language. The studio tells the shell its language on
// LANGUAGE_CHANNEL and asks once, while it loads, for the kept choice on LANGUAGE_PREF_CHANNEL (its page origin
// changes every run, so its own storage forgets). Pure here (no electron import) so it is testable.
// The studio's dictionaries are apps/studio/src/i18n; the shell keeps only the few strings it shows itself.

import { firstOf } from '../../studio/src/i18n/tags.js'
import { isLang, LANGS, wordsBy, type Lang } from './words/index.js'

export type { Lang } from './words/index.js'

export const LANGUAGE_CHANNEL = 'ovs:language'
export const LANGUAGE_PREF_CHANNEL = 'ovs:language-pref'
/** main → the recorder page: the studio's new language choice, so the recording bar follows it at once. */
export const RECORDER_LANGUAGE_CHANNEL = 'ovs:rec-language'

const isPref = (v: unknown): v is Lang | 'system' => v === 'system' || isLang(v)

/** What the page sent, if it is a language the shell has; anything else is ignored. */
export const langFromPage = (v: unknown): Lang | null => (isLang(v) ? v : null)

/** The kept language and choice (<userData>/language.json); nulls when missing or unreadable. */
export function parseSavedLanguage(text: string | null): { lang: Lang | null; pref: Lang | 'system' | null } {
  try {
    const v = JSON.parse(text ?? '') as { lang?: unknown; pref?: unknown }
    return { lang: isLang(v?.lang) ? v.lang : null, pref: isPref(v?.pref) ? v.pref : null }
  } catch {
    return { lang: null, pref: null }
  }
}

/** The shell's language: the one the studio last reported, else the OS locale's when the shell has it, else English. */
export const shellLang = (saved: Lang | null, osLocale: string): Lang => saved ?? firstOf([osLocale], LANGS)

const EN = {
  newProject: 'New project: choose an empty folder',
  openProject: 'Open project',
  importMedia: 'Import media',
  findMedia: 'Where the file is now',
  addonFile: 'Add a LoRA file',
  addonFilter: 'LoRA files (.safetensors)',
  subtitleFile: 'Import subtitles',
  subtitlesTo: 'Save as subtitles',
  subtitleFilter: 'Subtitles (.srt, .vtt)',
  lutFile: 'Add a LUT',
  modelsFolder: 'Models folder',
  lutFilter: 'LUT files (.cube)',
  mediaFilter: 'Video, audio and images',
  allFiles: 'All files',
  renderVideo: 'Export video',
  mp4Filter: 'MP4 video',
  importStyle: 'Import a style',
  exportStyle: 'Export the style',
  styleFilter: 'OVS styles (.ovsstyle)',
  crashTitle: 'Open VFX Studio keeps closing unexpectedly',
  crashDetail: 'Its core stopped several times in a minute, so it was not started again. Your work is saved. Crash reports are kept on this computer.',
  showCrashReports: 'Crash reports',
  quit: 'Quit',
  coreFailed: 'OVS could not start its core',
  recordingRunning: 'A recording is running. Stop and save it?',
  stopAndSave: 'Stop and save',
  keepRecording: 'Keep recording',
  updateUnfinished: 'The update did not finish',
  updateUnfinishedDetail: 'OVS is still on version {version} and works as before.',
  tryAgain: 'Retry',
  later: 'Later',
  moveIn: 'Move Open VFX Studio to Applications?',
  move: 'Move',
  closeFirst: 'Close the other Open VFX Studio first',
  moveFailed: 'Drag Open VFX Studio into Applications in Finder',
}

const KO: typeof EN = {
  newProject: '새 프로젝트: 빈 폴더를 고르세요',
  openProject: '프로젝트 열기',
  importMedia: '미디어 가져오기',
  findMedia: '파일이 있는 곳',
  addonFile: 'LoRA 파일 추가',
  addonFilter: 'LoRA 파일 (.safetensors)',
  subtitleFile: '자막 파일 가져오기',
  subtitlesTo: '자막 파일로 저장',
  subtitleFilter: '자막 (.srt, .vtt)',
  lutFile: 'LUT 추가',
  modelsFolder: '모델 폴더',
  lutFilter: 'LUT 파일 (.cube)',
  mediaFilter: '영상, 오디오, 이미지',
  allFiles: '모든 파일',
  renderVideo: '영상 내보내기',
  mp4Filter: 'MP4 영상',
  importStyle: '스타일 가져오기',
  exportStyle: '스타일 내보내기',
  styleFilter: 'OVS 스타일 (.ovsstyle)',
  crashTitle: 'Open VFX Studio가 계속 예기치 않게 종료돼요',
  crashDetail: '1분 안에 코어가 여러 번 멈춰서 다시 시작하지 않았어요. 작업 내용은 저장돼 있어요. 오류 보고서는 이 컴퓨터에 보관돼 있어요.',
  showCrashReports: '오류 보고서',
  quit: '종료',
  coreFailed: 'OVS 코어를 시작하지 못했어요',
  recordingRunning: '녹화 중이에요. 멈추고 저장할까요?',
  stopAndSave: '멈추고 저장',
  keepRecording: '계속 녹화',
  updateUnfinished: '업데이트를 마치지 못했어요',
  updateUnfinishedDetail: 'OVS는 그대로 {version} 버전이고 전처럼 쓸 수 있어요.',
  tryAgain: '다시 시도',
  later: '나중에',
  moveIn: 'Open VFX Studio를 응용 프로그램으로 옮길까요?',
  move: '옮기기',
  closeFirst: '열려 있는 다른 Open VFX Studio를 먼저 닫아 주세요',
  moveFailed: 'Finder에서 Open VFX Studio를 응용 프로그램으로 끌어다 놓아 주세요',
}

export type ShellText = typeof EN
export const shellText = wordsBy('dialogs', EN, KO)

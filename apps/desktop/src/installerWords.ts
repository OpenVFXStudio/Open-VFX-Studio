// What the installer (NSIS) says itself; its other words come with electron-builder, in every language OVS has. build.mjs
// writes them to build/installer-words.nsh, which installer.nsh reads.
import { LANGS, wordsBy, type Lang } from './words/index.js'

const EN = {
  deleteModels: 'Also delete the AI models Open VFX Studio downloaded, and their Python?',
  /** Asked second, with the names of what it is. */
  deleteMade: 'Also delete what your agent made for models and the add-ons from your own files? They cannot be downloaded again.',
  modelsStayed: 'These were not deleted:',
}
const KO: typeof EN = {
  deleteModels: 'Open VFX Studio가 내려받은 AI 모델과 그 파이썬도 삭제할까요?',
  deleteMade: '에이전트가 모델용으로 만든 것과 내 파일로 추가한 애드온도 삭제할까요? 다시 내려받을 수 없어요.',
  modelsStayed: '지우지 않은 것:',
}
export type InstallerWords = typeof EN
export const installerWords = wordsBy('installer', EN, KO)

/** Windows' numbers for the languages, as NSIS has them in $LANGUAGE. */
export const LCID: Record<string, number> = { ko: 1042, ja: 1041, 'zh-Hans': 2052, 'zh-Hant': 1028, es: 3082, 'pt-BR': 1046, fr: 1036, de: 1031 }

const quoted = (s: string) => '"' + s.replace(/\$/g, '$$$$').replace(/"/g, '$\\"').replace(/\n/g, '$\\r$\\n') + '"'

/** The file: a macro for each text that puts it into a variable, in the installer's language. */
export function installerNsh(langs: readonly Lang[] = LANGS): string {
  const macro = (name: string, key: keyof InstallerWords) => {
    const one = (l: Lang) => [`  \${if} $LANGUAGE == ${LCID[l]}`, `    StrCpy \${VAR} ${quoted(installerWords(l)[key])}`, '  ${endIf}']
    return [`!macro ${name} VAR`, `  StrCpy \${VAR} ${quoted(EN[key])}`, ...langs.filter((l) => l !== 'en').flatMap(one), '!macroend']
  }
  return [
    '; Written by apps/desktop/build.mjs from src/installerWords.ts; do not edit.',
    ...macro('ovsAskDeleteModels', 'deleteModels'),
    ...macro('ovsAskDeleteMade', 'deleteMade'),
    ...macro('ovsSayModelsStayed', 'modelsStayed'),
    '',
  ].join('\n')
}

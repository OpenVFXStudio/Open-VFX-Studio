// What the installer (NSIS) says itself; its other words come with electron-builder, in every language OVS has. build.mjs
// writes them to build/installer-words.nsh, which installer.nsh reads.
import { LANGS, wordsBy, type Lang } from './words/index.js'

const EN = {
  deleteModels: 'Also delete the AI models Open VFX Studio downloaded?',
}
const KO: typeof EN = {
  deleteModels: 'Open VFX Studio가 내려받은 AI 모델도 삭제할까요?',
}
export type InstallerWords = typeof EN
export const installerWords = wordsBy('installer', EN, KO)

/** Windows' numbers for the languages, as NSIS has them in $LANGUAGE. */
export const LCID: Record<string, number> = { ko: 1042, ja: 1041, 'zh-Hans': 2052, 'zh-Hant': 1028, es: 3082, 'pt-BR': 1046, fr: 1036, de: 1031 }

const quoted = (s: string) => '"' + s.replace(/\$/g, '$$$$').replace(/"/g, '$\\"').replace(/\n/g, '$\\r$\\n') + '"'

/** The file: a macro that puts each text into a variable, in the installer's language. */
export function installerNsh(langs: readonly Lang[] = LANGS): string {
  const one = (l: Lang) => [`  \${if} $LANGUAGE == ${LCID[l]}`, `    StrCpy \${VAR} ${quoted(installerWords(l).deleteModels)}`, '  ${endIf}']
  return [
    '; Written by apps/desktop/build.mjs from src/installerWords.ts; do not edit.',
    '!macro ovsAskDeleteModels VAR',
    `  StrCpy \${VAR} ${quoted(EN.deleteModels)}`,
    ...langs.filter((l) => l !== 'en').flatMap(one),
    '!macroend',
    '',
  ].join('\n')
}

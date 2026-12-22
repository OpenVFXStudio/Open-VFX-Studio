// All the shell's words in one language, for the test that compares languages and scripts/words.mjs.
import { closeWords } from './closeWords.js'
import { installerWords } from './installerWords.js'
import { shellText } from './language.js'
import { noteWords } from './notify.js'
import type { AllWords, Lang } from './words/index.js'

export { LANGS } from './words/index.js'
export const shellWords = (lang: Lang): AllWords => ({ dialogs: shellText(lang), closing: closeWords(lang), notes: noteWords(lang), installer: installerWords(lang) })

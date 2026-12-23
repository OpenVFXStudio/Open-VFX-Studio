// All the shell's words in one language, for the test that compares languages and scripts/words.mjs.
import { closeWords } from './closeWords.js'
import { installerWords } from './installerWords.js'
import { shellText } from './language.js'
import { menuWords } from './menuWords.js'
import { permissionWords } from './permissionWords.js'
import { noteWords } from './notify.js'
import type { Lang, ShellWords } from './words/index.js'

export { LANGS } from './words/index.js'
export const shellWords = (lang: Lang): ShellWords => ({ dialogs: shellText(lang), menu: menuWords(lang), permissions: permissionWords(lang), closing: closeWords(lang), notes: noteWords(lang), installer: installerWords(lang) })

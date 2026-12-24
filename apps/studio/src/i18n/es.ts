// Español: one for Latin America and Spain, tú in messages, infinitives on buttons and in menus. Terms and style: docs/i18n/es.md
// (Open-VFX-Studio-dev). The texts are in es/, by the part of the screen.
import type { Messages } from './en'
import { appEs } from './es/app'
import { editorEs } from './es/editor'
import { modelsEs } from './es/models'
import { storageEs } from './es/storage'
import { chatNotesEs as chatNotes } from './chatNotes'
import { homeEs as home } from './home'
import { timelinesEs as timelines } from './timelines'
import { pastedEs } from './pasted'
import { reframeEs } from './reframe'

export const es: Messages = { ...editorEs, ...modelsEs, ...appEs, ...storageEs, pasted: pastedEs, reframe: reframeEs, timelines, home, chatNotes }

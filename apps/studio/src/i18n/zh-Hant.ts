// 繁體中文（台灣）. Style and terms: docs/i18n/zh-Hant.md (Open-VFX-Studio-dev). Written from the English for readers in
// Taiwan, never converted from Simplified. The texts are in zh-Hant/, in the order of en.ts.
import type { Messages } from './en'
import { chatNotesZhHant as chatNotes } from './chatNotes'
import { homeZhHant as home } from './home'
import { timelinesZhHant as timelines } from './timelines'
import { pastedZhHant as pasted } from './pasted'
import { reframeZhHant as reframe } from './reframe'
import { kept } from './zh-Hant/kept'
import { models } from './zh-Hant/models'
import { picture } from './zh-Hant/picture'
import { start } from './zh-Hant/start'
import { storage } from './zh-Hant/storage'
import { work } from './zh-Hant/work'

export const zhHant: Messages = { ...start, ...picture, ...models, ...kept, ...work, ...storage, pasted, reframe, timelines, home, chatNotes }

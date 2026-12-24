// 简体中文 (mainland China). The words stand in zh-Hans/, by where they are seen; the terms and rules in docs/i18n/zh-Hans.md
// (Open-VFX-Studio-dev).
import type { Messages } from './en'
import { chatNotesZhHans as chatNotes } from './chatNotes'
import { homeZhHans as home } from './home'
import { timelinesZhHans as timelines } from './timelines'
import { agent } from './zh-Hans/agent'
import { models } from './zh-Hans/models'
import { alerts, collection, cuts, filters, needs, noise, own, pauses, projectSettings, said, spoken, track, voice, words } from './zh-Hans/parts'
import { pastedZhHans as pasted } from './pasted'
import { reframeZhHans as reframe } from './reframe'
import { screens } from './zh-Hans/screens'
import { storage } from './zh-Hans/storage'

export const zhHans: Messages = { ...screens, ...models, ...agent, ...alerts, own, words, spoken, pasted, reframe, cuts, filters, noise, voice, said, pauses, track, needs, collection, storage, projectSettings, timelines, home, chatNotes }

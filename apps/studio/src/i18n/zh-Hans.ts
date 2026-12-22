// 简体中文 (mainland China). The words stand in zh-Hans/, by where they are seen; the terms and rules in docs/i18n/zh-Hans.md
// (Open-VFX-Studio-dev).
import type { Messages } from './waiting'
import { agent } from './zh-Hans/agent'
import { models } from './zh-Hans/models'
import { alerts, cuts, own, projectSettings, words } from './zh-Hans/parts'
import { screens } from './zh-Hans/screens'

export const zhHans: Messages = { ...screens, ...models, ...agent, ...alerts, own, words, cuts, projectSettings }

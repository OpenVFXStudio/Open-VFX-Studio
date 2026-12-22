// 日本語. Style and terms: docs/i18n/ja.md of Open-VFX-Studio-dev (です・ます in sentences, nouns or plain verbs on buttons and in
// menus). The texts are in ja/, by the part of the app they stand in.
import type { Messages } from './waiting'
import { alertsJa } from './ja/alerts'
import { appJa } from './ja/app'
import { cutsJa } from './ja/cuts'
import { editorJa } from './ja/editor'
import { modelsJa } from './ja/models'
import { ownJa } from './ja/own'
import { projectJa } from './ja/project'
import { wordsJa } from './ja/words'
import { workJa } from './ja/work'

export const ja: Messages = {
  app: { name: 'Open VFX Studio' },
  own: ownJa,
  ...appJa,
  words: wordsJa,
  ...modelsJa,
  ...editorJa,
  ...workJa,
  cuts: cutsJa,
  projectSettings: projectJa,
  ...alertsJa,
}

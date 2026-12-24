// 日本語. Style and terms: docs/i18n/ja.md of Open-VFX-Studio-dev (です・ます in sentences, nouns or plain verbs on buttons and in
// menus). The texts are in ja/, by the part of the app they stand in.
import type { Messages } from './en'
import { alertsJa } from './ja/alerts'
import { appJa } from './ja/app'
import { cutsJa } from './ja/cuts'
import { editorJa } from './ja/editor'
import { modelsJa } from './ja/models'
import { ownJa } from './ja/own'
import { projectJa } from './ja/project'
import { storageJa } from './ja/storage'
import { collectionJa, filtersJa, needsJa, noiseJa, pausesJa, saidJa, voiceJa, spokenJa, trackJa } from './ja/tools'
import { pastedJa } from './pasted'
import { reframeJa } from './reframe'
import { wordsJa } from './ja/words'
import { workJa } from './ja/work'
import { chatNotesJa } from './chatNotes'
import { homeJa } from './home'
import { timelinesJa } from './timelines'

export const ja: Messages = {
  app: { name: 'Open VFX Studio' },
  own: ownJa,
  needs: needsJa,
  track: trackJa,
  ...appJa,
  words: wordsJa,
  spoken: spokenJa,
  pasted: pastedJa,
  reframe: reframeJa,
  ...modelsJa,
  ...editorJa,
  ...workJa,
  chapters: {
    copy: 'チャプターをコピー',
    few: 'YouTube にはチャプターが3つ以上必要です。',
    first: 'YouTube には 00:00 のチャプターが必要です。',
    name: (at: string) => `${at} のチャプターに名前が必要です。`,
    short: (at: string) => `${at} のチャプターは10秒未満で、YouTube には短すぎます。`,
  },
  cuts: cutsJa,
  filters: filtersJa,
  noise: noiseJa,
  home: homeJa,
  chatNotes: chatNotesJa,
  timelines: timelinesJa,
  voice: voiceJa,
  said: saidJa,
  pauses: pausesJa,
  projectSettings: projectJa,
  ...alertsJa,
  ...collectionJa,
  ...storageJa,
}

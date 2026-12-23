// The shell's words in Japanese. Style and terms: docs/i18n/ja.md of Open-VFX-Studio-dev. `closing` says the same as the
// studio's own (apps/studio/src/i18n/ja/alerts.ts): change both.
import { formatsOf } from '../../../studio/src/i18n/intl.js'
import type { ShellWords } from './index.js'

export const ja: ShellWords = {
  dialogs: {
    newProject: '新規プロジェクト: 空のフォルダーを選んでください',
    openProject: 'プロジェクトを開く',
    importMedia: 'メディアを読み込む',
    findMedia: 'ファイルの現在の場所',
    addonFile: 'LoRA ファイルを追加',
    addonFilter: 'LoRA ファイル (.safetensors)',
    subtitleFile: '字幕ファイルを読み込む',
    subtitlesTo: '字幕ファイルとして保存',
    subtitleFilter: '字幕 (.srt, .vtt)',
    lutFile: 'LUT を追加',
    lutFilter: 'LUT ファイル (.cube)',
    mediaFilter: '動画、オーディオ、画像',
    allFiles: 'すべてのファイル',
    modelsFolder: 'モデルのフォルダー',
    renderVideo: '動画を書き出す',
    mp4Filter: 'MP4 動画',
    importStyle: 'スタイルを読み込む',
    exportStyle: 'スタイルを書き出す',
    styleFilter: 'OVS スタイル (.ovsstyle)',
    crashTitle: 'Open VFX Studio が繰り返し予期せず終了しています',
    crashDetail: 'コアが1分間に何度も停止したため、再起動を中止しました。作業内容は保存されています。クラッシュレポートはこのコンピューターに保管されています。',
    showCrashReports: 'レポートを表示',
    quit: '終了',
    coreFailed: 'OVS のコアを起動できませんでした',
    recordingRunning: '録画中です。停止して保存しますか？',
    stopAndSave: '停止して保存',
    keepRecording: '録画を続ける',
    updateUnfinished: '更新が完了しませんでした',
    updateUnfinishedDetail: 'OVS はバージョン {version} のままで、これまでどおり使えます。',
    tryAgain: '再試行',
    later: '後で',
  },
  closing: {
    ask: { close: '作業中です。閉じますか？', update: '作業中です。更新しますか？' },
    keep: '作業を続ける',
    whenDone: { close: '終わったら閉じる', update: '終わったら更新' },
    now: { close: '今すぐ閉じる', update: '今すぐ更新' },
    waiting: '待機中',
    working: '作業中',
    lost: { close: '閉じると途中までの作業が失われます', update: '更新すると途中までの作業が失われます' },
    more: (n) => `ほか${n}件`,
    unsaved: '保存されていない編集内容',
  },
  notes: {
    took: (ms) => {
      const s = Math.round(ms / 1000)
      if (s < 90) return `${s}秒`
      const min = Math.round(s / 60)
      return min < 60 ? `${min}分` : `${Math.floor(min / 60)}時間${min % 60 ? `${min % 60}分` : ''}`
    },
    renderDone: '書き出し完了',
    renderDoneBody: (length, took) => (length ? `長さ ${length} · 所要時間 ${took}` : `所要時間 ${took}`),
    renderFailed: '書き出しできませんでした',
    installDone: 'インストール完了',
    installDoneBody: (took) => `使えるようになりました · 所要時間 ${took}`,
    installFailed: 'インストールできませんでした',
    counts: (made, failed) => formatsOf('ja').list([made ? `${made}件完了` : '', failed ? `${failed}件失敗` : ''].filter(Boolean)),
    andMore: (names, n) => `${names} ほか${n}件`,
    agentDone: 'エージェントの作業が終わりました',
    agentFailed: 'エージェントがエラーで停止しました',
    agentAsks: 'エージェントが返答を待っています',
    answer: 'OVS で返答してください。',
    test: '通知は正常に届いています',
    testBody: '作業が終わると、ここでお知らせします。',
    disk: 'ディスクの空きがありません。',
    memory: 'グラフィックカードのメモリが足りません。',
    network: 'インターネットに接続できませんでした。',
    why: '理由は OVS で確認できます。',
    showInFolder: 'フォルダーを開く',
  },
  installer: {
    deleteModels: 'Open VFX Studio がダウンロードした AI モデルと、モデル用の Python も削除しますか？',
    deleteMade: 'エージェントがモデル用に作ったものと、自分のファイルから追加したアドオンも削除しますか？もう一度ダウンロードすることはできません。',
    modelsStayed: '次のものは削除されていません:',
  },
}

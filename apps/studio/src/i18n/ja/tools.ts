// The newer tools, one part each as in English (collection.ts, filters.ts, needs.ts, noise.ts, spoken.ts, track.ts), with the lines
// of theirs that stand in `errors.code` and `jobs.kinds` (work.ts takes them).
import type { collectionEn } from '../collection'
import type { filtersEn } from '../filters'
import type { needsEn } from '../needs'
import type { noiseEn, noiseJobsEn } from '../noise'
import type { spokenEn } from '../spoken'
import type { trackEn, trackErrorsEn, trackJobsEn } from '../track'
import { lead, mid } from './say'
import type { pausesEn } from '../pauses'
import type { saidEn } from '../said'
import type { voiceEn } from '../voice'

export const collectionJa: typeof collectionEn = {
  collection: {
    cap: { 'clean-sound': 'ノイズ除去', 'track-points': '点のトラッキング', 'remove-object': '物体の消去', 'frames-between': 'なめらかなスローモーション' },
    ask: { 'clean-sound': '話し声からノイズを除去する', 'track-points': '動画の中の点をトラッキングする', 'remove-object': '動画から物体を消す', 'frames-between': '2つのフレームの間のフレームを描く' },
    tried: (work, card, date) => `動作確認済み: ${work} (${card}、${date})`,
    triedTook: (work, seconds, card, date) => `動作確認済み: ${work}、${seconds}秒 (${card}、${date})`,
    needs: (size) => `GPU メモリが ${size} 必要です`,
    forThisPc: 'この PC 向け',
    withdrawn: (why) => `OVS が提供を取りやめました: ${why}`,
    newer: '新しいバージョンがあります。',
    updates: 'モデルのアップデート',
    hasNew: (name) => `${name}の新しいバージョンがあります。`,
    haveNew: (n) => `${n}個のモデルに新しいバージョンがあります。`,
    updateAll: 'すべて更新',
    update: '更新',
    page: 'モデルのページ',
    install: 'インストール',
    testAsk: (name) => `${lead(name)}をインストールしました。この PC でテストしますか？`,
    test: 'テスト',
    notNow: 'あとで',
    testing: 'モデルのテスト',
    works: (name) => `${lead(name)}はこの PC で動作します。`,
    testFailed: (name) => `${lead(name)}はこの PC で動作しませんでした。`,
    fix: 'エージェントで修正',
    fixText: (name, why) => `${lead(name)}がこの PC で動作しません。ここで動くように直してください。テストのエラー: ${why}`,
    close: '閉じる',
    list: (date) => `${lead(date)}のリスト`,
    leftOut: (n) => `ほか${n}個のモデルは、Open VFX Studio を更新すると使えます。`,
    needsNewer: '新しいモデルを使うには、Open VFX Studio を更新してください。今あるモデルは引き続き使えます。',
    refused: {
      Withdrawn: 'OVS が提供を取りやめたモデルのため、インストールできません。',
      NoUpdate: '最新の状態です。',
      RegistryUnavailable: 'リストを更新できませんでした。今のリストはそのまま使えます。',
    },
  },
}

export const filtersJa: typeof filtersEn = {
  oneColour: {
    title: '特定の色だけ',
    hint: '選んだ色に近い部分だけに、カラー補正がかかります。',
    pickWhy: '映像の上で、補正したい色をクリックします',
    pickHint: '補正したい色をクリックします。Esc で終了します。',
    colour: '選んだ色',
    invertWhy: 'この色以外の部分を補正します',
    show: '対象を表示',
    showWhy: '補正の対象になる部分を、プレビューだけに表示します',
    next: '続けてカラーを補正してください。',
  },
  motionBlur: 'モーションブラー',
}

export const needsJa: typeof needsEn = {
  mark: 'モデルが必要',
  markOf: (tool) => `${tool}: モデルが必要`,
  title: (tool) => `「${tool}」にはモデルが必要です`,
  kind: {
    segment: '指定した被写体の輪郭を捉え、動きに合わせてトラッキングするモデルです。',
    'cut-out': '動画から人物を切り抜くモデルです。',
    detect: '言葉で指定した物体を探すモデルです。',
    'remove-object': '物体を消して、跡を自然に埋めるモデルです。',
    'upscale-video': '動画をより大きく細かく描き直すモデルです。',
    'frames-between': '2つのフレームの間のフレームを描くモデルです。',
    'speech-to-text': '話し声を文字に起こすモデルです。',
    depth: '深度マップを作るモデルです。',
    pose: '体の関節を検出するモデルです。',
    'pose-whole-body': '体、手、顔の点を検出するモデルです。',
    'track-points': '動画の中の点をトラッキングするモデルです。',
    'clean-sound': '話し声からノイズを除去するモデルです。',
  },
  kindOther: 'この処理をするモデルです。',
  ask: 'エージェントに頼む',
  connect: 'エージェントを接続',
  library: 'モデルライブラリ',
  close: '閉じる',
  reading: 'モデルライブラリを確認中…',
  request: (name, id, job, tool, project) =>
    `プロジェクト「${project}」で「${tool}」を使うために、「${job}」の処理ができるモデルが必要です。モデルライブラリに${mid(name)}(${id}) があるので、それをインストールしてください。OVS のモデルコレクションに、この PC でもっと快適に動くモデルがあれば、そちらでもかまいません。インストールする前に、サイズとライセンスを教えてください。`,
  requestFind: (kind, job, tool, project, pc) =>
    `プロジェクト「${project}」で「${tool}」を使いたいです。必要なもの: ${kind}処理の名前は「${job}」です。まず、OVS のモデルコレクションで探してください (find_models)。この PC (${pc}) で動くものがなければ、ほかで探して、どんなモデルか、サイズとライセンスを教えてください。そのうえで、write_model で使えるようにしてください。モデルが受け取るものと返すものは、get_guide("models") の "A model for one of OVS's tools" に書かれています。`,
  older: (list) => `すでにあるモデル: ${list}。この機能ができる前に接続したモデルなので、先にエージェントが接続し直す必要があります。`,
  requestOlder: (ids, job) =>
    `インストール済みのモデル: ${ids}。「${job}」のルールができる前に接続したため、OVS はここでは使えません。この PC に合うものがあれば、別のモデルは探さずに、同じ id のまま write_model で「${job}」用に接続を書き直してください。`,
  noGpu: 'OVS で使える GPU なし',
}

export const noiseJa: typeof noiseEn = {
  title: 'ノイズ',
  remove: 'ノイズ除去',
  removeHint: '声だけを残し、車の音、風、タイピング、人混みなどの音を取り除きます。',
  notCleaned: 'このクリップにはまだノイズを除去していない部分があるため、元の音声で再生されます。',
  exportNotCleaned: 'まだノイズを除去していない部分のあるクリップがあります。「サウンド」タブで「ノイズ除去」を押すか、ノイズの設定をリセットしてください。',
  keep: '残す声',
  everyVoice: 'すべての声',
  mainVoice: 'メインの声',
  redo: '再実行',
  redoHint: (model) => `別のモデルで除去した音声です。${lead(model)}でもう一度除去します`,
  onTrackHint: 'このトラックのすべてのクリップで、同じようにノイズを除去します',
  humHint: '「ブーン」「サー」と鳴り続けるノイズを抑えます。',
  unsteady: 'このクリップのノイズは一定ではありません。「ノイズ除去」を使ってください。',
  before: '除去前',
  beforeHint: 'もう一度押すまで、ノイズの設定なしで再生します',
}
export const noiseJobsJa: typeof noiseJobsEn = { 'clean-sound': (s) => `ノイズ除去: ${s}` }

export const spokenJa: typeof spokenEn = {
  title: '話している単語',
  shows: '強調',
  ways: { none: 'なし', color: '色', box: 'ボックス', size: 'サイズ' },
  color: '強調の色',
  reveal: '1語ずつ表示',
  presets: { lit: '色で強調', wordBox: '背景で強調', pop: '拡大で強調' },
  missing: (lines) => `単語のタイミングがない字幕が${lines}行あります。`,
  even: '均等に配分',
  evenHint: '単語の長さに応じて時間を割り振ります',
  sound: '音声から取得',
  soundHint: (model) => `${lead(model)}が音声を聞き取り、単語ごとのタイミングを調べます`,
  edit: '単語のタイミング',
}

export const trackJa: typeof trackEn = {
  steady: {
    title: '手ブレ補正',
    hint: '手持ちで撮影した映像の揺れを抑えます。',
    go: '補正',
    amount: '強さ',
    remove: '解除',
    measuring: (percent) => `揺れを測定中 · ${percent}`,
    cancel: 'キャンセル',
    zoom: (percent) => `端が見えないように、${percent}拡大しています。`,
    preparing: '手ブレを補正中…',
    shownUnsteady: '補正前を表示中',
    shownUnsteadyWhy: 'プレビューを作成できませんでした。書き出しでは補正されます。',
  },
  follow: {
    title: 'トラッキング',
    hint: '下のトラックの映像の中で動くものに追従させます。',
    object: '被写体に追従',
    area: '範囲に追従',
    also: '連動',
    size: 'サイズ',
    turn: '回転',
    why: {
      object: 'モデルが被写体を見つけてトラッキングし、隠れた後もまた見つけます',
      area: 'モデルを使わずに、選んだ場所の模様をトラッキングします',
      size: '対象に合わせて拡大・縮小します',
      turn: '対象に合わせて回転します',
    },
    point: '対象をドラッグで囲むか、クリックしてください。',
    following: (percent) => `トラッキング中 · ${percent}`,
    done: '追従するようになりました。',
    keptUpTo: (time) => `${lead(time)}で見失いました。その前までは残しています。`,
    keptFrom: (time) => `${lead(time)}より前では見つかりませんでした。それ以降は残しています。`,
    keptBetween: (from, to) => `見つかったのは${mid(`${from}〜${to}`)}だけです。その部分は残しています。`,
    objectFinds: '「被写体に追従」なら、見失ってもまた見つけます。',
    notDone: 'トラッキングできませんでした。別の場所か、別の時点を選んでください。',
    failed: {
      NothingToHold: 'その場所には模様が少なすぎます。輪郭のある場所を選ぶか、「被写体に追従」を使ってください。',
      ObjectNotFollowed: 'モデルが対象を見つけられませんでした。対象がよく見える時点を選んでください。',
      LostAtOnce: '次のフレームで見失いました。もっと広く囲んでください。',
      NotThere: 'その間にクリップが変更されました。もう一度トラッキングしてください。',
    },
  },
}
export const trackErrorsJa: typeof trackErrorsEn = {
  NotThere: 'この時点では、下のトラックに動画がありません。両方が表示される位置に再生ヘッドを移動してください。',
  TooLongToFollow: '一度にトラッキングするには長すぎます。先にクリップを2分以下に短くしてください。',
}
export const trackJobsJa: typeof trackJobsEn = {
  steady: (s) => `手ブレ補正: ${s}`,
  follow: (s) => `トラッキング: ${s}`,
  reframe: (s) => `リフレーム: ${s}`,
  'steady-preview': (s) => `再生の準備: ${s}`,
}

/** voice.ts: a voice recorded while the timeline plays. */
export const voiceJa: typeof voiceEn = {
  record: '声を録音',
  which: 'マイクを選択',
  silent: '話している間、動画の音は出ません。',
  micGone: 'マイクの接続が切れました。そこまでに話した内容は残っています。',
}

/** said.ts: the search in what is said. */
export const saidJa: typeof saidEn = {
  title: '話した内容',
  play: 'この部分を再生',
  stop: '停止',
  noFile: 'その名前のファイルはありません',
  unheard: (n) => `まだ聞き取っていないファイル: ${n}件`,
  listen: '声を探す',
  listening: (n) => `${n}件のファイルを聞き取っています…`,
}

/** pauses.ts: the list of pauses and ums. */
export const pausesJa: typeof pausesEn = {
  title: '間とフィラー',
  where: '探す範囲',
  all: 'タイムライン全体',
  clips: '選択したクリップ',
  what: '探すもの',
  pauses: '間',
  ums: 'フィラー',
  atLeast: '最短の長さ',
  breath: '残す間',
  unit: '秒',
  every: 'すべて選択',
  ticked: (n, time) => `${n}件を選択 · ${time}`,
  nothing: '選択なし',
  pause: '間',
  pauseAt: (at, time) => `間: ${at}、${time}`,
  um: (word, at) => `「${word}」: ${at}`,
  play: (name) => `再生: ${name}`,
  stop: (name) => `停止: ${name}`,
  noSound: 'ここには音声がありません。',
  silent: 'ここでは誰も話していません。',
  none: 'この長さの間はありません。',
  noUms: '見つかりませんでした。',
  sounds: '音',
  sound: '音',
  soundAt: (at, time) => `音: ${at}、${time}`,
  noSounds: '見つかりませんでした。',
  missed: '見落としたフィラーがあるかもしれません。「音」も確認してください。',
  soundsHint: '言葉になっていない音です。フィラー、息、笑い声など。',
  unheard: (n) => `未検索のファイル: ${n}件`,
  listen: 'フィラーを探す',
  allBreath: '残す間より短いため、カットする部分がありません。',
  more: (n) => `ほか${n}件`,
  language: '言語',
  words: '探す言葉',
  wordsHint: '読点かコンマで区切ります',
  reset: 'リセット',
  resetHint: '最初の言葉に戻します',
}

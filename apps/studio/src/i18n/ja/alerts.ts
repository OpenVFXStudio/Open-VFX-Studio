// Closing while work runs, and notifications, in Japanese (alerts.ts). The question's own words are also in
// apps/desktop/src/words/ja.ts: change both.
import type { Partly } from '../waiting'
import type { alertsEn } from '../alerts'

export const alertsJa: Partly<typeof alertsEn> = {
  closing: {
    ask: { close: '作業中です。閉じますか？', update: '作業中です。更新しますか？' },
    done: '作業が終わりました。',
    keep: '作業を続ける',
    whenDone: { close: '終わったら閉じる', update: '終わったら更新' },
    now: { close: '今すぐ閉じる', update: '今すぐ更新' },
    go: { close: 'OVS を閉じる', update: '今すぐ更新' },
    waiting: '待機中',
    working: '作業中',
    lost: { close: '閉じると途中までの作業が失われます', update: '更新すると途中までの作業が失われます' },
    more: (n) => `ほか${n}件`,
    region: '終わったら閉じる',
    strip: { close: '作業が終わると OVS は閉じます', update: '作業が終わると OVS は更新されます' },
    keepOpen: '閉じない',
    stayed: (names) => `OVS を閉じませんでした。完了しなかった作業: ${names}`,
    stayedCore: 'OVS を閉じませんでした。コアが停止したため、作業は完了していません。',
    dismiss: '閉じる',
  },
  notify: {
    section: '通知',
    on: '通知を表示',
    onHint: '別のウィンドウを使っている間に、10秒以上かかった作業が終わるとお知らせします。',
    which: '通知する内容',
    kinds: { renders: '書き出し', made: 'AI で生成したもの', installs: 'インストール', agent: 'エージェント: 作業の完了、または返答待ち' },
    sound: '音',
    mute: '通知を止める',
    muteFor: { off: '止めない', hour: '1時間', morning: '明日の朝まで', always: '再開するまで' },
    mutedUntil: (when) => `${when} まで通知オフ`,
    muted: '通知オフ',
    turnOn: '再開',
    bell: '通知を止める',
    test: 'テスト通知',
    windowsOff: 'Windows の設定で OVS の通知がオフになっています。',
    openWindows: '設定を開く',
    dev: 'ソースから起動した OVS は通知を送りません。',
    desktopOnly: '通知はデスクトップアプリで使えます。',
  },
}

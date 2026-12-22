// OVS's own effects and text templates in Japanese (own.ts).
import type { Partly } from '../waiting'
import type { ownEn } from '../own'

export const ownJa: Partly<typeof ownEn> = {
  effects: {
    'chromatic-aberration': {
      title: '色収差',
      about: '赤と青を指定した角度 (0度は右、90度は下) にずらします。安価なレンズで色がにじんだように見えます。',
      labels: { amount: '量 (ピクセル)', angle: '角度 (度、0 = 右、90 = 下)' },
    },
    'film-grain': {
      title: 'フィルムグレイン',
      about: '古いフィルムのように、フレームごとに変わる細かいノイズを加えます。',
      labels: { amount: '量', size: '粒子のサイズ', mono: 'モノクロの粒子' },
    },
    glitch: {
      title: 'グリッチ',
      about: '映像を帯状に分け、一部を横にずらして色もずらします。信号が乱れたように見えます。',
      labels: { strength: '強さ', blocks: '帯の数', speed: '1秒あたりの変化' },
    },
    vignette: {
      title: 'ビネット',
      about: '映像の四隅を暗くするか色を付けて、視線を中央に集めます。',
      labels: { amount: '量', softness: '柔らかさ', color: '色' },
    },
  },
  fields: { color: '色', accent: 'アクセント色', font: 'フォント', size: 'サイズ', inSec: '現れる時間', outSec: '消える時間', place: '位置', boxColor: 'ボックスの色' },
  texts: {
    'text-chapter': {
      title: 'チャプター',
      fields: { label: 'ラベル', title: 'タイトル', background: '背景' },
      props: { label: '第1章', title: 'すべての始まり' },
    },
    'text-headline': {
      title: '見出し',
      fields: { title: '見出し', sub: '下の行' },
      props: { title: 'ひと言で伝える見出し', sub: '補足をここに短く添えます' },
    },
    'text-hook': {
      title: 'つかみ',
      fields: { text: '文', accent: '最後の行のボックス' },
      props: { text: '誰も教えてくれない\n動画編集の\n本当のコツ' },
    },
    'text-lower-third': {
      title: '名前と肩書き',
      fields: { name: '名前', role: '肩書き', plate: 'プレート', plateColor: 'プレートの色' },
      props: { name: '佐藤 美咲', role: '撮影監督' },
    },
    'text-plain': {
      title: 'テキスト',
      fields: { text: 'テキスト', box: 'ボックス' },
      props: { text: 'テキストを入力' },
    },
    'text-quote': {
      title: '引用',
      fields: { quote: '引用文', author: '発言者', shade: '映像を暗くする' },
      props: { quote: 'シンプルさは\n究極の洗練である', author: 'レオナルド・ダ・ヴィンチ' },
    },
    'text-tag': {
      title: '場所と時刻',
      fields: { where: '場所', when: '時刻', pin: 'ピン' },
      props: { where: '東京・下北沢', when: '午前7時40分' },
    },
  },
}

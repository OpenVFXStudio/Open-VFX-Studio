// The project's size and frame rate in Japanese (project.ts).
import type { Partly } from '../waiting'
import type { projectEn } from '../project'

export const projectJa: Partly<typeof projectEn> = {
  openFolder: 'フォルダーを開く',
  size: '画面サイズ',
  shapes: { '16:9': '横長', '9:16': '縦長 (ショート、リール)', '1:1': '正方形', '4:5': '縦長 (Instagram)', '21:9': '映画のようなワイド' },
  width: '幅 (ピクセル)',
  height: '高さ (ピクセル)',
  apply: '適用',
  range: '16〜8192 の整数で入力してください。',
  frameRate: 'フレームレート',
  fps: (n) => `${n} fps`,
  rateFixed: '変更できるのは、タイムラインが空のときだけです。',
}

// The fonts a caption or a title can be set in: those of a list that this computer has. A font is there when words set in
// it are not as wide as in every fallback.
const KNOWN = [
  'Malgun Gothic', 'Noto Sans KR', 'Pretendard', 'NanumGothic', 'NanumSquare', 'NanumBarunGothic', 'NanumMyeongjo', 'Noto Serif KR', 'Black Han Sans', 'Do Hyeon', 'Jua', 'Gmarket Sans TTF', 'KoPubWorldDotum',
  // Those of Windows for Japanese and Chinese.
  'Yu Gothic', 'Yu Gothic UI', 'Yu Mincho', 'Meiryo', 'Meiryo UI', 'BIZ UDGothic', 'BIZ UDMincho', 'MS Gothic', 'MS PGothic', 'MS Mincho', 'MS PMincho', 'UD Digi Kyokasho N-R',
  'Microsoft YaHei', 'Microsoft YaHei UI', 'DengXian', 'SimHei', 'SimSun', 'NSimSun', 'KaiTi', 'FangSong', 'Microsoft JhengHei', 'Microsoft JhengHei UI', 'MingLiU', 'PMingLiU', 'DFKai-SB', 'Noto Sans JP', 'Noto Sans SC', 'Noto Sans TC',
  'Gulim', 'Dotum', 'Batang', 'Gungsuh', 'Segoe UI', 'Bahnschrift', 'Arial', 'Arial Black', 'Impact', 'Verdana', 'Trebuchet MS', 'Georgia', 'Times New Roman', 'Consolas', 'Courier New',
]
let found: readonly string[] | null = null

export function fonts(): readonly string[] {
  if (found) return found
  const g = document.createElement('canvas').getContext('2d')
  if (!g) return KNOWN.slice(0, 1)
  const wide = (font: string) => {
    g.font = `40px ${font}`
    return g.measureText('자막 Wim 123 あ漢').width
  }
  const bases = ['monospace', 'serif', 'sans-serif']
  const plain = bases.map(wide)
  found = KNOWN.filter((f) => bases.some((b, i) => wide(`"${f}", ${b}`) !== plain[i]))
  return found.length ? found : (found = KNOWN.slice(0, 1))
}

// The words of the project's size and frame rate (workspace/ProjectSettings.tsx).
export const projectEn = {
  openFolder: 'Open folder',
  size: 'Size',
  shapes: { '16:9': 'Landscape', '9:16': 'Vertical (Shorts, Reels)', '1:1': 'Square', '4:5': 'Portrait (Instagram)', '21:9': 'Wide, like a film' },
  width: 'Width in pixels',
  height: 'Height in pixels',
  apply: 'Apply',
  range: 'Whole numbers from 16 to 8192.',
  frameRate: 'Frame rate',
  fps: (n: number) => `${n} fps`,
  rateFixed: 'Only while the timeline is empty.',
}

export const projectKo: typeof projectEn = {
  openFolder: '폴더 열기',
  size: '화면 크기',
  shapes: { '16:9': '가로', '9:16': '세로 (쇼츠, 릴스)', '1:1': '정사각형', '4:5': '세로 (인스타그램)', '21:9': '영화처럼 넓게' },
  width: '너비(픽셀)',
  height: '높이(픽셀)',
  apply: '적용',
  range: '16부터 8192까지 정수로 써 주세요.',
  frameRate: '프레임 레이트',
  fps: (n: number) => `${n} fps`,
  rateFixed: '타임라인이 비어 있을 때만 바꿀 수 있어요.',
}

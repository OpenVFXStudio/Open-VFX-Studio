// The words of a Mac's menu bar (appMenu.ts), in the studio's language: Electron has its own in English only.
import { wordsBy } from './words/index.js'

const EN = {
  about: 'About Open VFX Studio',
  settings: 'Settings…',
  hide: 'Hide Open VFX Studio',
  hideOthers: 'Hide others',
  showAll: 'Show all',
  quit: 'Quit Open VFX Studio',
  edit: 'Edit',
  undo: 'Undo',
  redo: 'Redo',
  cut: 'Cut',
  copy: 'Copy',
  paste: 'Paste',
  delete: 'Delete',
  selectAll: 'Select all',
  window: 'Window',
  minimize: 'Minimize',
  zoom: 'Zoom',
  close: 'Close',
}

const KO: typeof EN = {
  about: 'Open VFX Studio에 관하여',
  settings: '설정…',
  hide: 'Open VFX Studio 가리기',
  hideOthers: '다른 앱 가리기',
  showAll: '모두 보기',
  quit: 'Open VFX Studio 종료',
  edit: '편집',
  undo: '실행 취소',
  redo: '다시 실행',
  cut: '잘라내기',
  copy: '복사',
  paste: '붙여넣기',
  delete: '삭제',
  selectAll: '모두 선택',
  window: '창',
  minimize: '최소화',
  zoom: '확대/축소',
  close: '닫기',
}

export type MenuWords = typeof EN
export const menuWords = wordsBy('menu', EN, KO)

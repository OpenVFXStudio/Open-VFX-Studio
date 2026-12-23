// The words of a project's timelines (timeline/TimelineSwitch.tsx), in every language. "Sequence" is the code's word only.
export const timelinesEn = {
  /** The button and its menu, when there is only one. */
  title: 'Timelines',
  /** The button's name when it shows the open one. */
  open: (name: string) => `Timeline: ${name}`,
  /** The first timeline of every project (stored as Main, in English). */
  main: 'Main',
  add: 'New timeline',
  named: (n: number) => `Timeline ${n}`,
  copyOf: (name: string) => `${name} copy`,
  nameField: 'Timeline name',
  /** Asked before deleting one that lies in others as a clip; `where`: their names. */
  deleteUsed: (name: string, where: string[]) => `${name} is also a clip in ${where.join(', ')}. Delete it there too?`,
  previous: 'Previous timeline',
  next: 'Next timeline',
  /** In History. */
  edit: {
    add: (name: string) => `New timeline: ${name}`,
    duplicate: (name: string) => `Duplicate timeline: ${name}`,
    rename: (name: string) => `Rename timeline: ${name}`,
    delete: (name: string) => `Delete timeline: ${name}`,
  },
}
type Words = typeof timelinesEn

export const timelinesKo: Words = {
  title: '타임라인',
  open: (name) => `타임라인: ${name}`,
  main: '메인',
  add: '새 타임라인',
  named: (n) => `타임라인 ${n}`,
  copyOf: (name) => `${name} 사본`,
  nameField: '타임라인 이름',
  deleteUsed: (name, where) => `이 타임라인(${name})은 다른 타임라인에도 클립으로 들어 있어요: ${where.join(', ')}. 거기서도 지울까요?`,
  previous: '이전 타임라인',
  next: '다음 타임라인',
  edit: {
    add: (name) => `새 타임라인: ${name}`,
    duplicate: (name) => `타임라인 복제: ${name}`,
    rename: (name) => `타임라인 이름 바꾸기: ${name}`,
    delete: (name) => `타임라인 삭제: ${name}`,
  },
}

export const timelinesJa: Words = {
  title: 'タイムライン',
  open: (name) => `タイムライン: ${name}`,
  main: 'メイン',
  add: '新規タイムライン',
  named: (n) => `タイムライン ${n}`,
  copyOf: (name) => `${name} のコピー`,
  nameField: 'タイムラインの名前',
  deleteUsed: (name, where) => `「${name}」は、ほかのタイムラインにもクリップとして入っています: ${where.join('、')}。そこからも削除しますか?`,
  previous: '前のタイムライン',
  next: '次のタイムライン',
  edit: {
    add: (name) => `新規タイムライン: ${name}`,
    duplicate: (name) => `タイムラインを複製: ${name}`,
    rename: (name) => `タイムラインの名前を変更: ${name}`,
    delete: (name) => `タイムラインを削除: ${name}`,
  },
}

export const timelinesZhHans: Words = {
  title: '时间轴',
  open: (name) => `时间轴：${name}`,
  main: '主时间轴',
  add: '新建时间轴',
  named: (n) => `时间轴 ${n}`,
  copyOf: (name) => `${name} 副本`,
  nameField: '时间轴名称',
  deleteUsed: (name, where) => `“${name}”还作为片段放在这些时间轴里：${where.join('、')}。要一并删除吗？`,
  previous: '上一个时间轴',
  next: '下一个时间轴',
  edit: {
    add: (name) => `新建时间轴：${name}`,
    duplicate: (name) => `创建时间轴副本：${name}`,
    rename: (name) => `重命名时间轴：${name}`,
    delete: (name) => `删除时间轴：${name}`,
  },
}

export const timelinesZhHant: Words = {
  title: '時間軸',
  open: (name) => `時間軸：${name}`,
  main: '主時間軸',
  add: '新增時間軸',
  named: (n) => `時間軸 ${n}`,
  copyOf: (name) => `${name} 副本`,
  nameField: '時間軸名稱',
  deleteUsed: (name, where) => `「${name}」也以片段放在這些時間軸裡：${where.join('、')}。要一併刪除嗎？`,
  previous: '上一個時間軸',
  next: '下一個時間軸',
  edit: {
    add: (name) => `新增時間軸：${name}`,
    duplicate: (name) => `再製時間軸：${name}`,
    rename: (name) => `重新命名時間軸：${name}`,
    delete: (name) => `刪除時間軸：${name}`,
  },
}

export const timelinesEs: Words = {
  title: 'Líneas de tiempo',
  open: (name) => `Línea de tiempo: ${name}`,
  main: 'Principal',
  add: 'Nueva línea de tiempo',
  named: (n) => `Línea de tiempo ${n}`,
  copyOf: (name) => `${name} (copia)`,
  nameField: 'Nombre de la línea de tiempo',
  deleteUsed: (name, where) => `«${name}» también es un clip en ${where.join(', ')}. ¿Eliminarla también ahí?`,
  previous: 'Línea de tiempo anterior',
  next: 'Línea de tiempo siguiente',
  edit: {
    add: (name) => `Nueva línea de tiempo: ${name}`,
    duplicate: (name) => `Duplicar línea de tiempo: ${name}`,
    rename: (name) => `Renombrar línea de tiempo: ${name}`,
    delete: (name) => `Eliminar línea de tiempo: ${name}`,
  },
}

export const timelinesPtBR: Words = {
  title: 'Linhas do tempo',
  open: (name) => `Linha do tempo: ${name}`,
  main: 'Principal',
  add: 'Nova linha do tempo',
  named: (n) => `Linha do tempo ${n}`,
  copyOf: (name) => `${name} (cópia)`,
  nameField: 'Nome da linha do tempo',
  deleteUsed: (name, where) => `“${name}” também é um clipe em ${where.join(', ')}. Excluir lá também?`,
  previous: 'Linha do tempo anterior',
  next: 'Próxima linha do tempo',
  edit: {
    add: (name) => `Nova linha do tempo: ${name}`,
    duplicate: (name) => `Duplicar linha do tempo: ${name}`,
    rename: (name) => `Renomear linha do tempo: ${name}`,
    delete: (name) => `Excluir linha do tempo: ${name}`,
  },
}

export const timelinesFr: Words = {
  title: 'Timelines',
  open: (name) => `Timeline : ${name}`,
  main: 'Principale',
  add: 'Nouvelle timeline',
  named: (n) => `Timeline ${n}`,
  copyOf: (name) => `${name} (copie)`,
  nameField: 'Nom de la timeline',
  deleteUsed: (name, where) => `« ${name} » est aussi un clip dans ${where.join(', ')}. La supprimer là aussi ?`,
  previous: 'Timeline précédente',
  next: 'Timeline suivante',
  edit: {
    add: (name) => `Nouvelle timeline : ${name}`,
    duplicate: (name) => `Dupliquer la timeline : ${name}`,
    rename: (name) => `Renommer la timeline : ${name}`,
    delete: (name) => `Supprimer la timeline : ${name}`,
  },
}

export const timelinesDe: Words = {
  title: 'Timelines',
  open: (name) => `Timeline: ${name}`,
  main: 'Haupt-Timeline',
  add: 'Neue Timeline',
  named: (n) => `Timeline ${n}`,
  copyOf: (name) => `${name} (Kopie)`,
  nameField: 'Name der Timeline',
  deleteUsed: (name, where) => `„${name}“ liegt auch als Clip in: ${where.join(', ')}. Dort ebenfalls löschen?`,
  previous: 'Vorherige Timeline',
  next: 'Nächste Timeline',
  edit: {
    add: (name) => `Neue Timeline: ${name}`,
    duplicate: (name) => `Timeline duplizieren: ${name}`,
    rename: (name) => `Timeline umbenennen: ${name}`,
    delete: (name) => `Timeline löschen: ${name}`,
  },
}

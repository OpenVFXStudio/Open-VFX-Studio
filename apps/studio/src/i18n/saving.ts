// The words of a save that fails (panels/SaveStrip.tsx, the title bar, the question before closing). The line of the
// question is also in the shell (apps/desktop/src/closeWords.ts): change both.
export const savingEn = {
  saves: {
    region: 'Saving the project',
    /** The title bar, in the place of "Saved". */
    notSaved: 'Not saved',
    /** The strip: what is wrong, then what to do. */
    why: {
      diskFull: 'The disk is full, so your edits cannot be saved.',
      noAccess: 'OVS cannot write to the project folder, so your edits cannot be saved.',
      folderGone: 'The project folder is not there, so your edits cannot be saved.',
      other: 'Your edits cannot be saved.',
    },
    keepOpen: 'Keep OVS open. It tries again by itself.',
    /** The toast once a save works. */
    again: 'Your edits are saved again.',
    /** The line of the question before closing. */
    unsaved: 'Edits not saved yet',
  },
}

export const savingKo: typeof savingEn = {
  saves: {
    region: '프로젝트 저장',
    notSaved: '저장 안 됨',
    why: {
      diskFull: '디스크가 가득 차서 편집을 저장하지 못했어요.',
      noAccess: '프로젝트 폴더에 쓸 수 없어서 편집을 저장하지 못했어요.',
      folderGone: '프로젝트 폴더가 없어서 편집을 저장하지 못했어요.',
      other: '편집을 저장하지 못했어요.',
    },
    keepOpen: 'OVS를 닫지 마세요. 저장될 때까지 다시 시도해요.',
    again: '편집을 모두 저장했어요.',
    unsaved: '저장 안 된 편집',
  },
}

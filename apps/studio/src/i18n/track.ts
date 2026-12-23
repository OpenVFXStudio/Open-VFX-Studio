// The words of Steady and Follow (en.ts and ko.ts take them as `track`), and of their jobs (as part of `jobs.kinds`).

export const trackEn = {
  steady: {
    title: 'Steady',
    hint: 'Takes the shake out of a handheld shot.',
    go: 'Steady',
    amount: 'Amount',
    remove: 'Remove',
    /** While the clip is measured: how far it is. */
    measuring: (percent: string) => `Measuring the shake, ${percent}`,
    cancel: 'Cancel',
    /** How much larger the picture is made, as 8 %. */
    zoom: (percent: string) => `Enlarged by ${percent}, so no edge shows.`,
    /** On the picture while the steadied file is made, and when it could not be. */
    preparing: 'Steadying…',
    shownUnsteady: 'Shown unsteadied',
    shownUnsteadyWhy: 'The preview could not be made. The export is steadied all the same.',
  },
  follow: {
    title: 'Follow',
    hint: 'Pins this to something that moves in the video under it.',
    object: 'Follow object',
    area: 'Follow area',
    /** Before the two choices of what comes along with the place. */
    also: 'Also',
    size: 'Size',
    turn: 'Turn',
    why: {
      object: 'Your models find it and keep to it, also after it was hidden',
      area: 'Keeps to the pattern in a spot, without a model',
      size: 'Grows and shrinks with it',
      turn: 'Turns with it',
    },
    /** On the preview while it is pointed at. */
    point: 'Drag a box around it, or click it.',
    following: (percent: string) => `Following, ${percent}`,
    done: 'It follows now.',
    keptUpTo: (time: string) => `It was lost at ${time}. The part before that is kept.`,
    keptFrom: (time: string) => `Before ${time} it was not found. The part after that is kept.`,
    keptBetween: (from: string, to: string) => `It was found only from ${from} to ${to}. That part is kept.`,
    objectFinds: 'Follow object finds things again.',
    notDone: 'It could not be followed. Choose another spot or another moment.',
    failed: {
      NothingToHold: 'There is too little pattern in that spot. Choose one with an edge in it, or use Follow object.',
      ObjectNotFollowed: 'The model did not find it. Choose a moment at which it is seen well.',
      LostAtOnce: 'It was lost on the next frame. Choose a larger part of it.',
      NotThere: 'The clip was changed meanwhile. Follow it again.',
    },
  },
}

export const trackKo: typeof trackEn = {
  steady: {
    title: '손떨림 보정',
    hint: '손으로 들고 찍은 영상의 흔들림을 잡아요.',
    go: '보정',
    amount: '세기',
    remove: '없애기',
    measuring: (percent: string) => `흔들림 재는 중, ${percent}`,
    cancel: '취소',
    zoom: (percent: string) => `가장자리가 보이지 않게 ${percent} 키웠어요.`,
    preparing: '흔들림 잡는 중…',
    shownUnsteady: '보정 전 화면',
    shownUnsteadyWhy: '미리보기를 만들지 못했어요. 내보낸 영상은 보정돼요.',
  },
  follow: {
    title: '따라가기',
    hint: '아래 영상에서 움직이는 것에 붙여요.',
    object: '물체 따라가기',
    area: '영역 따라가기',
    also: '함께',
    size: '크기',
    turn: '회전',
    why: {
      object: '모델이 물체를 찾아서 따라가요. 가려졌다 나와도 다시 찾아요',
      area: '그 자리의 무늬를 따라가요. 모델이 필요 없어요',
      size: '물체와 함께 커지고 작아져요',
      turn: '물체와 함께 돌아요',
    },
    point: '따라갈 것을 상자로 감싸거나 클릭하세요.',
    following: (percent: string) => `따라가는 중, ${percent}`,
    done: '이제 따라가요.',
    keptUpTo: (time: string) => `${time}에서 놓쳤어요. 그 앞까지는 남겨 뒀어요.`,
    keptFrom: (time: string) => `${time} 앞에서는 찾지 못했어요. 그 뒤는 남겨 뒀어요.`,
    keptBetween: (from: string, to: string) => `${from}부터 ${to}까지만 찾았어요. 그 부분은 남겨 뒀어요.`,
    objectFinds: '물체 따라가기를 쓰면 놓친 것도 다시 찾아요.',
    notDone: '따라가지 못했어요. 다른 곳이나 다른 순간을 골라 주세요.',
    failed: {
      NothingToHold: '그 자리에는 무늬가 너무 적어요. 테두리가 있는 곳을 고르거나 물체 따라가기를 써 보세요.',
      ObjectNotFollowed: '모델이 찾지 못했어요. 잘 보이는 순간을 골라 주세요.',
      LostAtOnce: '바로 다음 프레임에서 놓쳤어요. 더 넓게 골라 주세요.',
      NotThere: '그사이 클립이 바뀌었어요. 다시 따라가 주세요.',
    },
  },
}

/** Refusals of the two, by the core's code (as part of `errors.code`). */
export const trackErrorsEn = {
  NotThere: 'There is no video under it at this moment. Move the playhead to where both are shown.',
  TooLongToFollow: 'That is too long to follow at once. Cut the clip to two minutes or less first.',
}
export const trackErrorsKo: typeof trackErrorsEn = {
  NotThere: '지금 이 순간 아래에 영상이 없어요. 둘 다 보이는 곳으로 재생 헤드를 옮겨 주세요.',
  TooLongToFollow: '한 번에 따라가기에는 너무 길어요. 먼저 클립을 2분 이하로 잘라 주세요.',
}

/** A job's line in Jobs, by its kind. */
export const trackJobsEn = {
  steady: (s: string) => `Steady ${s}`,
  follow: (s: string) => `Follow something in ${s}`,
  reframe: (s: string) => `Reframe ${s}`,
  /** The steadied file the preview plays. */
  'steady-preview': (s: string) => `Preparing ${s} for playback`,
}
export const trackJobsKo: typeof trackJobsEn = {
  steady: (s: string) => `손떨림 보정: ${s}`,
  follow: (s: string) => `따라가기: ${s}`,
  reframe: (s: string) => `화면 맞추기: ${s}`,
  'steady-preview': (s: string) => `재생 준비: ${s}`,
}

// The words of the public model collection in the library (panels/Collection.tsx): what is known of an entry on this
// kind of PC, its update, and the state of the list itself.
export const collectionEn = {
  collection: {
    cap: { 'clean-sound': 'Noise removal', 'track-points': 'Follow points', 'remove-object': 'Object removal', 'frames-between': 'Smooth slow motion' } as Record<string, string>,
    /** What such a model does, as it reads inside modelStore.askAgentFor. */
    ask: { 'clean-sound': 'removes noise from speech', 'track-points': 'follows points in video', 'remove-object': 'takes objects out of video', 'frames-between': 'draws the frames between two frames' } as Record<string, string>,
    untried: 'Not tried on this kind of PC yet.',
    tried: (work: string, card: string, date: string) => `Tried: ${work} (${card}, ${date})`,
    triedTook: (work: string, seconds: string, card: string, date: string) => `Tried: ${work}, ${seconds} s (${card}, ${date})`,
    elsewhere: 'Tried on another kind of PC only.',
    needs: (size: string) => `Needs ${size} GPU memory`,
    forThisPc: 'For this PC',
    withdrawn: (why: string) => `Taken back by OVS: ${why}`,
    newer: 'A newer version is out.',
    update: 'Update',
    page: 'Its page',
    askTitle: 'Install one nobody has tried here?',
    askBody: (name: string) => `${name} is made for this kind of PC, but nobody has run it on one yet. If it does not work, remove it: nothing else changes.`,
    install: 'Install',
    cancel: 'Cancel',
    agentAsks: (client: string, name: string, gb: string) => `${client} wants to install ${name} (${gb}). Nobody has tried it on this kind of PC yet.`,
    list: (date: string) => `List from ${date}`,
    leftOut: (n: number) => (n === 1 ? 'One more model needs a newer Open VFX Studio.' : `${n} more models need a newer Open VFX Studio.`),
    needsNewer: 'New models need a newer Open VFX Studio. The ones here go on working.',
    refused: {
      Withdrawn: 'OVS has taken this model back. It can no longer be installed.',
      NotTried: 'Nobody has tried this model on this kind of PC yet.',
      NoUpdate: 'It is up to date.',
      RegistryUnavailable: 'The list could not be updated. The one here stays.',
    } as Record<string, string>,
  },
}

export const collectionKo: typeof collectionEn = {
  collection: {
    cap: { 'clean-sound': '잡음 제거', 'track-points': '점 따라가기', 'remove-object': '물체 지우기', 'frames-between': '부드러운 슬로 모션' },
    ask: { 'clean-sound': '말소리에서 잡음을 지우는', 'track-points': '영상에서 점을 따라가는', 'remove-object': '영상에서 물체를 지우는', 'frames-between': '두 프레임 사이의 프레임을 그리는' },
    untried: '이런 PC에서는 아직 써 보지 않았어요.',
    tried: (work, card, date) => `써 본 기록: ${work} (${card}, ${date})`,
    triedTook: (work, seconds, card, date) => `써 본 기록: ${work}, ${seconds}초 (${card}, ${date})`,
    elsewhere: '다른 종류의 PC에서만 써 봤어요.',
    needs: (size) => `GPU 메모리 ${size} 필요`,
    forThisPc: '이 PC에 맞는 버전',
    withdrawn: (why) => `OVS가 내린 모델이에요: ${why}`,
    newer: '새 버전이 나왔어요.',
    update: '업데이트',
    page: '모델 소개',
    askTitle: '아직 아무도 써 보지 않은 모델을 설치할까요?',
    askBody: (name) => `${name}: 이런 PC에 맞게 만들었지만 아직 돌려 본 사람이 없어요. 안 되면 삭제하세요. 다른 건 바뀌지 않아요.`,
    install: '설치',
    cancel: '취소',
    agentAsks: (client, name, gb) => `${client}의 설치 요청: ${name} (${gb}). 이런 PC에서는 아직 아무도 써 보지 않았어요.`,
    list: (date) => `${date} 목록`,
    leftOut: (n) => `모델 ${n}개는 Open VFX Studio를 업데이트해야 쓸 수 있어요.`,
    needsNewer: '새로 나온 모델을 보려면 Open VFX Studio를 업데이트하세요. 지금 있는 모델은 그대로 쓸 수 있어요.',
    refused: {
      Withdrawn: 'OVS가 내린 모델이라 더는 설치할 수 없어요.',
      NotTried: '이런 PC에서는 아직 아무도 써 보지 않은 모델이에요.',
      NoUpdate: '이미 최신 버전이에요.',
      RegistryUnavailable: '목록을 새로 받지 못했어요. 지금 있는 목록은 그대로예요.',
    },
  },
}

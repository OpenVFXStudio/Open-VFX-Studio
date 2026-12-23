// The words of the "Needs model" mark and its card (en.ts and ko.ts take them as `needs`), shared by every tool that asks
// a model for something.

export const needsEn = {
  mark: 'Needs model',
  /** The mark's name for screen readers. */
  markOf: (tool: string) => `${tool}: needs a model`,
  title: (tool: string) => `${tool} needs a model`,
  /** No model for it is known to the library: what kind of model it is, in one line. */
  kind: {
    segment: 'A model that outlines what you point at, and follows the outline.',
    'cut-out': 'A model that cuts people out of a video.',
    detect: 'A model that finds things by words.',
    'remove-object': 'A model that paints an object out.',
    'upscale-video': 'A model that draws a video larger, with finer detail.',
    'frames-between': 'A model that draws the frames between two frames.',
    'speech-to-text': 'A model that writes down speech.',
    depth: 'A model that makes a depth picture.',
    pose: 'A model that finds body joints.',
    'pose-whole-body': 'A model that finds body, hand and face points.',
    'track-points': 'A model that follows points through a video.',
    'clean-sound': 'A model that takes noise out of speech.',
  },
  kindOther: 'A model that does this job.',
  ask: 'Ask agent',
  connect: 'Connect agent',
  library: 'Model library',
  close: 'Close',
  reading: 'Looking in the model library…',
  /** What goes in the agent's message box. */
  request: (name: string, id: string, job: string, tool: string, project: string) =>
    `For "${tool}" in the project "${project}" I need a model for the job "${job}". The model library has ${name} (${id}): install that one, or another from OVS's own collection if it runs better on this PC. Tell me its size and licence first.`,
  requestFind: (kind: string, job: string, tool: string, project: string, pc: string) =>
    `For "${tool}" in the project "${project}" I need this: ${kind} The job is "${job}". Look in OVS's own collection of models first (find_models). If it has none that runs on this PC (${pc}), find one, tell me what it is, its size and its licence, then make it work with write_model. What it gets and must give back is in get_guide("models"), "A model for one of OVS's tools".`,
  /** Models that do this kind of work but were connected before the job had rules, so OVS cannot call them for it. */
  older: (list: string) => `Already here, but from before this tool: ${list}. Your agent has to reconnect a model before OVS can use it for this.`,
  /** Goes on after either request. */
  requestOlder: (ids: string, job: string) =>
    `Already installed: ${ids}, connected before the job "${job}" had rules, so OVS cannot use it here. If one of these suits this PC, do not get another model: rewrite its connection for "${job}" with write_model, under the same id.`,
  noGpu: 'no graphics card OVS can use',
}

export const needsKo: typeof needsEn = {
  mark: '모델 필요',
  markOf: (tool) => `${tool}: 모델 필요`,
  title: (tool) => `${tool}: 모델이 필요해요`,
  kind: {
    segment: '가리킨 물체의 윤곽을 따서 따라가는 모델이에요.',
    'cut-out': '영상에서 사람을 오려내는 모델이에요.',
    detect: '말로 물체를 찾는 모델이에요.',
    'remove-object': '물체를 지우고 그 자리를 메우는 모델이에요.',
    'upscale-video': '영상을 더 크고 곱게 그리는 모델이에요.',
    'frames-between': '두 프레임 사이의 프레임을 그리는 모델이에요.',
    'speech-to-text': '말을 글로 옮기는 모델이에요.',
    depth: '깊이 그림을 만드는 모델이에요.',
    pose: '몸의 관절을 찾는 모델이에요.',
    'pose-whole-body': '몸, 손, 얼굴의 점을 찾는 모델이에요.',
    'track-points': '영상 속 점들을 따라가는 모델이에요.',
    'clean-sound': '말소리에서 잡음을 없애는 모델이에요.',
  },
  kindOther: '이 일을 하는 모델이에요.',
  ask: '에이전트에게',
  connect: '에이전트 연결',
  library: '모델 라이브러리',
  close: '닫기',
  reading: '모델 라이브러리를 보는 중…',
  request: (name, id, job, tool, project) =>
    `"${project}" 프로젝트에서 "${tool}" 기능을 쓰려면 "${job}" 작업을 하는 모델이 필요해요. 모델 라이브러리에 ${name}(${id})가 있으니 그걸 설치해 주세요. OVS 모음에 이 PC에 더 맞는 게 있으면 그걸로 해도 돼요. 설치하기 전에 용량과 라이선스를 알려 주세요.`,
  requestFind: (kind, job, tool, project, pc) =>
    `"${project}" 프로젝트에서 "${tool}" 기능을 쓰려고 해요. 필요한 것: ${kind} 작업 이름은 "${job}"이에요. 먼저 OVS 모음에서 찾아 주세요(find_models). 이 PC(${pc})에서 돌아가는 게 없으면 다른 모델을 찾아서 어떤 모델인지, 용량과 라이선스를 알려 주고 write_model로 쓸 수 있게 해 주세요. 무엇을 받아 무엇을 돌려줘야 하는지는 get_guide("models")의 "A model for one of OVS's tools"에 있어요.`,
  older: (list) => `이미 있는 모델: ${list}. 이 기능이 생기기 전에 연결한 모델이라 에이전트가 먼저 다시 연결해야 해요.`,
  requestOlder: (ids, job) =>
    `이미 설치된 모델: ${ids}. "${job}" 작업의 규칙이 생기기 전에 연결해서 OVS가 여기에 쓰지 못해요. 그중 이 PC에 맞는 게 있으면 새 모델을 찾지 말고, write_model로 같은 id 그대로 "${job}"에 맞게 연결을 다시 써 주세요.`,
  noGpu: 'OVS가 쓸 수 있는 그래픽카드 없음',
}

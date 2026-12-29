// The pages of the model collection, made from its entries (scripts/collection.mjs pages), so that no page can say
// something its entry does not.

/** What a model is for: the heading it stands under, and the end of the sentence a person hands to their agent. */
const USES = {
  'clean-sound': { en: 'Clean up sound', ko: '소리 깨끗하게', ask: 'remove the noise from the clip I have selected' },
  'track-points': { en: 'Follow points', ko: '점 따라가기', ask: 'follow the point I pick in my video' },
  segment: { en: 'Cut out things', ko: '물체 오려내기', ask: 'cut out the thing I point at in my video' },
  'remove-background': { en: 'Remove the background', ko: '배경 지우기', ask: 'remove the background of my clip' },
  detect: { en: 'Find things by words', ko: '말로 물체 찾기', ask: 'find what I describe in my video' },
  inpaint: { en: 'Remove things', ko: '물체 지우기', ask: 'remove the thing I point at from my video' },
  'remove-object': { en: 'Remove things', ko: '물체 지우기', ask: 'remove the thing I point at from my video' },
  'cut-out': { en: 'Remove the background', ko: '배경 지우기', ask: 'remove the background of my clip' },
  'upscale-video': { en: 'Upscale', ko: '화질 높이기', ask: 'make my clip larger and sharper' },
  'frames-between': { en: 'Smooth slow motion', ko: '부드러운 슬로 모션', ask: 'make my slow motion smooth' },
  depth: { en: 'Depth and pose', ko: '깊이와 포즈', ask: 'make a depth picture of my clip' },
  pose: { en: 'Depth and pose', ko: '깊이와 포즈', ask: 'find the pose of the person in my clip' },
  'pose-whole-body': { en: 'Depth and pose', ko: '깊이와 포즈', ask: 'find the pose, hands and face of the person in my clip' },
  'speech-to-text': { en: 'Captions', ko: '자막', ask: 'make captions for my video' },
  'text-to-image': { en: 'Pictures', ko: '그림', ask: 'make a picture for my video' },
  'text-to-video': { en: 'Video', ko: '영상', ask: 'make a five second clip for my video: waves at sunset' },
  'image-to-video': { en: 'Video', ko: '영상', ask: 'make a five second clip from the picture I have selected' },
  'text-to-speech': { en: 'Speech', ko: '말소리', ask: 'say this line in my video: Good evening' },
  'text-to-music': { en: 'Music', ko: '음악', ask: 'make calm music for my video' },
  'text-to-sound-effects': { en: 'Sound effects', ko: '효과음', ask: 'make the sound of rain for my video' },
}
const OTHER = { en: 'Other', ko: '그 밖에', ask: 'use it on my video' }
const use = (r) => USES[r.job?.id] ?? USES[r.capabilities.find((c) => USES[c])] ?? OTHER

/** What a build runs on, as a person calls it, and as those who write adapters do. */
const CARDS = { cuda: 'NVIDIA', rocm: 'AMD', xpu: 'Intel', mps: 'Mac', cpu: ['No card', '그래픽카드 없음'] }
const BY = { cuda: 'CUDA', rocm: 'ROCm', xpu: 'XPU', mps: 'MPS' }
const SYSTEMS = { windows: 'Windows', linux: 'Linux', macos: 'macOS' }
const title = (card, ko) => (Array.isArray(CARDS[card]) ? CARDS[card][ko ? 1 : 0] : CARDS[card])

const buildsOf = (r, card) => Object.entries(r.builds).filter(([k]) => k === card || k.endsWith(`-${card}`))
const runs = (r, card) => buildsOf(r, card).some(([, b]) => b.state !== 'does-not-run')

/** One sign for a card: tried, not tried yet, on the processor instead, or not at all. */
function sign(r, card) {
  const builds = buildsOf(r, card)
  if (builds.some(([, b]) => b.state === 'tried')) return '✓'
  if (runs(r, card)) return '○'
  return ['rocm', 'xpu'].includes(card) && runs(r, 'cpu') ? 'CPU' : '–'
}

const esc = (s) => String(s).replace(/\|/g, '\\|').replace(/\s+/g, ' ').trim()
/** The first sentence: the table has room for no more. */
const first = (s) => esc(s).match(/^.*?[.!?](?= |$)/)?.[0] ?? esc(s)
const licence = (s) => ({ mit: 'MIT', 'apache-2.0': 'Apache-2.0' })[s.toLowerCase()] ?? esc(s)
const size = (gb) => (gb < 1 ? `${Math.round(gb * 1000)} MB` : `${gb} GB`)
/** Models that were the program's own once keep the id they had there (`PLAIN` in crates/ovs-core/src/models/collection.rs). */
const PLAIN = ['z-image-turbo']
/** The id a model has inside OVS: the program's own keep theirs. */
const idInOvs = (r) => (r.shipped || PLAIN.includes(r.id) ? r.id : `ovs.${r.id}`)
const MADE = '<!-- Made from the entries by scripts/collection.mjs in OpenVFXStudio/Open-VFX-Studio. Change recipe.json, not this page. -->'

const WORDS = {
  en: {
    head: `# Model adapters for Open VFX Studio

[한국어](README.ko.md)

An adapter is the small piece of code that lets [Open VFX Studio](https://github.com/OpenVFXStudio/Open-VFX-Studio) (OVS) run an AI model
on your PC. **There are no models in here.** When you install one, OVS takes its adapter from this page and downloads the model itself from
the people who made it, on Hugging Face or GitHub.

## Install

1. In OVS, open the model library, pick a model and press **Install**. OVS takes the adapter for your graphics card and leaves the rest.
2. Or find the model below and give your agent the one sentence on its page.
3. Nothing here fits? Ask your agent for the model you want. It writes an adapter for it on your PC.
`,
    legend: '✓ tried on a real PC (its page says which) · ○ made for it, not tried yet: OVS offers to test it after the install · CPU: works without the card, slower · – not with this connection',
    cols: ['Model', 'Licence'],
    jobs: ['For', 'Adapters', ''],
    back: 'All models',
    more: (n) => `and ${n} more`,
    shipped: 'OVS has the adapter; the model is downloaded.',
    withdrawn: 'Taken back',
    foot: `## How this list is kept

- ✓ is written only from a real run, with its date and card. The model's page shows it.
- Every file is pinned to one version and checked by its SHA-256 when it is downloaded. The list is signed, and OVS refuses a changed one.
- Updates are offered in the library. OVS never takes one by itself.

The adapters are [AGPL-3.0](LICENSE), like OVS. Where one follows its makers' code, their LICENSE lies beside it. Each model
keeps the licence of its makers, named on its page.
`,
  },
  ko: {
    head: `# Open VFX Studio 모델 어댑터

[English](README.md)

어댑터는 [Open VFX Studio](https://github.com/OpenVFXStudio/Open-VFX-Studio)(OVS)가 내 PC에서 AI 모델을 돌릴 수 있게 이어 주는 작은 코드예요.
**모델은 여기 없어요.** 설치를 누르면 OVS가 어댑터는 여기서, 모델은 만든 사람들의 Hugging Face나 GitHub 페이지에서 받아요.

## 설치

1. OVS에서 모델 라이브러리를 열고, 모델을 골라 **설치**를 누르세요. 내 그래픽카드에 맞는 어댑터만 받아요.
2. 또는 아래에서 모델 페이지를 열고, 거기 있는 한 문장을 에이전트에게 그대로 전해 주세요.
3. 맞는 모델이 없으면 에이전트에게 원하는 모델을 말하세요. 내 PC에서 어댑터를 직접 만들어 줘요.
`,
    legend: '✓ 실제 PC에서 써 봤어요(어떤 PC인지는 모델 페이지에) · ○ 맞게 만들었지만 아직 써 보지 않았어요(설치한 뒤에 OVS가 시험해 볼지 물어봐요) · CPU: 그래픽카드 없이 돌아가요(느려요) · – 이 연결로는 안 돼요',
    cols: ['모델', '라이선스'],
    jobs: ['하는 일', '어댑터 수', ''],
    back: '모델 전체',
    more: (n) => `외 ${n}개`,
    shipped: '어댑터는 OVS에 있고, 모델은 설치할 때 받아요.',
    withdrawn: '내린 모델',
    foot: `## 이 목록은 이렇게 관리해요

- ✓는 실제로 돌려 본 뒤에만 적어요. 날짜와 그래픽카드는 모델 페이지에 있어요.
- 파일마다 버전을 고정하고, 받을 때 SHA-256으로 확인해요. 목록에는 서명이 있어서, 누가 바꾼 목록은 OVS가 받지 않아요.
- 업데이트는 라이브러리에서 알려만 줘요. OVS가 마음대로 바꾸지 않아요.

어댑터는 OVS와 같은 [AGPL-3.0](LICENSE)이에요. 만든 사람들의 코드를 따른 어댑터에는 그 LICENSE를 함께 넣어요.
모델은 저마다 만든 사람들의 라이선스를 따르고, 모델 페이지에 적혀 있어요.
`,
  },
}

/** The models of each job, in the order of the jobs: `[[{en, ko}, [entry, …]], …]`. Two abilities with one name are one. */
function jobs(all) {
  const by = new Map([...Object.values(USES), OTHER].map((u) => [u.en, [u, []]]))
  for (const r of all) by.get(use(r).en)[1].push(r)
  return [...by.values()].filter(([, list]) => list.length)
}
const pageOf = (job, lang) => `jobs/${job.en.toLowerCase().replace(/[^a-z0-9]+/g, '-')}${lang === 'ko' ? '.ko' : ''}.md`
/** How many names stand beside a job on the front page. */
const NAMES = 3

function front(all, gone, lang) {
  const w = WORDS[lang]
  const out = [MADE, w.head, lang === 'ko' ? '## 모델' : '## Models', '']
  out.push(`| ${w.jobs.join(' | ')} |`, '| --- | --: | --- |')
  for (const [job, list] of jobs(all)) {
    const names = list.slice(0, NAMES).map((r) => esc(r.name)).join(', ')
    const more = list.length > NAMES ? ` ${w.more(list.length - NAMES)}` : ''
    out.push(`| [${job[lang]}](${pageOf(job, lang)}) | ${list.length} | ${names}${more} |`)
  }
  out.push('')
  if (gone.length) out.push(`### ${w.withdrawn}`, '', ...gone.map((g) => `- ${g.id} (${g.date}): ${esc(g.why)}`), '')
  out.push(w.foot)
  return out.join('\n')
}

/** The models of one job. */
function jobPage(job, list, lang) {
  const w = WORDS[lang]
  const ko = lang === 'ko'
  const cards = Object.keys(CARDS)
  const other = pageOf(job, ko ? 'en' : 'ko').slice('jobs/'.length)
  const out = [MADE, `# ${job[lang]}`, '', `[${w.back}](../README${ko ? '.ko' : ''}.md) · [${ko ? 'English' : '한국어'}](${other})`, '', w.legend, '']
  out.push(`| ${w.cols[0]} | ${cards.map((c) => title(c, ko)).join(' | ')} | ${w.cols[1]} |`)
  out.push(`| --- | ${cards.map(() => ':-:').join(' | ')} | --- |`)
  for (const r of list) {
    const terms = licence(r.licenseName ?? r.license) + (r.commercial ? '' : ko ? ' (상업적으로 쓸 수 없어요)' : ' (not for commercial use)')
    const about = `${first(ko ? r.summaryKo : r.summary)}${r.shipped ? ` ${w.shipped}` : ''}`
    out.push(`| [${esc(r.name)}](../models/${r.id}/README.md)<br><sub>${about}</sub> | ${cards.map((c) => sign(r, c)).join(' | ')} | ${terms} |`)
  }
  out.push('')
  return out.join('\n')
}

function run(t) {
  const time = t.seconds ? `, ${t.seconds} s` : ''
  const driver = t.driver ? `, driver ${t.driver}` : ''
  return `${esc(t.work)}${time} (${t.date}, ${esc(t.card)}, ${SYSTEMS[t.system]}${driver}).${t.note ? ` ${esc(t.note)}` : ''}`
}

function stateRow(r, key, b) {
  const [system, card] = key.includes('-') ? key.split('-') : ['', key]
  const pc = `${title(card)}${BY[card] ? ` (${BY[card]})` : ''}${system ? ` on ${SYSTEMS[system]}` : ''}`
  if (b.state === 'does-not-run') {
    const instead = ['rocm', 'xpu'].includes(card) && runs(r, 'cpu')
    return `| ${pc} | ${instead ? 'Without the card' : 'Not with this connection'} | ${esc(b.why)} |`
  }
  const row = (name, v, tried) => {
    const more = [...(v.tried ?? []).map(run), (v.limits ?? b.limits) && esc(v.limits ?? b.limits)].filter(Boolean)
    const memory = `${v.vramGb ?? r.vramGb} GB of ${card === 'cuda' ? 'graphics ' : ''}memory.${b.versions ? ` ${size(v.diskGb)} to download.` : ''}`
    return `| ${name} | ${tried ? 'Tried' : 'Not tried yet'} | ${[...more, memory].join('<br>')} |`
  }
  if (b.versions) return b.versions.map((v) => row(`${pc}, ${esc(v.id)}`, v, v.tried?.length)).join('\n')
  return row(pc, b, b.state === 'tried')
}

function partsTable(r) {
  const rows = Object.entries(r.parts).flatMap(([name, p]) => p.variants.map((v) => `| ${name} | ${v.id} | ${v.vramGb} GB | ${v.diskGb} GB |`))
  return ['It has several parts, and OVS takes the largest size of each that your card holds. You or your agent can choose others.', '', '| Part | Size | Graphics memory | Download |', '| --- | --- | --- | --- |', ...rows, '']
}

function page(r) {
  const id = idInOvs(r)
  const untried = Object.values(r.builds).some((b) => b.state === 'not-tried')
  const files = (list) => list.map((f) => `- [${f.repo}](https://huggingface.co/${f.repo}/tree/${f.revision}) at \`${f.revision.slice(0, 12)}\`: ${f.allow.join(', ')}`)
  const special = Object.entries(r.builds).filter(([, b]) => b.files)
  const sizes = Object.entries(r.builds).filter(([, b]) => b.versions)
  return [
    MADE,
    `# ${esc(r.name)}`,
    '',
    esc(r.summary),
    '',
    `**Licence of the model:** ${licence(r.license)}${r.commercial ? '' : ', not for commercial use'} · **Download:** about ${size(r.diskGb)}`,
    '',
    '## Use it',
    '',
    `${r.shipped ? 'OVS has the adapter already; the model is downloaded when you install it. In Open VFX Studio, open the model library and press **Install**.' : 'In Open VFX Studio, open the model library, pick it and press **Install**.'} Or give your agent this sentence:`,
    '',
    `> In Open VFX Studio, install the model ${esc(r.name)} (\`${id}\`) from the model library, then ${use(r).ask}.`,
    '',
    '## On your PC',
    '',
    '| Graphics card | State | |',
    '| --- | --- | --- |',
    ...Object.keys(CARDS).flatMap((card) => buildsOf(r, card)).map(([k, b]) => stateRow(r, k, b)),
    '',
    ...(sizes.length ? ['It comes in several versions, the best first. OVS takes the first one your card holds; you or your agent can choose another.', ''] : []),
    ...(untried ? ['*Not tried yet*: it is made for that card, and nobody has written down a run there. OVS offers to test it after the install, and your agent can mend one that fails. Removing a model takes its files with it.', ''] : []),
    ...(r.parts ? partsTable(r) : []),
    '## Good to know',
    '',
    esc(r.guide),
    '',
    ...(r.news?.length ? ['## What changed', '', ...r.news.map((n) => `- ${n.date}: ${esc(n.text)}`), ''] : []),
    '## What is downloaded',
    '',
    ...files(r.files ?? []),
    ...Object.entries(r.parts ?? {}).flatMap(([name, p]) => [`- For the part ${name}, one of:`, ...files(p.variants.map((v) => v.files)).map((l) => `  ${l}`)]),
    ...sizes.flatMap(([k, b]) => b.versions.flatMap((v) => [`- For ${title(k.split('-').pop())}, ${esc(v.id)}:`, ...files(v.files).map((l) => `  ${l}`)])),
    ...(r.releases ?? []).map((f) => {
      const [, at, tag, name] = f.url.match(/^https:\/\/github\.com\/([^/]+\/[^/]+)\/releases\/download\/([^/]+)\/(.+)$/)
      return `- [${at}](https://github.com/${at}/releases/tag/${tag}), its makers' release ${tag}: ${name}`
    }),
    ...special.flatMap(([k, b]) => [`- For ${title(k.split('-').pop())} instead:`, ...files(b.files).map((l) => `  ${l}`)]),
    '',
    `Each file's SHA-256 is in [recipe.json](recipe.json). Needs Open VFX Studio ${r.needsOvs} or newer.`,
    '',
  ].join('\n')
}

/** Every page by its path: the front page and one a job, both in two languages, and one a model. */
export function pages(all, gone) {
  const out = { 'README.md': front(all, gone, 'en'), 'README.ko.md': front(all, gone, 'ko') }
  for (const [job, list] of jobs(all)) for (const lang of ['en', 'ko']) out[pageOf(job, lang)] = jobPage(job, list, lang)
  for (const r of all) out[`models/${r.id}/README.md`] = page(r)
  return out
}

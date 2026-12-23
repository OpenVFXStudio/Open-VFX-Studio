// The decisions behind notifications (spec: closing and notifications): the settings and the mute, what a job counts as,
// whether one may be shown now, its words, and the taskbar's progress. Pure (no electron import). notifier.ts follows
// the work, alerts.ts puts it on the screen.
import { formatsOf } from '../../studio/src/i18n/intl.js'
import { wordsBy, type Lang } from './words/index.js'

/** The page asks for the settings as it loads (NotifyState), changes them, and is told when they change. */
export const NOTIFY_GET_CHANNEL = 'ovs:notify-get'
export const NOTIFY_SET_CHANNEL = 'ovs:notify-set'
export const NOTIFY_STATE_CHANNEL = 'ovs:notify-state'
export const NOTIFY_MUTE_CHANNEL = 'ovs:notify-mute'
export const NOTIFY_TEST_CHANNEL = 'ovs:notify-test'
/** Opens Windows' own notification settings. */
export const NOTIFY_WINDOWS_CHANNEL = 'ovs:notify-windows'
/** main → the page: a notification was clicked (NoteOpen). */
export const NOTIFY_OPEN_CHANNEL = 'ovs:notify-open'
/** Where the shell keeps them, beside the studio's small settings (uiPrefs.ts). */
export const NOTIFY_KEY = 'ovs.notifications'

export type Kind = 'renders' | 'made' | 'installs' | 'agent'
/** Muted from a moment to another (epoch ms); `until` null: until it is turned on again. */
export type Mute = { from: number; until: number | null }
export type NotifySettings = { on: boolean; sound: boolean; mute: Mute | null } & Record<Kind, boolean>
export type MuteFor = 'hour' | 'morning' | 'always' | 'off'
const SWITCHES = ['on', 'sound', 'renders', 'made', 'installs', 'agent'] as const
export const ALWAYS_ON: NotifySettings = { on: true, sound: true, renders: true, made: true, installs: true, agent: true, mute: null }

/** The page's view: the settings, whether it is muted now, and why Windows would show none (`off`: its own switch;
 *  `dev`: a run from the source tree has no name of its own in Windows). */
export type NotifyState = { settings: NotifySettings; muted: boolean; windows: 'on' | 'off' | 'dev' }

const isMute = (v: unknown): v is Mute => {
  const m = v as Mute | null
  return !!m && Number.isFinite(m.from) && (m.until === null || Number.isFinite(m.until))
}

export function parseNotify(text: string | null | undefined): NotifySettings {
  try {
    return withNotify(ALWAYS_ON, { ...(JSON.parse(text ?? '') as object) }, true)
  } catch {
    return ALWAYS_ON
  }
}
/** The settings with the page's changes; anything that is not a switch is left out (the mute has its own way in). */
export function withNotify(s: NotifySettings, change: unknown, mute = false): NotifySettings {
  const c = (change ?? {}) as Record<string, unknown>
  const out = { ...s }
  for (const k of SWITCHES) if (typeof c[k] === 'boolean') out[k] = c[k]
  if (mute && isMute(c.mute)) out.mute = c.mute
  return out
}

const HOUR = 3_600_000
const MORNING = 8
/** Before this hour it is still last night: "tomorrow morning" is this one. */
const NIGHT_ENDS = 5
/** The clock may be put right by this much under a mute. */
const CLOCK_SLACK = 60_000

export function muteOf(what: MuteFor, now: Date): Mute | null {
  const from = now.getTime()
  if (what === 'off') return null
  if (what === 'always') return { from, until: null }
  if (what === 'hour') return { from, until: from + HOUR }
  const d = new Date(now)
  if (d.getHours() >= NIGHT_ENDS) d.setDate(d.getDate() + 1)
  d.setHours(MORNING, 0, 0, 0)
  return { from, until: d.getTime() }
}
/** A mute with an end is over at its end, and before its beginning: a clock set back must not make an hour a day. */
export function muted(m: Mute | null, now: number): boolean {
  if (!m) return false
  return m.until === null || (now >= m.from - CLOCK_SLACK && now < m.until)
}

export const allowed = (s: NotifySettings, kind: Kind, now: number, inFront: boolean): boolean => !inFront && s.on && s[kind] && !muted(s.mute, now)

/** The parts of the core's Job this reads. */
export type Job = {
  id: string
  kind: string
  label: string
  subject?: string | null
  state: 'queued' | 'running' | 'done' | 'failed' | 'cancelled'
  progress: number
  error?: string | null
  result?: unknown
  /** Milliseconds, as the core sends them (crates/ovs-core/src/jobs.rs). */
  createdAt?: number
  startedAt?: number | null
  endedAt?: number | null
}

const GROUPS: Record<string, Kind | 'chain'> = {
  render: 'renders',
  generate: 'made',
  pipeline: 'made',
  'vfx-mask': 'made',
  'vfx-remove': 'made',
  'vfx-upscale': 'made',
  'control-make': 'made',
  'control-reference': 'made',
  steady: 'made',
  follow: 'made',
  'clean-sound': 'made',
  smooth: 'made',
  'smooth-own': 'made',
  chain: 'chain',
  'install-model': 'installs',
  'install-addon': 'installs',
  'install-scene-package': 'installs',
  'agent-model': 'installs',
}
/** What a job counts as; null for the previews' own small work and what nobody waits for. A chain is its steps. */
export const groupOf = (kind: string): Kind | 'chain' | null => (Object.hasOwn(GROUPS, kind) ? GROUPS[kind]! : null)

/** The model of a generation, from "<model>: <prompt>" (models/routes.rs). Its subject is the prompt: that is never
 *  shown outside OVS, and neither are a pipeline's and a chain's own names. */
export function modelOf(j: Job): string | null {
  const tail = `: ${j.subject ?? ''}`
  return j.kind === 'generate' && j.subject && j.label.endsWith(tail) ? j.label.slice(0, -tail.length) || null : null
}

export type Note =
  | { what: 'renderDone'; name: string; seconds: number | null; tookMs: number; file: string | null }
  | { what: 'renderFailed'; name: string; error: string }
  | { what: 'installDone'; name: string; tookMs: number }
  | { what: 'installFailed'; name: string; error: string }
  | { what: 'made'; made: number; failed: number; models: string[] }
  | { what: 'agentDone'; name: string; made: number; failed: number }
  | { what: 'agentFailed'; name: string }
  | { what: 'agentAsks'; name: string | null }
  | { what: 'test' }

/** Where a click goes in OVS. */
export type NoteOpen = { to: 'jobs' | 'media' | 'library' | 'agent'; name?: string }
export function openOf(n: Note): NoteOpen | null {
  switch (n.what) {
    case 'renderDone':
    case 'renderFailed':
      return { to: 'jobs' }
    case 'made':
      return { to: n.made > 0 ? 'media' : 'jobs' }
    case 'installDone':
      return { to: 'library', name: n.name }
    case 'installFailed':
      return { to: 'jobs' }
    case 'test':
      return null
    default:
      return { to: 'agent' }
  }
}

const clock = (sec: number): string => {
  const s = Math.max(0, Math.round(sec))
  const two = (n: number) => String(n).padStart(2, '0')
  return s >= 3600 ? `${Math.floor(s / 3600)}:${two(Math.floor(s / 60) % 60)}:${two(s % 60)}` : `${Math.floor(s / 60)}:${two(s % 60)}`
}

const EN = {
  took: (ms: number): string => {
    const s = Math.round(ms / 1000)
    if (s < 90) return `${s} s`
    const min = Math.round(s / 60)
    return min < 60 ? `${min} min` : `${Math.floor(min / 60)} h${min % 60 ? ` ${min % 60} min` : ''}`
  },
  renderDone: 'Export done',
  renderDoneBody: (length: string | null, took: string) => (length ? `${length} long · took ${took}` : `Took ${took}`),
  renderFailed: 'Export failed',
  installDone: 'Installed',
  installDoneBody: (took: string) => `Ready to use · took ${took}`,
  installFailed: 'Not installed',
  counts: (made: number, failed: number) => [made ? `${made} made` : '', failed ? `${failed} failed` : ''].filter(Boolean).join(', '),
  andMore: (names: string, n: number) => `${names} and ${n} more`,
  agentDone: 'The agent finished',
  agentFailed: 'The agent stopped with an error',
  agentAsks: 'The agent waits for your answer',
  answer: 'Answer it in OVS.',
  test: 'Notifications work',
  testBody: 'OVS tells you here when work is done.',
  disk: 'The disk is full.',
  memory: 'The graphics card ran out of memory.',
  network: 'The internet connection failed.',
  why: 'Open OVS to see why.',
  showInFolder: 'Open folder',
}
const KO: typeof EN = {
  took: (ms) => {
    const s = Math.round(ms / 1000)
    if (s < 90) return `${s}초`
    const min = Math.round(s / 60)
    return min < 60 ? `${min}분` : `${Math.floor(min / 60)}시간${min % 60 ? ` ${min % 60}분` : ''}`
  },
  renderDone: '내보내기 완료',
  renderDoneBody: (length, took) => (length ? `길이 ${length} · ${took} 걸렸어요` : `${took} 걸렸어요`),
  renderFailed: '내보내기 실패',
  installDone: '설치 완료',
  installDoneBody: (took) => `이제 쓸 수 있어요 · ${took} 걸렸어요`,
  installFailed: '설치 실패',
  counts: (made, failed) => [made ? `${made}개 완료` : '', failed ? `${failed}개 실패` : ''].filter(Boolean).join(', '),
  andMore: (names, n) => `${names} 외 ${n}개`,
  agentDone: '에이전트가 작업을 마쳤어요',
  agentFailed: '에이전트가 오류로 멈췄어요',
  agentAsks: '에이전트가 답을 기다려요',
  answer: 'OVS에서 답해 주세요.',
  test: '알림이 잘 와요',
  testBody: '작업이 끝나면 여기로 알려 드려요.',
  disk: '디스크가 가득 찼어요.',
  memory: '그래픽 카드 메모리가 부족해요.',
  network: '인터넷 연결에 실패했어요.',
  why: '이유는 OVS에서 볼 수 있어요.',
  showInFolder: '폴더 열기',
}
export type NoteWords = typeof EN
export const noteWords = wordsBy('notes', EN, KO)
export const showInFolder = (lang: Lang): string => noteWords(lang).showInFolder

/** Why, only where it can be said plainly: the error's own text may hold a path or a prompt. */
function reason(error: string, w: typeof EN): string {
  if (/os error 112|no space left|not enough space|disk is full/i.test(error)) return w.disk
  if (/out of memory|not enough (gpu |video )?memory/i.test(error)) return w.memory
  if (/error sending request|dns error|connection (refused|reset|closed)|network is unreachable/i.test(error)) return w.network
  return w.why
}

/** The words. The names come first in the body, on their own line: Windows cuts a long title, and wraps the body. */
export function noteText(n: Note | Omit<Extract<Note, { what: 'renderDone' }>, 'file'>, lang: Lang): { title: string; body: string } {
  const w = noteWords(lang)
  switch (n.what) {
    case 'renderDone':
      return { title: w.renderDone, body: `${n.name}\n${w.renderDoneBody(n.seconds ? clock(n.seconds) : null, w.took(n.tookMs))}` }
    case 'renderFailed':
      return { title: w.renderFailed, body: `${n.name}\n${reason(n.error, w)}` }
    case 'installDone':
      return { title: w.installDone, body: `${n.name}\n${w.installDoneBody(w.took(n.tookMs))}` }
    case 'installFailed':
      return { title: w.installFailed, body: `${n.name}\n${reason(n.error, w)}` }
    case 'made': {
      const names = formatsOf(lang).list(n.models.slice(0, 2))
      return { title: w.counts(n.made, n.failed), body: n.models.length > 2 ? w.andMore(names, n.models.length - 2) : names }
    }
    case 'agentDone': {
      const counts = w.counts(n.made, n.failed)
      return { title: w.agentDone, body: counts ? `${n.name}\n${counts}` : n.name }
    }
    case 'agentFailed':
      return { title: w.agentFailed, body: n.name }
    case 'agentAsks':
      return { title: w.agentAsks, body: n.name ? `${n.name}\n${w.answer}` : w.answer }
    case 'test':
      return { title: w.test, body: w.testBody }
  }
}

export type Taskbar = { value: number; mode: 'none' | 'normal' | 'indeterminate' | 'error' }
/** The taskbar button: the render that runs, else the first other work that does; red after a failure (`failed`) until
 *  the user looks or new work runs. */
export function taskbar(jobs: Job[], failed: boolean): Taskbar {
  const running = jobs.filter((j) => j.state === 'running' && groupOf(j.kind) !== null)
  const j = running.find((j) => j.kind === 'render') ?? running[0]
  if (j) return j.progress > 0 ? { value: Math.min(1, j.progress), mode: 'normal' } : { value: 2, mode: 'indeterminate' }
  return failed ? { value: 1, mode: 'error' } : { value: -1, mode: 'none' }
}

/** Whether Windows shows no notifications of OVS: `reg query` of its own switch and of the one for this app. Neither
 *  is there until it was used once: on. */
export const windowsOff = (all: string, app: string): boolean => [all, app].some((t) => /REG_DWORD\s+0x0\b/i.test(t))

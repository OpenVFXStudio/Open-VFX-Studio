// Recording from the studio (spec: Open-VFX-Studio-dev specs/2026-12-09-recording-design.md). The desktop shell's recorder
// window captures; the studio offers Record (File › Record…, Ctrl+Shift+R, the Media tab) only when that window's
// recorder is connected, and starts it through the shell's bridge so the user's own Record does not ask. An agent's
// ask is answered through the same bridge.
import { useStudio, HUMAN } from './store'
import { plainRefusal, Said } from './errors'
import { studioRecorder, type CoreReply } from './desktop'
import { readKept, writeKept } from './kept'
import { t } from './i18n'
import type { Phase, RecordingView } from './recorder/bridge'
import { timer } from './recorder/RecorderBar'

/** What the Record dialog last started with. `screen`: a source id, `primary` or `none`; webcam and mic: a device id
 *  (`default` included) or null for none. */
export type RecordChoices = {
  screen: string
  systemSound: boolean
  webcam: string | null
  mic: string | null
  timeline: boolean
  /** What the chosen camera and mic are called, to name one that is not plugged in the next time. */
  names?: { webcam?: string; mic?: string }
}

export const RECORD_CHOICES_KEY = 'ovs.recordChoices'
export const DEFAULT_CHOICES: RecordChoices = { screen: 'primary', systemSound: false, webcam: null, mic: null, timeline: true }

/** Opens the Record dialog (MenuBar holds it) from anywhere. */
export const SHOW_RECORD = 'ovs:show-record'
export const openRecord = (): void => {
  window.dispatchEvent(new Event(SHOW_RECORD))
}

/** In the desktop app, with its recorder connected. */
export const canRecord = (): boolean => studioRecorder() !== null && useStudio.getState().recorderAvailable

/** `canRecord()` as a hook (re-renders when the recorder connects or goes). */
export function useCanRecord(): boolean {
  const available = useStudio((s) => s.recorderAvailable)
  return available && studioRecorder() !== null
}

/** A phase that holds the one recording OVS can make at a time. */
export const isBusy = (p: Phase | undefined): boolean => p === 'asking' || p === 'countdown' || p === 'recording' || p === 'paused' || p === 'saving'

/** `03:12`, or `1:02:03` past an hour (the recording bar's timer). */
export const formatElapsed = (ms: number): string => timer(ms)

/** Recorded time (pauses excluded) at `now` (epoch ms), from the core's view. */
export const elapsedAt = (v: RecordingView, now: number): number => Math.max(0, v.elapsedMs + (v.phase === 'recording' ? Math.max(0, now - v.at) : 0))

const str = (v: unknown): v is string => typeof v === 'string' && v.length > 0 && v.length <= 512

/** The kept choices; anything unreadable is the default. */
export function loadChoices(): RecordChoices {
  try {
    const o = JSON.parse(readKept(RECORD_CHOICES_KEY) || 'null') as Partial<Record<keyof RecordChoices, unknown>> | null
    if (!o || typeof o !== 'object') return { ...DEFAULT_CHOICES }
    const names = (o.names ?? {}) as { webcam?: unknown; mic?: unknown }
    const named = { ...(str(names.webcam) ? { webcam: names.webcam } : {}), ...(str(names.mic) ? { mic: names.mic } : {}) }
    return {
      screen: str(o.screen) ? o.screen : DEFAULT_CHOICES.screen,
      systemSound: o.systemSound === true,
      webcam: str(o.webcam) ? o.webcam : null,
      mic: str(o.mic) ? o.mic : null,
      timeline: o.timeline !== false,
      ...(Object.keys(named).length ? { names: named } : {}),
    }
  } catch {
    return { ...DEFAULT_CHOICES }
  }
}

export function keepChoices(c: RecordChoices): void {
  writeKept(RECORD_CHOICES_KEY, JSON.stringify(c))
}

/** Nothing would be recorded. */
export const nothingChosen = (c: RecordChoices): boolean => c.screen === 'none' && !c.systemSound && !c.webcam && !c.mic

/** A refusal in the user's language: the recording bar's words where it has them. */
function refusal(code: string, message: string): Error {
  const r = t().recording
  const words: Record<string, string> = { RecordingBusy: r.busy, NoProject: r.noProject, NothingToRecord: r.nothingToRecord }
  return new Said(words[code] ?? plainRefusal({ code, message }, t()))
}

function failed(reply: CoreReply): Error {
  const b = reply.body as { error?: unknown; message?: unknown } | null
  return refusal(typeof b?.error === 'string' ? b.error : '', typeof b?.message === 'string' ? b.message : `OVS answered ${reply.status}.`)
}

/** A bridge call: the shell's refusal ({code, message}) or the core's, as an Error with words to show. */
async function call(f: () => Promise<CoreReply>): Promise<CoreReply> {
  let reply: CoreReply
  try {
    reply = await f()
  } catch (e) {
    const o = e as { code?: unknown; message?: unknown } | null
    throw refusal(typeof o?.code === 'string' ? o.code : '', typeof o?.message === 'string' ? o.message : String(e))
  }
  if (!reply.ok) throw failed(reply)
  return reply
}

/** The webcam or mic the core did not find in the recorder's list ("sources.webcam: no source 'x'…"): the studio's
 *  device ids can differ from the recorder window's (another page origin after a core restart). */
function unknownDevice(reply: CoreReply): 'webcam' | 'mic' | null {
  const message = (reply.body as { message?: unknown } | null)?.message
  const hit = typeof message === 'string' ? /^sources\.(webcam|mic): no source/.exec(message) : null
  return hit ? (hit[1] as 'webcam' | 'mic') : null
}

/** The user's own Record: the chosen sources onto the sequence open in the studio. A chosen webcam or mic the recorder
 *  does not know is tried once more as the default one (a toast says so). Resolves to the choices it started with;
 *  throws an Error to show. `voice`: the mic alone, while the timeline plays from that frame (voice/). */
export async function startRecording(c: RecordChoices, voice?: { at: number }): Promise<RecordChoices> {
  const b = studioRecorder()
  if (!b) return c // Record is only offered in the desktop app (canRecord)
  const body = (u: RecordChoices) => {
    const sources: Record<string, unknown> = { screen: u.screen, systemSound: u.systemSound }
    if (u.webcam) sources.webcam = u.webcam
    if (u.mic) sources.mic = u.mic
    const out: Record<string, unknown> = { sources, timeline: u.timeline, actor: HUMAN, ...(voice ? { voice } : {}) }
    const seq = useStudio.getState().currentSequence
    if (seq) out.sequence = seq
    return out
  }
  const send = async (u: RecordChoices) => {
    try {
      return await b.start(body(u))
    } catch (e) {
      const o = e as { code?: unknown; message?: unknown } | null
      throw refusal(typeof o?.code === 'string' ? o.code : '', typeof o?.message === 'string' ? o.message : String(e))
    }
  }
  let used = c
  let reply = await send(used)
  const gone = reply.ok ? null : unknownDevice(reply)
  if (gone && used[gone] && used[gone] !== 'default') {
    used = { ...used, [gone]: 'default' }
    reply = await send(used)
    if (reply.ok) useStudio.getState().showToast(gone === 'webcam' ? t().record.webcamFallback : t().record.micFallback)
  }
  if (!reply.ok) throw failed(reply)
  return used
}

/** The user's answer to an agent's ask. Throws an Error to show. */
export async function answerAsk(id: string, allow: boolean): Promise<void> {
  const b = studioRecorder()
  if (!b) return
  await call(() => b.answer(id, allow))
}

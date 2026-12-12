// The recorder smoke (OVS_RECORDER_SMOKE=1, run by smoke-recorder.mjs: once with Chromium's fake devices, once with
// the real screen and computer sound): main creates a project, waits for the recorder, starts the sources the way the
// studio does (the recorder's key: no ask), records 2 s, pauses 1 s, records 2 s, stops, waits for the save and checks
// what came out. No electron import: main passes the core calls and the recorder in, and the verdict is pure (tested).
import type { CoreReply } from './recorderLink.js'

export type SmokeKind = 'screen' | 'systemSound' | 'webcam' | 'mic'
const KINDS: readonly SmokeKind[] = ['screen', 'systemSound', 'webcam', 'mic']
const LABEL: Record<SmokeKind, string> = { screen: 'screen', systemSound: 'sound', webcam: 'webcam', mic: 'mic' }

/** Each source must last this long (s), give or take TOLERANCE_S, and differ from the others by at most MAX_SPREAD frames. */
export const EXPECTED_S = 4
export const TOLERANCE_S = 0.3
export const MAX_SPREAD_FRAMES = 2
/**
 * The real pass's spread: its clips start together (an on-screen clock read from the screen file lined up with the
 * start tick), but the files' ends differ by up to 3 frames: computer sound comes in 60 ms Opus packets (~2 frames)
 * and a 2560×1440 hardware H.264 encode can hold a frame in flight at stop.
 */
export const REAL_MAX_SPREAD_FRAMES = 3

/** What the smoke read once the recording was done. */
export type SmokeFacts = {
  /** The sources asked for (computer sound is left out when this machine cannot record it). */
  planned: SmokeKind[]
  /** The done view's `result` (save.rs). */
  result: { assets?: { source: string; asset: string }[]; tracks?: { source: string; track: string }[]; clips?: { source: string; clip: string }[]; skipped?: string[] }
  /** GET /api/project's `project`: fps and the assets by id. */
  project: { fps: number; assets: Record<string, { id: string; durationFrames: number }> }
  /** GET /api/sequence/<id>. */
  sequence: { tracks: { id: string; items: { id: string; start: number }[] }[] }
  contentProtected: boolean
  /** The pass's name in the line (`real`: the pass without fake devices). */
  pass?: string
  /** What the line says for a source not planned (default `unavailable`). */
  absent?: Partial<Record<SmokeKind, string>>
  /** The widest spread allowed (default MAX_SPREAD_FRAMES). */
  maxSpreadFrames?: number
}

export type SmokeVerdict = {
  ok: boolean
  line: string
  problems: string[]
  /** Seconds per source found. */
  durations: Partial<Record<SmokeKind, number>>
  /** Each clip's start on the timeline, in frames after the earliest one. */
  starts: Partial<Record<SmokeKind, number>>
}

export function smokeVerdict(f: SmokeFacts): SmokeVerdict {
  const problems: string[] = []
  const fps = f.project.fps
  const durations: Partial<Record<SmokeKind, number>> = {}
  const frames: Partial<Record<SmokeKind, number>> = {}
  const rawStarts: Partial<Record<SmokeKind, number>> = {}
  for (const k of f.planned) {
    const a = f.result.assets?.find((x) => x.source === k)
    const asset = a ? f.project.assets[a.asset] : undefined
    if (!asset) {
      problems.push(`${LABEL[k]} has no asset${f.result.skipped?.includes(k) ? ' (skipped by the save)' : ''}`)
      continue
    }
    frames[k] = asset.durationFrames
    durations[k] = asset.durationFrames / fps
    const s = durations[k]!
    if (Math.abs(s - EXPECTED_S) > TOLERANCE_S) problems.push(`${LABEL[k]} is ${s.toFixed(2)} s, not ${EXPECTED_S} ± ${TOLERANCE_S} s`)
    // Its clip, alone on its own track (the track the result names for it).
    const clip = f.result.clips?.find((x) => x.source === k)?.clip
    const track = f.result.tracks?.find((x) => x.source === k)?.track
    const holder = f.sequence.tracks.find((t) => t.items.some((i) => i.id === clip))
    if (!clip || !holder) problems.push(`${LABEL[k]} has no clip on the timeline`)
    else {
      if (holder.id !== track || holder.items.length !== 1) problems.push(`${LABEL[k]}'s clip is not on its own track`)
      rawStarts[k] = holder.items.find((i) => i.id === clip)!.start
    }
  }
  const found = Object.values(frames)
  if (found.length > 1) {
    const spread = Math.max(...found) - Math.min(...found)
    const most = f.maxSpreadFrames ?? MAX_SPREAD_FRAMES
    if (spread > most) problems.push(`the sources differ by ${spread} frames (at most ${most})`)
  }
  const tracksUsed = new Set(f.planned.map((k) => f.result.tracks?.find((x) => x.source === k)?.track).filter(Boolean))
  if (tracksUsed.size !== Object.keys(rawStarts).length && !problems.some((p) => p.includes('own track'))) problems.push('two sources share a track (every clip goes on its own track)')
  if (!f.contentProtected) problems.push('the recorder window was not content-protected')
  const first = Math.min(...Object.values(rawStarts))
  const starts: Partial<Record<SmokeKind, number>> = {}
  for (const [k, s] of Object.entries(rawStarts) as [SmokeKind, number][]) starts[k] = s - first
  const ok = problems.length === 0
  const shown = KINDS.map((k) => `${LABEL[k]}=${!f.planned.includes(k) ? (f.absent?.[k] ?? 'unavailable') : durations[k] === undefined ? 'missing' : durations[k]!.toFixed(2)}`)
  return { ok, line: `OVS_RECORDER_SMOKE ${f.pass ? `${f.pass} ` : ''}${ok ? 'ok' : 'FAILED'} ${shown.join(' ')}`, problems, durations, starts }
}

/** What the driver needs from main. */
export type SmokeDeps = {
  /** A core GET, as JSON (throws on an error answer). */
  get(p: string): Promise<unknown>
  /** A core POST, as JSON (throws on an error answer). */
  post(p: string, body: unknown): Promise<unknown>
  /** `keyed`: a POST with the recorder's key (the bar's Resume: only the recorder may resume). */
  recorder: { ready(): boolean; start(body: unknown): Promise<CoreReply>; keyed(p: string, body: unknown): Promise<CoreReply>; contentProtected(): boolean }
  sleep(ms: number): Promise<void>
  log(line: string): void
}

type View = { id: string; phase: string; elapsedMs: number; error?: { code?: string; message?: string } | null; result?: SmokeFacts['result'] | null }

/** Records once with these sources; the done or failed view. */
async function recordOnce(d: SmokeDeps, sources: Record<string, unknown>): Promise<View> {
  const body = { sources, timeline: true, actor: { kind: 'human', name: 'user' } }
  const r = await d.recorder.start(body)
  const started = (r.body as { recording?: View } | null)?.recording
  if (!r.ok || !started) throw new Error(`start refused: ${r.status} ${JSON.stringify(r.body)}`)
  const id = started.id
  const view = async () => (await d.get(`/api/recordings/${encodeURIComponent(id)}`)) as View
  const until = async (want: (v: View) => boolean, ms: number, what: string): Promise<View> => {
    const end = Date.now() + ms
    for (;;) {
      const v = await view()
      if (want(v)) return v
      if (Date.now() > end) throw new Error(`no ${what} within ${ms / 1000} s (phase ${v.phase})`)
      await d.sleep(50)
    }
  }
  // The countdown (3 s), then the devices; a failure ends it here.
  const live = await until((v) => v.phase === 'recording' || v.phase === 'failed' || v.phase === 'done', 30_000, 'recording')
  if (live.phase !== 'recording') return live
  d.log(`OVS_RECORDER_SMOKE recording ${id}`)
  const act = (what: string) => d.post(`/api/recordings/${encodeURIComponent(id)}/${what}`, {})
  await d.sleep(2000)
  await act('pause')
  await d.sleep(1000)
  // As the bar's Resume does: with the recorder's key.
  const resumed = await d.recorder.keyed(`/api/recordings/${encodeURIComponent(id)}/resume`, {})
  if (!resumed.ok) throw new Error(`POST /api/recordings/${id}/resume: ${resumed.status} ${JSON.stringify(resumed.body)}`)
  await d.sleep(2000)
  await act('stop')
  return until((v) => v.phase === 'done' || v.phase === 'failed', 90_000, 'save')
}

/**
 * The whole smoke in the open project: true when it passed. Prints `OVS_RECORDER_SMOKE …` lines. The fake pass
 * (Chromium's fake devices) records all four sources; the `real` pass (no fake devices: Chromium's fake flag also
 * replaces the screen and the computer's sound with its fakes) records the primary screen through desktopCapturer
 * and the computer's sound through Windows loopback. Without an output device to loop back, either pass says so and
 * checks the rest.
 */
export async function runRecorderSmoke(d: SmokeDeps, opts: { real?: boolean } = {}): Promise<boolean> {
  const tag = opts.real ? 'OVS_RECORDER_SMOKE real' : 'OVS_RECORDER_SMOKE'
  const end = Date.now() + 30_000
  while (!d.recorder.ready()) {
    if (Date.now() > end) {
      d.log(`${tag} FAILED the recorder did not connect within 30 s`)
      return false
    }
    await d.sleep(100)
  }
  d.log('OVS_RECORDER_SMOKE recorder ready')
  let planned: SmokeKind[] = opts.real ? ['screen', 'systemSound'] : [...KINDS]
  const absent: Partial<Record<SmokeKind, string>> = opts.real ? { webcam: 'off', mic: 'off' } : {}
  const sources = (sound: boolean) => (opts.real ? { screen: 'primary', systemSound: sound } : { screen: 'primary', systemSound: sound, webcam: 'default', mic: 'default' })
  let v = await recordOnce(d, sources(true))
  if (v.phase === 'failed' && v.error?.code === 'NoSystemSound') {
    // This machine has no output device to record the computer's sound from: say so and check the rest.
    d.log(`${tag} computer sound unavailable here (${v.error.message ?? v.error.code}); checking the other sources`)
    planned = planned.filter((k) => k !== 'systemSound')
    v = await recordOnce(d, sources(false))
  }
  if (v.phase !== 'done' || !v.result) {
    d.log(`${tag} FAILED the recording ended ${v.phase}: ${JSON.stringify(v.error ?? null)}`)
    return false
  }
  d.log(`OVS_RECORDER_SMOKE saved elapsed=${(v.elapsedMs / 1000).toFixed(2)}s result=${JSON.stringify(v.result)}`)
  const proj = (await d.get('/api/project')) as { project: SmokeFacts['project'] & { mainSequence: string } }
  const seq = (await d.get(`/api/sequence/${encodeURIComponent(proj.project.mainSequence)}`)) as SmokeFacts['sequence']
  const verdict = smokeVerdict({ planned, result: v.result, project: proj.project, sequence: seq, contentProtected: d.recorder.contentProtected(), pass: opts.real ? 'real' : undefined, absent, maxSpreadFrames: opts.real ? REAL_MAX_SPREAD_FRAMES : MAX_SPREAD_FRAMES })
  const fps = proj.project.fps
  for (const k of planned) {
    const s = verdict.durations[k]
    const at = verdict.starts[k]
    d.log(`OVS_RECORDER_SMOKE ${LABEL[k]} duration=${s === undefined ? 'missing' : `${s.toFixed(3)}s`} start=${at === undefined ? 'missing' : `+${at}f (${((at / fps) * 1000).toFixed(0)} ms)`}`)
  }
  for (const p of verdict.problems) d.log(`OVS_RECORDER_SMOKE problem: ${p}`)
  d.log(verdict.line)
  return verdict.ok
}

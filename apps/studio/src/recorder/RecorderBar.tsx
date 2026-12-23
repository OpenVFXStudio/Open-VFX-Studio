// The recording bar: the recorder window's whole page (`?view=recorder`). Asking (an agent wants to record: who, what,
// the note, time left, Allow / Don't allow), the 3-2-1 countdown, recording (red dot, timer, mic level, Pause/Resume,
// Stop, who started it), saving, and failed (the message, Close). Dark in both themes: it floats over whatever is
// being recorded, like the comment box over the picture (DESIGN.md §1, §8). The shell keeps it out of the recording.
import { useEffect, useMemo, useReducer, useSyncExternalStore } from 'react'
import { useT, type Messages } from '../i18n'
import { formats } from '../i18n/format'
import { plainRefusal } from '../errors'
import { actorName } from '../panels/HistoryPanel'
import type { RecordingView, SourceKind } from './bridge'
import { ASK_TIMEOUT_MS, type BarError, type RecorderClient } from './client'
import { Sweep } from '../ui/Skeleton'

export type BarClient = Pick<RecorderClient, 'getState' | 'subscribe' | 'allow' | 'dontAllow' | 'pause' | 'resume' | 'stop' | 'close' | 'micLevel' | 'elapsedMs'>

const two = (n: number) => String(n).padStart(2, '0')

/** The bar's timer: `03:12`, or `1:02:03` past an hour. */
export function timer(ms: number): string {
  const s = Math.floor(Math.max(0, ms) / 1000)
  const h = Math.floor(s / 3600)
  return h > 0 ? `${h}:${two(Math.floor(s / 60) % 60)}:${two(s % 60)}` : `${two(Math.floor(s / 60))}:${two(s % 60)}`
}

/** Time left to answer: `1:45`. */
const left = (ms: number): string => {
  const s = Math.ceil(Math.max(0, ms) / 1000)
  return `${Math.floor(s / 60)}:${two(s % 60)}`
}

/** What will be recorded, in words: the screen or window by name, computer sound, the webcam's and mic's names. */
export function what(v: RecordingView, r: Messages['recording']): string[] {
  const out: string[] = []
  const s = v.sources
  if (s.screen) out.push(r.named(s.screen.id.startsWith('window:') ? r.window : r.screen, s.screen.name))
  if (s.systemSound) out.push(r.computerSound)
  if (s.webcam) out.push(r.named(r.webcam, s.webcam.name))
  if (s.mic) out.push(r.named(r.mic, s.mic.name))
  return out
}

const kindWord = (k: SourceKind, r: Messages['recording']): string =>
  k === 'screen' ? r.screen : k === 'systemSound' ? r.computerSound : k === 'webcam' ? r.webcam : r.mic

/** A failure in the user's language (DESIGN.md §7). */
export function failText(e: BarError, m: Messages): string {
  const r = m.recording
  const device = e.device ?? 'camera'
  switch (e.code) {
    case 'NoPermission':
      return device === 'screen' ? r.noScreenPermission : r.noPermission(device)
    case 'NoDevice':
      return r.noDevice(device)
    case 'DeviceBusy':
      return r.deviceBusy(device)
    case 'NoSystemSound':
      return r.noSystemSound
    case 'NoCodec':
      return r.noCodec
    case 'CoreRestarted':
      return r.coreRestarted
    case 'RecordingEnded':
      return r.recordingEnded
    case 'NoScreen':
    case 'NoSource':
      return r.noScreen
    case 'ScreenBusy':
      return r.screenBusy
    case 'NothingToRecord':
      return r.nothingToRecord
    case 'Busy':
      return r.busy
    case 'NoProject':
      return r.noProject
    case 'RecorderLost':
      return r.lost
    case 'ENOSPC':
    case 'DiskFull':
      return r.diskFull
    default:
      // A file error from the shell (EPERM, ENOENT, …).
      return /^E[A-Z]+$/.test(e.code) ? r.writeFailed : plainRefusal(e, m)
  }
}

export function RecorderBar({ client, now = Date.now }: { client: BarClient; now?: () => number }) {
  const state = useSyncExternalStore(client.subscribe, client.getState)
  const m = useT()
  const r = m.recording
  const [, tick] = useReducer((x: number) => x + 1, 0)
  const mode = state.mode
  // Worked out once per failure (it is written to the log).
  const failed = useMemo(() => (state.mode === 'failed' ? failText(state.error, m) : null), [state, m])
  // The timer and mic level move while recording; the time left while asking.
  useEffect(() => {
    if (mode !== 'recording' && mode !== 'asking') return
    const id = setInterval(tick, mode === 'recording' ? 100 : 500)
    return () => clearInterval(id)
  }, [mode])

  if (state.mode === 'hidden') return null

  if (state.mode === 'asking') {
    const v = state.view
    return (
      <section className="rec-ask" role="region" aria-label={r.bar}>
        <h1 className="rec-ask-title">
          <span className="rec-dot rec-dot-agent" aria-hidden="true" />
          {r.asks(actorName(v.by, m))}
        </h1>
        <ul className="rec-what">
          {what(v, r).map((w) => (
            <li key={w}>{w}</li>
          ))}
        </ul>
        {v.note ? <p className="rec-note">{v.note}</p> : null}
        <div className="rec-ask-foot">
          <span className="rec-left">{r.timeLeft(left(v.askedAt + ASK_TIMEOUT_MS - now()))}</span>
          <button type="button" disabled={state.answering} onClick={() => void client.dontAllow()}>
            {r.dontAllow}
          </button>
          <button type="button" className="primary" disabled={state.answering} onClick={() => void client.allow()}>
            {r.allow}
          </button>
        </div>
      </section>
    )
  }

  if (state.mode === 'countdown')
    return (
      <section className="rec-bar" role="region" aria-label={r.bar} data-mode="countdown">
        <span className="rec-starts">{r.startsIn}</span>
        <span className="rec-count" aria-live="assertive">
          {state.n}
        </span>
        <span className="rec-actions">
          <button type="button" className="primary" onClick={() => void client.stop()}>
            {r.stop}
          </button>
        </span>
      </section>
    )

  if (state.mode === 'recording') {
    const v = state.view
    const level = client.micLevel()
    const line = state.diskFull
      ? r.diskFull
      : state.ended.length
        ? r.ended(formats().list(state.ended.map((k) => kindWord(k, r))))
        : v.by.kind === 'human' && v.by.name === 'user'
          ? r.startedByYou
          : r.startedBy(actorName(v.by, m))
    return (
      <section className="rec-bar" role="region" aria-label={r.bar} data-mode={state.paused ? 'paused' : 'recording'}>
        <span className={`rec-dot${state.paused ? ' rec-dot-paused' : ' rec-dot-live'}`} aria-hidden="true" />
        <span className="rec-main">
          <span className="rec-time">
            <span className="rec-timer">{timer(client.elapsedMs(now()))}</span>
            {state.paused ? <span className="rec-paused">{r.paused}</span> : null}
          </span>
          {line ? <span className={`rec-line${state.diskFull || state.ended.length ? ' rec-line-warn' : ''}`}>{line}</span> : null}
        </span>
        {v.sources.mic ? (
          <span className="rec-meter" role="meter" aria-label={r.micLevel} aria-valuemin={0} aria-valuemax={1} aria-valuenow={Math.round(level * 100) / 100}>
            <span style={{ width: `${Math.round(level * 100)}%` }} />
          </span>
        ) : null}
        <span className="rec-actions">
          {state.paused ? (
            <button type="button" onClick={() => void client.resume()}>
              {r.resume}
            </button>
          ) : (
            <button type="button" onClick={() => void client.pause()}>
              {r.pause}
            </button>
          )}
          <button type="button" className="primary" onClick={() => void client.stop()}>
            {r.stop}
          </button>
        </span>
      </section>
    )
  }

  if (state.mode === 'saving')
    return (
      <section className="rec-bar" role="region" aria-label={r.bar} data-mode="saving">
        <span className="rec-main">
          <span className="rec-saving">{r.saving}</span>
          {/* Being written to the project: the light sweeps along under the words (DESIGN.md §9; no spinner). */}
          <Sweep className="rec-sweep" />
          {state.diskFull ? <span className="rec-line rec-line-warn">{r.diskFull}</span> : null}
        </span>
      </section>
    )

  return (
    <section className="rec-bar" role="region" aria-label={r.bar} data-mode="failed">
      <span className="rec-dot rec-dot-error" aria-hidden="true" />
      <span className="rec-main">
        <span className="rec-error" role="alert">
          {failed}
        </span>
      </span>
      <span className="rec-actions">
        <button type="button" onClick={() => client.close()}>
          {r.close}
        </button>
      </span>
    </section>
  )
}

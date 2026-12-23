// The Record dialog (File › Record…, Ctrl+Shift+R, the Media tab's Record): what to record and where it goes, then Start
// recording. The desktop shell's recorder window does the capture and shows the recording bar; this dialog only picks:
// screens and windows as thumbnails, Computer sound, a webcam (live preview) and a mic (live level), Put on the
// timeline. The last choices are kept. Previews stop when the dialog closes. Without a project it asks for one first.
import { useEffect, useRef, useState } from 'react'
import { useFocusBack } from '../ui/Leave'
import { Video } from '../ui/Video'
import { plainError } from '../errors'
import { startAction } from '../actions'
import { studioRecorder, type CaptureSource } from '../desktop'
import { t as words, useT, type Messages } from '../i18n'
import { keepChoices, loadChoices, nothingChosen, startRecording, type RecordChoices } from '../recording'
import { analyserMeter, RAW } from '../recorder/capture'
import { deviceList, type MediaDevice } from '../recorder/client'
import { useStudio } from '../store'
import { Reason } from '../ui/Reason'
import { Skeleton } from '../ui/Skeleton'
import { Backdrop } from '../ui/Backdrop'

type Device = { id: string; name: string }

export const media = (): MediaDevices | undefined => (typeof navigator === 'undefined' ? undefined : navigator.mediaDevices)

/** A refused camera or mic, in words. */
function deviceTrouble(e: unknown, device: 'camera' | 'mic', r: Messages['recording']): string {
  const name = (e as { name?: unknown } | null)?.name
  if (name === 'NotAllowedError' || name === 'SecurityError') return r.noPermission(device)
  if (name === 'NotFoundError' || name === 'OverconstrainedError') return r.noDevice(device)
  return r.deviceBusy(device)
}

/** The chosen device's live stream while the dialog is open (stopped when it closes or the choice changes). `raw`: the mic
 *  as a voice is recorded, without Chromium's processing. */
export function useDevicePreview(kind: 'video' | 'audio', id: string | null, r: Messages['recording'], raw = false): { stream: MediaStream | null; trouble: string | null } {
  const [state, setState] = useState<{ stream: MediaStream | null; trouble: string | null }>({ stream: null, trouble: null })
  useEffect(() => {
    setState({ stream: null, trouble: null })
    const md = media()
    if (!id || !md?.getUserMedia) return
    let live = true
    let stream: MediaStream | null = null
    // The mic as it will be recorded: with Chromium's processing (capture.ts), or without.
    md.getUserMedia({ [kind]: { deviceId: { exact: id }, ...(raw ? RAW : {}) } })
      .then((s) => {
        if (!live) return s.getTracks().forEach((t) => t.stop())
        stream = s
        setState({ stream: s, trouble: null })
      })
      .catch((e: unknown) => {
        if (live) setState({ stream: null, trouble: deviceTrouble(e, kind === 'video' ? 'camera' : 'mic', r) })
      })
    return () => {
      live = false
      stream?.getTracks().forEach((t) => t.stop())
    }
  }, [kind, id, r, raw])
  return state
}

function CameraPreview({ stream }: { stream: MediaStream }) {
  const ref = useRef<HTMLVideoElement>(null)
  useEffect(() => {
    if (ref.current) ref.current.srcObject = stream
  }, [stream])
  return <Video ref={ref} className="record-camera" autoPlay muted playsInline disablePictureInPicture aria-hidden="true" />
}

export function MicLevel({ stream, label }: { stream: MediaStream; label: string }) {
  const [level, setLevel] = useState(0)
  useEffect(() => {
    if (typeof AudioContext === 'undefined') return
    let meter: ReturnType<typeof analyserMeter> | null = null
    try {
      meter = analyserMeter(stream)
    } catch {
      return
    }
    const id = setInterval(() => setLevel(meter?.level() ?? 0), 100)
    return () => {
      clearInterval(id)
      meter?.close()
    }
  }, [stream])
  return (
    <span className="record-meter" role="meter" aria-label={label} aria-valuemin={0} aria-valuemax={1} aria-valuenow={Math.round(level * 100) / 100}>
      <span style={{ width: `${Math.round(level * 100)}%` }} />
    </span>
  )
}

export function RecordDialog({ onClose }: { onClose: () => void }) {
  const m = useT()
  const r = m.record
  const rec = m.recording
  const hasProject = useStudio((s) => s.project !== null)
  const ref = useRef<HTMLDivElement>(null)
  const [choices, setChoices] = useState<RecordChoices>(loadChoices)
  const [sources, setSources] = useState<CaptureSource[] | null>(null)
  const [sourcesFailed, setSourcesFailed] = useState(false)
  const [screenRefused, setScreenRefused] = useState(false)
  const [devices, setDevices] = useState<{ cameras: Device[]; mics: Device[] } | null>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)

  useFocusBack(ref)

  // The screens and windows (the shell's list, with thumbnails), and the cameras and mics this page sees.
  useEffect(() => {
    if (!hasProject) return
    let live = true
    studioRecorder()
      ?.sources()
      .then((list) => live && setSources(list))
      .catch((e: unknown) => {
        if (!live) return
        // A Mac that keeps the screen from OVS: say where to allow it, and leave No screen to choose, for the camera or the mic alone.
        if ((e as { code?: unknown } | null)?.code !== 'NoPermission') return setSourcesFailed(true)
        setScreenRefused(true)
        setSources([])
      })
    const md = media()
    const look = () => {
      if (md?.enumerateDevices)
        md.enumerateDevices()
          .then((all) => {
            const list = all as unknown as MediaDevice[]
            if (live) setDevices({ cameras: deviceList(list, 'videoinput'), mics: deviceList(list, 'audioinput') })
          })
          .catch(() => live && setDevices({ cameras: [], mics: [] }))
      else setDevices({ cameras: [], mics: [] })
    }
    look()
    // One plugged in while the dialog is open is there at once.
    md?.addEventListener?.('devicechange', look)
    return () => {
      live = false
      md?.removeEventListener?.('devicechange', look)
    }
  }, [hasProject])

  // What is recorded: a kept screen that is gone falls back to the primary one; a kept camera or mic that is not plugged
  // in is left out, which its row says, and stays chosen for the next time.
  const firstScreen = sources?.find((s) => s.kind === 'screen') ?? sources?.[0]
  const screen = choices.screen === 'none' ? 'none' : sources?.some((s) => s.id === choices.screen) ? choices.screen : (firstScreen?.id ?? choices.screen)
  const pickDevice = (id: string | null, list: Device[] | undefined) => (id && list?.some((d) => d.id === id) ? id : null)
  const webcam = pickDevice(choices.webcam, devices?.cameras)
  const mic = pickDevice(choices.mic, devices?.mics)
  const missing = { webcam: devices !== null && choices.webcam !== webcam, mic: devices !== null && choices.mic !== mic }
  const names: NonNullable<RecordChoices['names']> = {}
  for (const [k, list] of [['webcam', devices?.cameras], ['mic', devices?.mics]] as const) {
    const name = list?.find((d) => d.id === choices[k])?.name ?? choices.names?.[k]
    if (choices[k] !== null && name) names[k] = name
  }
  const chosen: RecordChoices = { ...choices, screen, webcam, mic }
  // Until the cameras and mics are listed, a kept one is neither there nor gone.
  const finding = devices === null && (choices.webcam !== null || choices.mic !== null)

  const camera = useDevicePreview('video', webcam, rec)
  const sound = useDevicePreview('audio', mic, rec)

  const set = (p: Partial<RecordChoices>) => {
    setError(null)
    setChoices((c) => ({ ...c, ...p }))
  }

  const start = async () => {
    if (busy || finding || nothingChosen(chosen)) return
    setBusy(true)
    setError(null)
    const keep = (c: RecordChoices) => keepChoices({ ...c, names, ...(missing.webcam ? { webcam: choices.webcam } : {}), ...(missing.mic ? { mic: choices.mic } : {}) })
    keep(chosen)
    try {
      keep(await startRecording(chosen))
      onClose()
    } catch (e) {
      setError(plainError(e, words()))
      setBusy(false)
    }
  }

  const askProject = (kind: 'new' | 'open') => {
    onClose()
    void startAction(kind)
  }

  return (
    <Backdrop onClose={onClose}>
      <div
        ref={ref}
        role="dialog"
        aria-modal="true"
        aria-labelledby="record-title"
        tabIndex={-1}
        className="dialog record"
        onClick={(e) => e.stopPropagation()}
        onKeyDown={(e) => {
          if (e.key !== 'Escape') return
          e.stopPropagation()
          onClose()
        }}
      >
        <h2 id="record-title">{r.title}</h2>
        {!hasProject ? (
          <>
            <p className="record-needs">{r.needsProject}</p>
            <div className="record-actions">
              <button type="button" onClick={onClose}>
                {r.cancel}
              </button>
              <button type="button" onClick={() => askProject('open')}>
                {m.welcome.openProject}
              </button>
              <button type="button" className="primary" onClick={() => askProject('new')}>
                {m.welcome.newProject}
              </button>
            </div>
          </>
        ) : (
          <>
            {/* The body scrolls; the title and the answers stay put, and so does the dialog's rim (DESIGN.md §4). */}
            <div className="dialog-body scroll-area">
              <fieldset className="record-field">
                <legend id="record-screen-label">{r.screen}</legend>
                {sourcesFailed ? <p className="settings-hint">{r.noSources}</p> : null}
                {screenRefused ? <p className="record-trouble">{rec.noScreenPermission}</p> : null}
                {!sources && !sourcesFailed ? <Skeleton kind="tile" label={r.finding} className="record-sources" /> : null}
                {sources ? (
                  <div role="radiogroup" aria-labelledby="record-screen-label" className="record-sources scroll-area">
                    {sources.map((s) => (
                      <label key={s.id} className={screen === s.id ? 'record-source checked' : 'record-source'} title={s.name}>
                        <input type="radio" name="record-screen" value={s.id} checked={screen === s.id} onChange={() => set({ screen: s.id })} />
                        {s.thumbnail ? <img src={s.thumbnail} alt="" /> : <span className="record-thumb-empty" aria-hidden="true" />}
                        <span className="record-source-name">{s.name}</span>
                      </label>
                    ))}
                    <label className={screen === 'none' ? 'record-source none checked' : 'record-source none'}>
                      <input type="radio" name="record-screen" value="none" checked={screen === 'none'} onChange={() => set({ screen: 'none' })} />
                      <span className="record-thumb-empty" aria-hidden="true" />
                      <span className="record-source-name">{r.noScreen}</span>
                    </label>
                  </div>
                ) : null}
              </fieldset>

              <label className="settings-check">
                <input type="checkbox" checked={choices.systemSound} aria-describedby="record-sound-hint" onChange={(e) => set({ systemSound: e.target.checked })} />
                <span>{rec.computerSound}</span>
              </label>
              <p id="record-sound-hint" className="settings-hint">
                {r.computerSoundHint}
              </p>

              <div className="record-devices">
                <div className="record-device">
                  <label htmlFor="record-webcam">{rec.webcam}</label>
                  <select id="record-webcam" value={(missing.webcam ? choices.webcam : webcam) ?? ''} onChange={(e) => set({ webcam: e.target.value || null })}>
                    <option value="">{r.noWebcam}</option>
                    {missing.webcam ? <option value={choices.webcam!}>{names.webcam ?? rec.webcam}</option> : null}
                    {devices?.cameras.map((d) => (
                      <option key={d.id} value={d.id}>
                        {d.name}
                      </option>
                    ))}
                  </select>
                  {camera.stream ? <CameraPreview stream={camera.stream} /> : null}
                  {missing.webcam ? <p className="record-trouble">{r.notConnected}</p> : null}
                  {camera.trouble ? <p className="record-trouble">{camera.trouble}</p> : null}
                </div>
                <div className="record-device">
                  <label htmlFor="record-mic">{rec.mic}</label>
                  <select id="record-mic" value={(missing.mic ? choices.mic : mic) ?? ''} onChange={(e) => set({ mic: e.target.value || null })}>
                    <option value="">{r.noMic}</option>
                    {missing.mic ? <option value={choices.mic!}>{names.mic ?? rec.mic}</option> : null}
                    {devices?.mics.map((d) => (
                      <option key={d.id} value={d.id}>
                        {d.name}
                      </option>
                    ))}
                  </select>
                  {sound.stream ? <MicLevel stream={sound.stream} label={rec.micLevel} /> : null}
                  {missing.mic ? <p className="record-trouble">{r.notConnected}</p> : null}
                  {sound.trouble ? <p className="record-trouble">{sound.trouble}</p> : null}
                </div>
              </div>

              <label className="settings-check">
                <input type="checkbox" checked={choices.timeline} aria-describedby="record-timeline-hint" onChange={(e) => set({ timeline: e.target.checked })} />
                <span>{r.onTimeline}</span>
              </label>
              <p id="record-timeline-hint" className="settings-hint">
                {r.onTimelineHint}
              </p>

              {error ? (
                <p className="record-error" role="alert">
                  <Reason said={error} />
                </p>
              ) : null}
            </div>
            <div className="record-actions">
              <button type="button" onClick={onClose}>
                {r.cancel}
              </button>
              <button type="button" className="primary" disabled={busy || finding || nothingChosen(chosen)} onClick={() => void start()}>
                {r.start}
              </button>
            </div>
          </>
        )}
      </div>
    </Backdrop>
  )
}

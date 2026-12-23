// The microphone beside Play (Shift+R): records a voice from the playhead while the timeline plays. The arrow opens which
// microphone, with its level now or why it cannot be used.
import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { useT } from '../i18n'
import { media, MicLevel, useDevicePreview } from '../panels/RecordDialog'
import { deviceList, type MediaDevice } from '../recorder/client'
import { useCanRecord } from '../recording'
import { useStudio } from '../store'
import { tooltip } from '../timeline/commands'
import { menuAtAnchor, placeMenu, type MenuAt } from '../ui/ContextMenu'
import { canVoice, keepVoiceMic, toggleVoice, voiceMic } from './take'
import { voiceTake } from './taking'
import '../styles/voice.css'

export function VoiceButton() {
  const m = useT()
  const there = useCanRecord()
  const taking = useStudio((s) => voiceTake(s) !== null)
  const ready = useStudio(canVoice)
  const [at, setAt] = useState<MenuAt | null>(null)
  if (!there) return null
  return (
    <>
      <button
        type="button"
        data-testid="btn-voice"
        className="icon voice"
        aria-label={m.voice.record}
        title={tooltip('recordVoice', m)}
        aria-pressed={taking}
        disabled={!ready && !taking}
        onClick={(e) => {
          // Else Space would press it again in place of Play.
          if (e.detail) e.currentTarget.blur()
          void toggleVoice()
        }}
      >
        <svg viewBox="0 0 24 24" aria-hidden="true">
          <path d="M12 3.5a3 3 0 0 0-3 3V11a3 3 0 0 0 6 0V6.5a3 3 0 0 0-3-3zM5.5 11a6.5 6.5 0 0 0 13 0M12 17.5V21" />
        </svg>
      </button>
      <button type="button" className="icon voice-which" aria-label={m.voice.which} title={m.voice.which} aria-haspopup="dialog" aria-expanded={at !== null} disabled={taking} onClick={(e) => setAt(menuAtAnchor(e.currentTarget))}>
        <svg viewBox="0 0 24 24" aria-hidden="true">
          <path d="M8 10l4 4 4-4" />
        </svg>
      </button>
      {at && !taking ? <WhichMic at={at} onClose={() => setAt(null)} /> : null}
    </>
  )
}

function WhichMic({ at, onClose }: { at: MenuAt; onClose(): void }) {
  const m = useT()
  const box = useRef<HTMLDivElement>(null)
  const [mics, setMics] = useState<{ id: string; name: string }[] | null>(null)
  const [mic, setMic] = useState(voiceMic)
  const [place, setPlace] = useState({ left: at.x, top: at.y })
  const gone = mics !== null && !mics.some((d) => d.id === mic.id)
  const sound = useDevicePreview('audio', gone || mics === null ? null : mic.id, m.recording, true)

  useEffect(() => {
    let live = true
    const look = () =>
      void media()
        ?.enumerateDevices?.()
        .then((all) => live && setMics(deviceList(all as unknown as MediaDevice[], 'audioinput')))
        .catch(() => live && setMics([]))
    look()
    media()?.addEventListener?.('devicechange', look)
    return () => {
      live = false
      media()?.removeEventListener?.('devicechange', look)
    }
  }, [])
  useLayoutEffect(() => {
    const el = box.current
    if (el) setPlace(placeMenu(at, el.offsetWidth, el.offsetHeight, window.innerWidth || 0, window.innerHeight || 0))
  }, [at, mics, sound.stream, sound.trouble])
  useEffect(() => {
    box.current?.querySelector('select')?.focus()
    const away = (e: Event) => !box.current?.contains(e.target as Node) && onClose()
    window.addEventListener('pointerdown', away, true)
    window.addEventListener('resize', onClose)
    return () => {
      window.removeEventListener('pointerdown', away, true)
      window.removeEventListener('resize', onClose)
    }
  }, [onClose])

  return createPortal(
    <div
      ref={box}
      role="dialog"
      aria-label={m.voice.which}
      className="menu voice-mics"
      style={place}
      onKeyDown={(e) => {
        e.stopPropagation()
        if (e.key !== 'Escape') return
        onClose()
        at.back?.focus?.()
      }}
    >
      <label htmlFor="voice-mic">{m.recording.mic}</label>
      <select
        id="voice-mic"
        value={mic.id}
        onChange={(e) => {
          const next = { id: e.target.value, name: mics?.find((d) => d.id === e.target.value)?.name }
          setMic(next)
          keepVoiceMic(next)
        }}
      >
        {gone || mics === null ? <option value={mic.id}>{mic.name ?? m.recording.defaultMic('')}</option> : null}
        {mics?.map((d) => (
          <option key={d.id} value={d.id}>
            {d.name}
          </option>
        ))}
      </select>
      {sound.stream ? <MicLevel stream={sound.stream} label={m.recording.micLevel} /> : null}
      {gone || sound.trouble ? <p className="record-trouble">{sound.trouble ?? m.recording.noDevice('mic')}</p> : null}
      <p className="settings-hint">{m.voice.silent}</p>
    </div>,
    document.body,
  )
}

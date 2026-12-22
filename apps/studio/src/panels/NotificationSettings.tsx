// Settings › Notifications (spec: closing and notifications): on or off, one switch per kind, sound, mute, a test.
import { useId } from 'react'
import { notifyBridge, type MuteFor, type NotifySettings } from '../desktop'
import { useT } from '../i18n'
import { mutedLine, useNotify } from '../notify'
import { useStudio } from '../store'
import { EmptyState } from './EmptyState'
import '../styles/alerts.css'

const KINDS = ['renders', 'made', 'installs', 'agent'] as const
const HOUR = 3_600_000
const MUTES = ['off', 'hour', 'morning', 'always'] as const

export function NotificationSettings() {
  const t = useT()
  const m = t.notify
  const lang = useStudio((s) => s.lang)
  const s = useNotify()
  const b = notifyBridge()
  const id = useId()
  if (!b || !s) return <EmptyState icon="update" text={m.desktopOnly} />
  const set = (change: Partial<NotifySettings>) => b.set(change)
  const mute = s.muted ? s.settings.mute : null
  const picked: MuteFor = !mute ? 'off' : mute.until === null ? 'always' : mute.until - mute.from === HOUR ? 'hour' : 'morning'
  return (
    <>
      {s.windows === 'off' && (
        <div className="notify-off" role="note">
          <p>{m.windowsOff}</p>
          <button type="button" onClick={() => b.openWindowsSettings()}>
            {m.openWindows}
          </button>
        </div>
      )}
      {s.windows === 'dev' && <p className="settings-hint">{m.dev}</p>}
      <fieldset className="settings-field" aria-labelledby="settings-section-title">
        <label className="settings-check">
          <input type="checkbox" checked={s.settings.on} aria-describedby={`${id}-on`} onChange={(e) => set({ on: e.target.checked })} />
          <span>{m.on}</span>
        </label>
        <p id={`${id}-on`} className="settings-hint">
          {m.onHint}
        </p>
      </fieldset>
      <fieldset className="settings-field notify-kinds" disabled={!s.settings.on}>
        <legend>{m.which}</legend>
        {KINDS.map((k) => (
          <div key={k}>
            <label className="settings-check">
              <input type="checkbox" checked={s.settings[k]} disabled={!s.settings.on} aria-describedby={`${id}-${k}`} onChange={(e) => set({ [k]: e.target.checked })} />
              <span>{m.kinds[k]}</span>
            </label>
            <p id={`${id}-${k}`} className="settings-hint">
              {m.kindHints[k]}
            </p>
          </div>
        ))}
        <label className="settings-check notify-sound">
          <input type="checkbox" checked={s.settings.sound} disabled={!s.settings.on} onChange={(e) => set({ sound: e.target.checked })} />
          <span>{m.sound}</span>
        </label>
      </fieldset>
      <fieldset className="settings-field" disabled={!s.settings.on}>
        <legend id={`${id}-mute`}>{m.mute}</legend>
        <p className="settings-hint">{m.muteHint}</p>
        <div role="radiogroup" aria-labelledby={`${id}-mute`} className="settings-choices">
          {MUTES.map((k) => (
            <label key={k} className={picked === k ? 'settings-choice checked' : 'settings-choice'}>
              <input type="radio" name={`${id}-mute`} value={k} checked={picked === k} onChange={() => b.mute(k)} />
              <span>{m.muteFor[k]}</span>
            </label>
          ))}
        </div>
        <p role="status" className="settings-hint">
          {s.muted ? mutedLine(s, t, lang) : ''}
        </p>
      </fieldset>
      <button type="button" disabled={s.windows === 'dev'} onClick={() => b.test()}>
        {m.test}
      </button>
    </>
  )
}

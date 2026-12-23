// Settings (File > Settings…, Ctrl+,): the app's preferences, applied as they are chosen (no Save), per user.
// Sections on the left; a short fixed set of choices is a radio list (DESIGN.md (Open-VFX-Studio-dev) §5). New preferences go here,
// in a section, and nowhere else.
import { useEffect, useRef, useState, type ReactNode } from 'react'
import { api } from '../api'
import { plainError } from '../errors'
import { t as words, LANGUAGES, useT, type LangPref } from '../i18n'
import { resolveLang, systemLanguages } from '../i18n/prefs'
import { useStudio } from '../store'
import { inDesktopApp, updatesBridge } from '../desktop'
import { forgetKept, readKept, writeKept } from '../kept'
import type { ThemePref } from '../theme'
import { AccountSettings } from './AccountSettings'
import { ModelSettings } from './ModelSettings'
import { StylesSettings } from './StylesSettings'
import { useCanRecord } from '../recording'
import { NotificationSettings } from './NotificationSettings'
import { Sweep } from '../ui/Skeleton'
import { useFocusBack } from '../ui/Leave'
import { EmptyState } from './EmptyState'
import { Reason } from '../ui/Reason'
import { Backdrop } from '../ui/Backdrop'

/** After Restart core: how long the core gets to go down, how often it is asked again, and when the studio stops asking. */
const RESTART_GRACE_MS = 600
const RESTART_POLL_MS = 700
const RESTART_GIVE_UP_MS = 60_000

export type Section = 'general' | 'appearance' | 'models' | 'styles' | 'accounts' | 'recording' | 'notifications' | 'updates' | 'developer'

/** Opens Settings (File > Settings…) from anywhere, on a section when given. */
export const SHOW_SETTINGS = 'ovs:show-settings'
export const openSettings = (section?: Section) => window.dispatchEvent(new CustomEvent<Section | undefined>(SHOW_SETTINGS, { detail: section }))

export function Choices<T extends string>({
  name,
  label,
  value,
  options,
  onPick,
  waiting,
  rows,
}: {
  name: string
  label: string
  /** Rows, for options that say more than their name; else segments joined in a row. */
  rows?: boolean
  /** Undefined while the saved choice is being read (nothing shows as picked). */
  value: T | undefined
  options: { id: T; label: ReactNode }[]
  onPick: (v: T) => void
  /** The saved choice is not read yet: the choices wait, greyed, so no default flashes before it. */
  waiting?: boolean
}) {
  return (
    <fieldset className="settings-field" disabled={waiting} aria-busy={waiting || undefined}>
      <legend id={`${name}-label`}>{label}</legend>
      <div role="radiogroup" aria-labelledby={`${name}-label`} className={rows ? 'settings-choices' : 'settings-choices segments'}>
        {options.map((o) => (
          <label key={o.id} className={value === o.id ? 'settings-choice checked' : 'settings-choice'}>
            <input type="radio" name={name} value={o.id} checked={value === o.id} onChange={() => onPick(o.id)} />
            <span>{o.label}</span>
          </label>
        ))}
      </div>
    </fieldset>
  )
}

/** Developer mode: agents work on OVS itself (spec: developer mode), with the version, the source and two tools. */
function Developer() {
  const m = useT().settings
  const dev = useStudio((s) => s.developer)
  const [note, setNote] = useState<string | null>(null)
  // Restart core: the sweep runs under the button until the core answers again.
  const [restarting, setRestarting] = useState(false)
  useEffect(() => {
    if (!restarting) return
    let live = true
    const until = Date.now() + RESTART_GIVE_UP_MS
    let timer: ReturnType<typeof setTimeout>
    const ask = () => {
      if (!live) return
      api
        .get('/api/settings')
        .then(() => {
          if (!live) return
          setRestarting(false)
          setNote(null)
        })
        .catch(() => {
          if (!live) return
          if (Date.now() > until) setRestarting(false)
          else timer = setTimeout(ask, RESTART_POLL_MS)
        })
    }
    timer = setTimeout(ask, RESTART_GRACE_MS)
    return () => {
      live = false
      clearTimeout(timer)
    }
  }, [restarting])
  const toggle = async (on: boolean) => {
    try {
      await api.put('/api/settings', { developerMode: on })
      await useStudio.getState().loadDeveloper()
    } catch (e) {
      setNote(plainError(e, words()))
    }
  }
  const restart = async () => {
    try {
      await api.post('/api/dev/restart', {})
      setNote(m.restarting)
      setRestarting(true)
    } catch (e) {
      setNote(plainError(e, words()))
    }
  }
  return (
    <fieldset className="settings-field" aria-labelledby="settings-section-title">
      <label className="settings-check">
        <input type="checkbox" checked={!!dev?.on} onChange={(e) => void toggle(e.target.checked)} />
        <span>{m.developerMode}</span>
      </label>
      <p className="settings-hint">{m.developerHint}</p>
      {dev?.on && (
        <div className="settings-dev">
          <p>
            {m.version} <code>{dev.version}</code>
          </p>
          <p>
            {m.source} {dev.sourceDir ? <code>{dev.sourceDir}</code> : m.noSource}
          </p>
          <div className="settings-dev-actions">
            <button type="button" onClick={() => window.location.reload()}>
              {m.reloadScreen}
            </button>
            <button type="button" disabled={restarting} onClick={() => void restart()}>
              {m.restartCore}
            </button>
          </div>
          {restarting && <Sweep className="settings-sweep" />}
        </div>
      )}
      {note && <p className="settings-hint"><Reason said={note} /></p>}
    </fieldset>
  )
}

export function SettingsDialog({ onClose, initial = 'general' }: { onClose: () => void; initial?: Section }) {
  const m = useT()
  const language = useStudio((s) => s.language)
  const theme = useStudio((s) => s.theme)
  const [section, setSection] = useState<Section>(initial)
  const ref = useRef<HTMLDivElement>(null)
  useFocusBack(ref)

  const systemName = LANGUAGES.find((l) => l.id === resolveLang('system', systemLanguages()))?.name ?? 'English'
  const recordable = useCanRecord()
  const sections: { id: Section; label: string }[] = [
    { id: 'general', label: m.settings.general },
    { id: 'appearance', label: m.settings.appearance },
    { id: 'models', label: m.modelSettings.section },
    { id: 'styles', label: m.styles.section },
    { id: 'accounts', label: m.accounts.section },
    ...(recordable ? [{ id: 'recording' as const, label: m.settings.recording }] : []),
    { id: 'notifications', label: m.notify.section },
    { id: 'updates', label: m.updates.section },
    { id: 'developer', label: m.settings.developer },
  ]

  return (
    <Backdrop onClose={onClose}>
      <div
        ref={ref}
        role="dialog"
        aria-modal="true"
        aria-labelledby="settings-title"
        tabIndex={-1}
        className="dialog settings"
        onClick={(e) => e.stopPropagation()}
        onKeyDown={(e) => {
          if (e.key !== 'Escape') return
          e.stopPropagation()
          onClose()
        }}
      >
        <h2 id="settings-title">{m.settings.title}</h2>
        <div className="settings-body">
          <div role="tablist" aria-orientation="vertical" aria-label={m.settings.sections} className="settings-nav">
            {sections.map((s) => (
              <button key={s.id} type="button" role="tab" id={`settings-tab-${s.id}`} aria-selected={section === s.id} aria-controls="settings-panel" onClick={() => setSection(s.id)}>
                {s.label}
              </button>
            ))}
          </div>
          {/* Keyed by section: the chosen section fades in as tab content does (DESIGN.md §9), from its top. */}
          <div key={section} role="tabpanel" id="settings-panel" aria-labelledby={`settings-tab-${section}`} className="settings-panel scroll-area swap-in">
            {/* Every section opens with its title (DESIGN.md §5), and no group under it repeats it. */}
            <h3 id="settings-section-title" className="settings-title">{sections.find((s) => s.id === section)?.label}</h3>
            {section === 'general' ? (
              <Choices<LangPref>
                name="language"
                label={m.settings.language}
                rows={LANGUAGES.length > 3}
                value={language}
                options={[{ id: 'system', label: m.settings.systemLanguage(systemName) }, ...LANGUAGES.map((l) => ({ id: l.id, label: <span lang={l.id}>{l.name}</span> }))]}
                onPick={(v) => useStudio.getState().setLanguage(v)}
              />
            ) : section === 'developer' ? (
              <Developer />
            ) : section === 'models' ? (
              <ModelSettings />
            ) : section === 'styles' ? (
              <StylesSettings />
            ) : section === 'accounts' ? (
              <AccountSettings />
            ) : section === 'recording' ? (
              <RecordingSettings />
            ) : section === 'notifications' ? (
              <NotificationSettings />
            ) : section === 'updates' ? (
              <Updates />
            ) : (
              <>
              <Choices<ThemePref>
                name="theme"
                label={m.settings.theme}
                value={theme}
                options={[
                  { id: 'system', label: m.settings.system },
                  { id: 'dark', label: m.settings.dark },
                  { id: 'light', label: m.settings.light },
                ]}
                onPick={(v) => useStudio.getState().setTheme(v)}
              />
              {inDesktopApp() && <OpeningChoice />}
              </>
            )}
          </div>
        </div>
        <div className="settings-foot">
          <button type="button" onClick={onClose}>
            {m.settings.close}
          </button>
        </div>
      </div>
    </Backdrop>
  )
}

/** Settings › Appearance: whether film winds into the window when OVS starts (the shell reads it: apps/desktop
 *  src/opening). Without it the logo stands there while OVS loads. */
const OPENING_KEY = 'ovs.openingAnimation'
function OpeningChoice() {
  const m = useT().settings
  const [on, setOn] = useState(() => readKept(OPENING_KEY) !== 'off')
  return (
    <fieldset className="settings-field">
      <label className="settings-check">
        <input
          type="checkbox"
          checked={on}
          onChange={(e) => {
            setOn(e.target.checked)
            if (e.target.checked) forgetKept(OPENING_KEY)
            else writeKept(OPENING_KEY, 'off')
          }}
        />
        <span>{m.openingAnimation}</span>
      </label>
    </fieldset>
  )
}

/** Settings › Recording: whether agents may record without asking (off by default). Only the user changes it: the
 *  studio's PUT carries no actor, and the core refuses an agent's. */
function RecordingSettings() {
  const m = useT().settings
  // Null until read: the box waits, greyed, instead of showing "off" before the saved answer.
  const [on, setOn] = useState<boolean | null>(null)
  const [failed, setFailed] = useState(false)
  const touched = useRef(false)
  /** What OVS has saved (read, or last saved): a failed save puts it back. */
  const saved = useRef(false)
  useEffect(() => {
    let live = true
    api
      .get<{ recordWithoutAsking?: boolean }>('/api/settings')
      .then((s) => {
        saved.current = s?.recordWithoutAsking === true
        if (live && !touched.current) setOn(saved.current)
      })
      .catch(() => live && setOn((v) => v ?? false))
    return () => {
      live = false
    }
  }, [])
  const change = async (v: boolean) => {
    setFailed(false)
    touched.current = true
    setOn(v)
    try {
      await api.put('/api/settings', { recordWithoutAsking: v })
      saved.current = v
    } catch {
      setOn(saved.current)
      setFailed(true)
    }
  }
  return (
    <fieldset className="settings-field" aria-labelledby="settings-section-title" aria-busy={on === null || undefined}>
      <label className="settings-check">
        <input type="checkbox" checked={on === true} disabled={on === null} aria-describedby="record-asking-hint" onChange={(e) => void change(e.target.checked)} />
        <span>{m.recordWithoutAsking}</span>
      </label>
      <p id="record-asking-hint" className="settings-hint">
        {m.recordWithoutAskingHint}
      </p>
      {failed ? (
        <p className="settings-hint" role="alert">
          {m.saveFailed}
        </p>
      ) : null}
    </fieldset>
  )
}

/** Settings › Updates: automatic checks, beta versions, the installed version (spec: in-app updates). */
function Updates() {
  const m = useT().updates
  const b = updatesBridge()
  const [info] = useState(() => b?.get() ?? null)
  const [prefs, setPrefs] = useState(info?.prefs ?? { auto: true, beta: false })
  const change = (p: Partial<typeof prefs>) => {
    setPrefs((v) => ({ ...v, ...p }))
    b?.setPrefs(p)
  }
  // Outside the installed app there is nothing to set: one card says so (and which version this is, when known).
  if (!b || !info || info.state.kind === 'off')
    return <EmptyState icon="update" text={info?.version ? m.devOnlyWith(info.version) : m.devOnly} />
  return (
    <fieldset className="settings-field" aria-labelledby="settings-section-title">
      <label className="settings-check">
        <input type="checkbox" checked={prefs.auto} onChange={(e) => change({ auto: e.target.checked })} />
        <span>{m.auto}</span>
      </label>
      <p className="settings-hint">{info.installs ? m.autoHint : m.autoHintTells}</p>
      <label className="settings-check">
        <input type="checkbox" checked={prefs.beta} onChange={(e) => change({ beta: e.target.checked })} />
        <span>{m.beta}</span>
      </label>
      <p className="settings-hint">{m.betaHint}</p>
      <p className="settings-hint">{m.version(info.version)}</p>
    </fieldset>
  )
}

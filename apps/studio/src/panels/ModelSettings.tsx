// Settings › Models: how models are picked (quality), how long they stay loaded, how much RAM they may use while
// waiting, what is loaded now (with Free GPU memory), what they take on the disk (ModelStorage), the looks (LooksManager) and the techniques
// (TechniquesManager). Choices apply at once (DESIGN.md (Open-VFX-Studio-dev) §5).
import { useCallback, useEffect, useState } from 'react'
import { api, ApiError } from '../api'
import { plainError } from '../errors'
import { useT } from '../i18n'
import { Skeleton } from '../ui/Skeleton'
import { Choices } from './SettingsDialog'
import { LooksManager } from './LooksManager'
import { ModelStorage } from './ModelStorage'
import { TechniquesManager } from './TechniquesManager'
import { Reason } from '../ui/Reason'

type Quality = 'best' | 'balanced' | 'fastest'
type Prefs = { modelQuality: Quality; engineIdleMinutes: number; engineRamShare: number; installWithoutAsking: boolean; showAdultAddons: boolean }
type Part = { family: string; part: string; variant: string; place: 'gpu' | 'ram'; gb: number }
type Engine = { running: boolean; parts: Part[]; busy?: boolean; refreshing?: boolean }

/** What the core uses when nothing was chosen; shown only if the settings cannot be read. */
const DEFAULTS: Prefs = { modelQuality: 'balanced', engineIdleMinutes: 15, engineRamShare: 0.5, installWithoutAsking: false, showAdultAddons: false }

export function ModelSettings() {
  const t = useT()
  const m = t.modelSettings
  // Null until read: no default flashes before the saved choice (the choices wait, greyed, with nothing picked).
  const [prefs, setPrefs] = useState<Prefs | null>(null)
  const [engine, setEngine] = useState<Engine | null>(null)
  const [note, setNote] = useState<string | null>(null)
  const [saveFailed, setSaveFailed] = useState(false)

  const refresh = useCallback(async () => {
    try {
      setEngine(await api.get<Engine>('/api/models/engine'))
    } catch (e) {
      setNote(plainError(e, t))
      setEngine((x) => x ?? { running: false, parts: [] })
    }
  }, [])
  useEffect(() => {
    api
      .get<Partial<Prefs>>('/api/settings')
      .then((s) => setPrefs((p) => ({ ...DEFAULTS, ...p, ...s })))
      .catch(() => setPrefs((p) => p ?? DEFAULTS))
    void refresh()
  }, [refresh])

  // While a generation runs the button is disabled, so poll until the core says it ended.
  useEffect(() => {
    if (!engine?.busy) return
    const t = setInterval(() => void refresh(), 2000)
    return () => clearInterval(t)
  }, [engine?.busy, refresh])

  const save = async (patch: Partial<Prefs>) => {
    const before = prefs
    setSaveFailed(false)
    setPrefs((p) => ({ ...DEFAULTS, ...p, ...patch }))
    try {
      await api.put('/api/settings', patch)
    } catch {
      setPrefs(before)
      setSaveFailed(true)
    }
  }
  const free = async () => {
    setNote(null)
    try {
      await api.post('/api/models/engine/free')
    } catch (e) {
      if (!(e instanceof ApiError && e.error.code === 'Busy')) setNote(plainError(e, t))
    }
    await refresh()
  }

  const opt = <T extends string | number>(id: T, label: string, hint?: string) => ({
    id,
    label: hint ? (
      <>
        {label} <span className="settings-hint">{hint}</span>
      </>
    ) : (
      label
    ),
  })
  const nothing = !engine || engine.parts.length === 0
  const isBusy = !!engine?.busy
  // A refresh (a fresh engine taking over after a pipeline) is not a generation: Free stops it at once.
  const canFree = !engine ? false : engine.refreshing ? true : !nothing && !isBusy
  const waiting = prefs === null
  return (
    <>
      <Choices<Quality>
        name="model-quality"
        label={m.quality}
        rows
        waiting={waiting}
        value={prefs?.modelQuality}
        options={[opt('best', m.best, m.bestHint), opt('balanced', m.balanced, m.balancedHint), opt('fastest', m.fastest, m.fastestHint)]}
        onPick={(v) => void save({ modelQuality: v })}
      />
      <Choices<string>
        name="engine-idle"
        label={m.keep}
        waiting={waiting}
        value={prefs ? String(prefs.engineIdleMinutes) : undefined}
        options={[opt('5', m.min5), opt('15', m.min15), opt('60', m.hour1), opt('0', m.untilClose)]}
        onPick={(v) => void save({ engineIdleMinutes: Number(v) })}
      />
      <Choices<string>
        name="engine-ram"
        label={m.memory}
        waiting={waiting}
        value={prefs ? String(prefs.engineRamShare) : undefined}
        options={[opt('0.25', m.less), opt('0.5', m.normal), opt('0.75', m.more)]}
        onPick={(v) => void save({ engineRamShare: Number(v) })}
      />
      <fieldset className="settings-field" aria-label={m.installWithoutAsking} disabled={waiting} aria-busy={waiting || undefined}>
        <label className="settings-check">
          <input
            type="checkbox"
            checked={prefs?.installWithoutAsking === true}
            aria-describedby="install-asking-hint"
            onChange={(e) => void save({ installWithoutAsking: e.target.checked })}
          />
          <span>{m.installWithoutAsking}</span>
        </label>
        <p id="install-asking-hint" className="settings-hint">
          {m.installWithoutAskingHint}
        </p>
      </fieldset>
      <fieldset className="settings-field" aria-label={m.adult} disabled={waiting} aria-busy={waiting || undefined}>
        <label className="settings-check">
          <input type="checkbox" checked={prefs?.showAdultAddons === true} onChange={(e) => void save({ showAdultAddons: e.target.checked })} />
          <span>{m.adult}</span>
        </label>
      </fieldset>
      {saveFailed && (
        <p className="settings-hint" role="alert">
          {m.saveFailed}
        </p>
      )}
      <fieldset className="settings-field">
        <legend>{m.loaded}</legend>
        {!engine ? (
          <Skeleton kind="rows" count={1} className="settings-skel" label={t.loading.settings} />
        ) : nothing ? (
          <p className="settings-hint">{m.nothing}</p>
        ) : (
          <table className="settings-table">
            <thead>
              <tr>
                <th>{m.model}</th>
                <th>{m.part}</th>
                <th>{m.variant}</th>
                <th>{m.where}</th>
                <th>{m.size}</th>
              </tr>
            </thead>
            <tbody>
              {(engine?.parts ?? []).map((p) => (
                <tr key={`${p.family}/${p.part}/${p.variant}`}>
                  <td>{p.family}</td>
                  <td>{m.parts[p.part] ?? p.part}</td>
                  <td>{p.variant}</td>
                  <td>{p.place === 'gpu' ? 'GPU' : 'RAM'}</td>
                  <td>{m.gb(p.gb)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
        <div className="settings-dev-actions">
          <button type="button" disabled={!canFree} onClick={() => void free()}>
            {m.free}
          </button>
        </div>
        {isBusy && <p className="settings-hint">{engine?.refreshing ? m.refreshing : m.busy}</p>}
        {note && <p className="settings-hint"><Reason said={note} /></p>}
      </fieldset>
      <ModelStorage />
      <LooksManager />
      <TechniquesManager />
    </>
  )
}

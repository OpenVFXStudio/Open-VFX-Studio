// Techniques in the Generate tab (model engine stage 3c, Decision 9): the Model | Technique switch at the top, then in
// the Technique view the tiles (the preview, else the name; Update on a newer version), and the chosen one: its
// description, the version and this project's pin with Update, the form built from its declared inputs, Uses (its
// models and add-ons, with Install for what is missing), Show code (the version in use, said to run on this PC), Run.
import { useEffect, useMemo, useRef, useState } from 'react'
import { t as words, useT } from '../i18n'
import { formats } from '../i18n/format'
import { plainError } from '../errors'
import { useStudio, type Job } from '../store'
import { inUse, installMissing, isTechnique, newest, pictureRoute, readCode, runTechnique, techniqueLabel, updateTechnique, type DeletedTechnique, type Missing, type Technique, type TechniqueEntry } from '../techniques'
import { usePreview } from './AddonStore'
import { addonLabel, strictest, useInstalledAddons } from './GenerateAddons'
import { Field, JobLine, type ModelInfo } from './GeneratePanel'
import { labelOf, LicenceBadge, type Label } from '../ui/LicenceBadge'
import { Grow } from '../ui/Grow'
import { Skeleton } from '../ui/Skeleton'
import { Reason } from '../ui/Reason'

const LIVE = ['queued', 'running']

/** The switch between a model's form and the techniques. */
export function TechniqueSwitch() {
  const m = useT().techniques
  const on = useStudio((s) => s.techniqueForm.on)
  const set = (v: boolean) => useStudio.setState((s) => ({ techniqueForm: { ...s.techniqueForm, on: v } }))
  return (
    <div role="radiogroup" aria-label={m.switch} className="gen-pills gen-switch">
      <label className={on ? 'gen-pill' : 'gen-pill on'}>
        <input type="radio" name="gen-make-with" checked={!on} onChange={() => set(false)} />
        {m.model}
      </label>
      <label className={on ? 'gen-pill on' : 'gen-pill'}>
        <input type="radio" name="gen-make-with" checked={on} onChange={() => set(true)} />
        {m.technique}
      </label>
    </div>
  )
}

/** A technique's preview, fetched with the API token; with none, its name (never a blank box). */
export function TechniquePicture({ technique, file, name, className }: { technique: string; file?: string; name: string; className: string }) {
  const { src, ref } = usePreview(file ? pictureRoute(technique, file) : undefined)
  if (!file)
    return (
      <span className={`${className} text`} title={name}>
        <span className="thumb-name">{name}</span>
      </span>
    )
  return (
    <span ref={ref} className={`${className}${src ? '' : ' empty'}`}>
      {src && <img src={src} alt="" />}
    </span>
  )
}

/** The latest install job of a model (by the core's label, as the Generate tab finds them). */
const installOf = (jobs: Job[], name: string): Job | undefined => [...jobs].reverse().find((j) => j.kind === 'install-model' && j.label.startsWith(`Install ${name} `))
const gb = (n: number) => (n >= 10 ? Math.round(n) : Math.round(n * 10) / 10)

/** Uses: every model and add-on the technique declares by name; what is missing says so, with its install. */
function Uses({ x, models, addonName }: { x: Technique; models: ModelInfo[]; addonName: (id: string) => string | undefined }) {
  const m = useT().techniques
  const jobs = useStudio((s) => s.jobs)
  const missing = (kind: Missing['kind'], id: string) => x.missing.find((y) => y.kind === kind && y.id === id)
  const rows = [...x.models.map((id) => ({ kind: 'model' as const, id })), ...x.addons.map((id) => ({ kind: 'addon' as const, id }))]
  return (
    <div className="gen-field">
      <span className="gen-label" aria-hidden="true">
        {m.uses}
      </span>
      <ul aria-label={m.uses} className="recipe-list tech-uses">
        {rows.map(({ kind, id }) => {
          const gone = missing(kind, id)
          const model = kind === 'model' ? models.find((y) => y.id === id) : undefined
          const name = gone?.name ?? model?.name ?? (kind === 'addon' ? addonName(id) : undefined) ?? id
          const job = gone && kind === 'model' ? installOf(jobs, name) : undefined
          return (
            <li key={`${kind}:${id}`} className={gone ? 'missing' : undefined}>
              <span className="tech-uses-what">
                <span className="tech-uses-name">{name}</span>
                {gone && <span className="muted"> · {m.notInstalled}</span>}
              </span>
              {gone &&
                (job && LIVE.includes(job.state) ? (
                  <span className="muted tech-uses-job">{m.installing(Math.round(job.progress * 100))}</span>
                ) : kind === 'model' && gone.verified ? (
                  // The name is on the row: the button says the size, its accessible name says which.
                  <button type="button" aria-label={model?.diskGb ? m.install(name, gb(model.diskGb)) : m.installNoSize(name)} onClick={() => void installMissing(gone)}>
                    {model?.diskGb ? m.installSize(gb(model.diskGb)) : m.installShort}
                  </button>
                ) : (
                  <button type="button" aria-label={m.find(name)} onClick={() => void installMissing(gone)}>
                    {m.findShort}
                  </button>
                ))}
            </li>
          )
        })}
      </ul>
    </div>
  )
}

/** Show code: the code of the version this project's runs use, read when asked. */
function CodeView({ x }: { x: Technique }) {
  const m = useT().techniques
  const [open, setOpen] = useState(false)
  const [got, setGot] = useState<{ key: string; code?: string; error?: string } | null>(null)
  const key = `${x.id}@${x.version}`
  useEffect(() => {
    if (!open || got?.key === key) return
    let live = true
    readCode(x.id, x.version)
      .then((code) => live && setGot({ key, code }))
      .catch((e: unknown) => live && setGot({ key, error: plainError(e, words()) }))
    return () => {
      live = false
    }
  }, [open, key, x.id, x.version, got?.key])
  const now = got?.key === key ? got : null
  return (
    <div className="tech-code">
      <button type="button" aria-expanded={open} onClick={() => setOpen((o) => !o)}>
        {open ? m.hideCode : m.showCode}
      </button>
      <Grow open={open}>
        <p className="gen-hint">{m.codeNote}</p>
        {now?.error ? (
          <p className="error-text"><Reason said={m.codeFailed(now.error)} /></p>
        ) : now?.code !== undefined ? (
          <pre className="code-view scroll-area loaded" aria-label={m.codeOf(x.name, x.version)} tabIndex={0}>
            {now.code}
          </pre>
        ) : (
          // The code box at its size, its lines faint, until the code is read.
          <Skeleton kind="lines" count={8} className="code-view code-skel" label={m.codeLoading} />
        )}
      </Grow>
    </div>
  )
}

export function GenerateTechnique({ entries, models }: { entries: TechniqueEntry[]; models: ModelInfo[] }) {
  const t = useT()
  const m = t.techniques
  // Each as this project's runs use it (the pinned version's form, models and code).
  const list = useMemo(() => entries.filter(isTechnique).map(inUse), [entries])
  const deleted = entries.filter((e): e is DeletedTechnique => !isTechnique(e))
  const form = useStudio((s) => s.techniqueForm)
  const x = list.find((y) => y.id === form.chosen) ?? list[0] ?? null
  const choose = (id: string) => useStudio.setState((s) => ({ techniqueForm: { ...s.techniqueForm, chosen: id } }))
  const { list: installed } = useInstalledAddons(!!x?.addons.length)
  const jobs = useStudio((s) => s.jobs)
  // The last run's line, under the technique it ran only.
  const ran = form.ran && form.ran.technique === x?.id ? jobs.find((j) => j.id === form.ran!.job) : undefined
  const busy = !!ran && LIVE.includes(ran.state)
  const asking = useRef(false)
  const vals = useMemo(() => {
    const out: Record<string, unknown> = {}
    for (const i of x?.inputs ?? []) if (i.default !== undefined) out[i.id] = i.default
    return { ...out, ...(x ? form.values[x.id] : {}) }
  }, [x, form.values])

  if (!list.length)
    return (
      <div className="gen-techniques">
        <p className="gen-hint">{m.none}</p>
        {deleted.length > 0 && <p className="gen-hint">{m.deletedPins(formats().list(deleted.map((d) => d.name ?? d.id)))}</p>}
      </div>
    )

  const set = (id: string, v: unknown) =>
    x && useStudio.setState((s) => ({ techniqueForm: { ...s.techniqueForm, values: { ...s.techniqueForm.values, [x.id]: { ...s.techniqueForm.values[x.id], [id]: v } } } }))
  const missingModel = !!x?.missing.some((y) => y.kind === 'model')
  const empty = x?.inputs.find((i) => i.required && (vals[i.id] === undefined || String(vals[i.id]).trim() === ''))
  const why = !x ? null : missingModel ? m.whyMissing : empty ? t.generate.why.field(techniqueLabel(empty, t)) : null
  const run = () => {
    if (!x || asking.current) return
    // A second press before the core has answered the first is the same press.
    asking.current = true
    // Only the fields of the version in use, and none left empty (the core fills defaults).
    const inputs = Object.fromEntries(Object.entries(vals).filter(([k, v]) => v !== undefined && v !== '' && x.inputs.some((i) => i.id === k)))
    void runTechnique(x, inputs, { modelName: (id) => models.find((y) => y.id === id)?.name ?? id }).finally(() => void (asking.current = false))
  }
  const label = x ? licence(x, models, installed) : null
  return (
    <div className="gen-techniques">
      <div className="gen-looks">
        <span className="gen-label" aria-hidden="true">
          {m.picker}
        </span>
        <div role="radiogroup" aria-label={m.picker} className="gen-look-list">
          {list.map((y) => (
            <label key={y.id} className={x?.id === y.id ? 'gen-look on' : 'gen-look'} title={y.name}>
              <input type="radio" name="gen-technique" checked={x?.id === y.id} onChange={() => choose(y.id)} />
              <TechniquePicture technique={y.id} file={y.preview} name={y.name} className="gen-look-thumb" />
              <span className="gen-look-name">{y.name}</span>
              <span className="gen-look-sub">{y.missing.some((z) => z.kind === 'model') ? m.needsModels : m.versionOf(y.version)}</span>
              {y.updateAvailable && <span className="gen-look-badge">{m.updateBadge}</span>}
            </label>
          ))}
        </div>
        {deleted.length > 0 && <p className="gen-hint">{m.deletedPins(formats().list(deleted.map((d) => d.name ?? d.id)))}</p>}
      </div>
      {x && (
        <section className="gen-form gen-technique" aria-label={x.name}>
          {x.description && <p className="gen-summary">{x.description}</p>}
          <div className="gen-look-update">
            <span>
              <b>{m.versionOf(x.version)}</b> ·{' '}
              {x.pin && !x.versions.includes(x.pin.version)
                ? m.pinGone(x.pin.version, x.version)
                : x.updateAvailable && x.pin
                  ? m.updateAvailable(newest(x), x.pin.version)
                  : x.pin
                    ? m.pinned(x.pin.version)
                    : m.pinNone(x.version)}
            </span>
            {x.updateAvailable && x.pin && (
              <button type="button" onClick={() => void updateTechnique(x)}>
                {m.update}
              </button>
            )}
          </div>
          {x.familyChanged && <p className="gen-hint gen-look-note">{m.familyChanged}</p>}
          {x.inputs.map((i) => (
            <Field key={i.id} i={i} label={techniqueLabel(i, t)} value={vals[i.id]} onChange={(v) => set(i.id, v)} />
          ))}
          <Uses x={x} models={models} addonName={(id) => installed.find((a) => a.id === id)?.name} />
          <CodeView x={x} />
          <div className="gen-foot">
            <button type="button" className="primary" disabled={why !== null || busy} aria-describedby={why && !busy ? 'tech-why' : undefined} onClick={run}>
              {m.run}
            </button>
            {label && <LicenceBadge label={label} />}
            {why && !busy && (
              <span id="tech-why" className="gen-hint gen-why">
                {why}
              </span>
            )}
          </div>
          {ran && <JobLine job={ran} />}
        </section>
      )}
    </div>
  )
}

/** The strictest licence of what the technique declares that this PC knows (its models, its installed add-ons). */
function licence(x: Technique, models: ModelInfo[], installed: ReturnType<typeof useInstalledAddons>['list']): Label | null {
  const labels: Label[] = [
    ...x.models.flatMap((id) => {
      const y = models.find((z) => z.id === id)
      return y ? [labelOf(y.license, y.commercial, y.label)] : []
    }),
    ...x.addons.flatMap((id) => {
      const a = installed.find((z) => z.id === id)
      return a ? [addonLabel(a)] : []
    }),
  ]
  return labels.length ? strictest(labels) : null
}


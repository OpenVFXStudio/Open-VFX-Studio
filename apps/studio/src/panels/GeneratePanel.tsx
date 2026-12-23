// The Generate tab: free local models on this PC's GPU (Open-VFX-Studio-dev specs/2026-12-07-generator-design.md).
// Choose a model (what it makes, installed or not, whether it fits); install it in one click, its size shown first;
// fill its form (built from the recipe's inputs) and generate. Results land in Media (captions on the timeline).
import { useEffect, useMemo, useRef, useState } from 'react'
import { api } from '../api'
import { downloadText, type Download } from '../downloadSize'
import { useT, type Messages } from '../i18n'
import { formats } from '../i18n/format'
import { useFolderChanges } from '../modelsFolder'
import { HUMAN, useStudio, type GenerateForm, type Job } from '../store'
import { JobWhy } from './JobFailure'
import { howFar } from './JobsPanel'
import { openModelStore } from './ModelStore'
import { EmptyState } from './EmptyState'
import { addonRefusal, type Support } from './AddonStore'
import { addonLabel, AddonsBlock, body, fitting, rowProblem, strictest, useInstalledAddons } from './GenerateAddons'
import { DETECTOR_OUTPUTS, useGuideAddons } from '../controls'
import { guideLabels, guideProblem, GuidesBlock, guideUses, problemText, useGuides } from './GenerateGuides'
import { labelOf, LicenceBadge, type Label } from '../ui/LicenceBadge'
import { NumberField } from '../ui/NumberField'
import { Skeleton } from '../ui/Skeleton'
import { generateWithLook, inUse, isLook, useLooks } from '../looks'
import { LookPicker, LookSets } from './GenerateLook'
import { useTechniques } from '../techniques'
import { GenerateTechnique, TechniqueSwitch } from './GenerateTechnique'

export type ModelInput = {
  id: string
  type: 'text' | 'choice' | 'integer' | 'number' | 'asset'
  label: string
  required?: boolean
  options?: string[]
  default?: unknown
  min?: number
  max?: number
  accepts?: string[]
  hint?: string
}
export type ModelInfo = {
  id: string
  name: string
  kind: string
  /** What it makes: image, video, captions, mask, matte, objects… */
  output?: string
  summary: string
  license: string
  commercial: boolean
  vramGb: number
  diskGb: number
  /** Not installed: what an install fetches on this PC. */
  download?: Download
  installed: boolean
  fit: 'fits' | 'tight' | 'tooBig' | 'cpu' | 'unsupported'
  inputs: ModelInput[]
  /** A family model: its family, what add-ons it takes, and its licence label. */
  family?: string
  addons?: Support
  label?: Label
}
export type Gpu = { vendor: string; name: string; vramGb: number }

/** The line about this PC's GPU: its name and memory where models run on it (NVIDIA, Apple Silicon); with none OVS
 *  can use (AMD and Intel GPUs included, for now), the models that run on the CPU still work. */
export function gpuLine(gpu: Gpu, m: Messages): string {
  if (gpu.vendor === 'nvidia' || gpu.vendor === 'apple') return m.generate.gpu(gpu.name, Math.round(gpu.vramGb * 10) / 10)
  return m.generate.noGpu
}

/** The models and this GPU, read again whenever a model job ends (an install changes them). */
export function useModels(): { gpu: Gpu | null; models: ModelInfo[] | null; dir: string; reload: () => void } {
  const [data, setData] = useState<{ gpu: Gpu; models: ModelInfo[]; modelsDir?: string } | null>(null)
  const ended = useStudio((s) => s.jobs.filter((j) => j.kind === 'install-model' && (j.state === 'done' || j.state === 'failed')).length) + useFolderChanges()
  const [tick, setTick] = useState(0)
  useEffect(() => {
    let live = true
    api
      .get<{ gpu: Gpu; models: ModelInfo[]; modelsDir?: string }>('/api/models')
      .then((r) => live && setData(r))
      .catch(() => live && setData({ gpu: { vendor: 'none', name: '', vramGb: 0 }, models: [] }))
    return () => {
      live = false
    }
  }, [ended, tick])
  return { gpu: data?.gpu ?? null, models: data?.models ?? null, dir: data?.modelsDir ?? '', reload: () => setTick((n) => n + 1) }
}

/** `GET /api/models/{id}/runs`: the parts that run a version the user did not install by choice, and whether part of
 *  the model runs from RAM. */
type Runs = { differs?: Record<string, string>; slow?: boolean }

/** What runs of a family model here, read again when it changes and whenever a model job ends (an install changes it). */
function useRuns(model: ModelInfo | undefined): Runs | null {
  const id = model?.family ? model.id : null
  const ended = useStudio((s) => s.jobs.filter((j) => j.kind === 'install-model' && (j.state === 'done' || j.state === 'failed')).length)
  const [runs, setRuns] = useState<{ id: string; runs: Runs } | null>(null)
  useEffect(() => {
    if (!id) return
    let live = true
    api
      .get<Runs>(`/api/models/${encodeURIComponent(id)}/runs`)
      .then((r) => live && setRuns({ id, runs: r }))
      .catch(() => live && setRuns(null))
    return () => {
      live = false
    }
  }, [id, ended])
  return runs && runs.id === id ? runs.runs : null
}

/** "bf16" for one part, "unet bf16, text_encoder fp16" for several. */
function runsText(differs: Record<string, string>): string {
  const parts = Object.entries(differs)
  return parts.length === 1 ? parts[0]![1] : formats().list(parts.map(([p, v]) => `${p} ${v}`))
}

/** The latest job for a model (its install, or its generation). */
const jobFor = (jobs: Job[], m: ModelInfo): Job | undefined =>
  [...jobs].reverse().find((j) => (j.kind === 'generate' && j.label.startsWith(`${m.name}:`)) || (j.kind === 'install-model' && j.label.startsWith(`Install ${m.name} `)))


/** A field's label: the dictionary's word for known ids, else the recipe's. */
export const fieldLabel = (i: ModelInput, m: Messages) => (Object.hasOwn(m.generate.field, i.id) ? m.generate.field[i.id as keyof Messages['generate']['field']] : i.label)

/** How a choice reads: lengths in seconds, languages by name, else as written. */
export function optionLabel(i: ModelInput, o: string, m: Messages): string {
  if (i.id === 'seconds') return m.generate.seconds(o)
  if (i.id === 'language' && Object.hasOwn(m.generate.language, o)) return m.generate.language[o as keyof Messages['generate']['language']]
  return o
}

/** `label`: the field's words when the caller has its own (a technique's form); else [`fieldLabel`]. */
export function Field({ i, value, onChange, label: given }: { i: ModelInput; value: unknown; onChange: (v: unknown) => void; label?: string }) {
  const m = useT()
  const assets = useStudio((s) => s.project?.assets)
  const label = given ?? fieldLabel(i, m)
  const hint = i.id === 'seed' ? m.generate.seedHint : i.hint
  if (i.type === 'text')
    return (
      <label className="gen-field">
        <span className="gen-label">{label}</span>
        <textarea id={`gen-input-${i.id}`} aria-label={label} rows={3} value={String(value ?? '')} onChange={(e) => onChange(e.target.value)} />
        {hint && <span className="gen-hint">{hint}</span>}
      </label>
    )
  if (i.type === 'choice' && (i.options?.length ?? 0) <= 5)
    return (
      <fieldset className="gen-field">
        <legend className="gen-label">{label}</legend>
        <div className="gen-pills" role="radiogroup" aria-label={label}>
          {i.options!.map((o) => (
            <label key={o} className={value === o ? 'gen-pill on' : 'gen-pill'}>
              <input type="radio" name={`gen-${i.id}`} checked={value === o} onChange={() => onChange(o)} />
              {optionLabel(i, o, m)}
            </label>
          ))}
        </div>
      </fieldset>
    )
  if (i.type === 'choice')
    return (
      <label className="gen-field">
        <span className="gen-label">{label}</span>
        <select aria-label={label} value={String(value ?? '')} onChange={(e) => onChange(e.target.value)}>
          {i.options!.map((o) => (
            <option key={o} value={o}>
              {optionLabel(i, o, m)}
            </option>
          ))}
        </select>
      </label>
    )
  if (i.type === 'asset') {
    const list = Object.values(assets ?? {}).filter((a) => !a.missing && (!i.accepts?.length || i.accepts.includes(a.kind)))
    return (
      <label className="gen-field">
        <span className="gen-label">{label}</span>
        <select aria-label={label} value={String(value ?? '')} onChange={(e) => onChange(e.target.value || undefined)}>
          <option value="">{m.generate.choose}</option>
          {list.map((a) => (
            <option key={a.id} value={a.id}>
              {a.path.split(/[\\/]/).at(-1)}
            </option>
          ))}
        </select>
      </label>
    )
  }
  return (
    <label className="gen-field">
      <span className="gen-label">{label}</span>
      <NumberField label={label} min={i.min} max={i.max} value={typeof value === 'number' ? value : value === undefined || value === '' ? null : Number(value)} onChange={(v) => onChange(v ?? undefined)} />
      {hint && <span className="gen-hint">{hint}</span>}
    </label>
  )
}

export function JobLine({ job }: { job: Job }) {
  const m = useT()
  const live = job.state === 'queued' || job.state === 'running'
  const r = job.result as { assets?: string[]; captions?: number; waitingFor?: unknown; waitingForName?: unknown } | null
  // Made while another project was open: it waits in its own, and is added when that one opens.
  const waits = typeof r?.waitingFor === 'string' ? r.waitingFor : null
  const waitsIn = waits && (typeof r?.waitingForName === 'string' && r.waitingForName ? r.waitingForName : waits.split(/[\\/]/).filter(Boolean).at(-1) ?? waits)
  return (
    <div className={`gen-job is-${job.state}`} aria-live="polite">
      {live && <progress value={job.progress} max={1} />}
      {live && <span className="gen-job-log">{job.state === 'queued' ? m.jobs.parts.waiting : howFar(job, m)}</span>}
      {job.state === 'done' && (job.kind === 'generate' || job.kind === 'pipeline') && (
        <span className="gen-job-done">
          {waitsIn ? m.generate.keptInProject(waitsIn) : typeof r?.captions === 'number' ? m.generate.doneCaptions(r.captions) : m.generate.done}
        </span>
      )}
      {job.state === 'failed' && (
        <span className="error-text">
          <JobWhy job={job} />
        </span>
      )}
    </div>
  )
}

/** What a model makes, in the order the list shows. */
const KIND_ORDER = ['image', 'video', 'captions', 'audio']

/** The words under a model's name: installing (with progress), not installed (with size), or how it fits. */
function modelState(x: ModelInfo, jobs: Job[], m: Messages): string {
  const j = jobFor(jobs, x)
  if (j?.kind === 'install-model' && (j.state === 'queued' || j.state === 'running')) return m.generate.installingAt(Math.round(j.progress * 100))
  if (!x.installed) return m.generate.notInstalled(downloadText(x))
  return x.fit === 'fits' ? m.generate.installed : m.generate.fit[x.fit]
}

export function GeneratePanel() {
  const m = useT()
  const { gpu, models: listed } = useModels()
  const models = useMemo(
    // Only installed models: finding and installing them is the model store's job. Object finders make no media
    // (the VFX tab uses them), nor do the detectors that make guides' maps (pose, depth).
    () => listed && listed.filter((x) => x.installed && x.output !== 'objects' && !DETECTOR_OUTPUTS.has(x.output ?? '') && !DETECTOR_OUTPUTS.has(x.kind)).sort((a, b) => (KIND_ORDER.indexOf(a.kind) + 1 || 99) - (KIND_ORDER.indexOf(b.kind) + 1 || 99)),
    [listed],
  )
  const jobs = useStudio((s) => s.jobs)
  // The form lives in the store, so a recipe card can fill it (Change the prompt…).
  const { chosen, values, picked } = useStudio((s) => s.generateForm)
  const patchForm = <K extends keyof GenerateForm>(k: K, f: (v: GenerateForm[K]) => GenerateForm[K]) =>
    useStudio.setState((s) => ({ generateForm: { ...s.generateForm, [k]: f(s.generateForm[k]) } }))
  // A look belongs to one model: another model lets it go.
  const setChosen = (id: string) => useStudio.setState((s) => ({ generateForm: { ...s.generateForm, chosen: id, look: null } }))
  const setValues = (f: (all: GenerateForm['values']) => GenerateForm['values']) => patchForm('values', f)
  const setPicked = (f: (all: GenerateForm['picked']) => GenerateForm['picked']) => patchForm('picked', f)

  const model = models?.find((x) => x.id === chosen) ?? models?.find((x) => x.installed) ?? models?.[0]
  const job = model ? jobFor(jobs, model) : undefined
  // A job that ended shows its line only when this form started it and nothing changed since (a new prompt, another
  // add-on or guide, or another job for the model, Make again included, clears it).
  const ran = useStudio((s) => s.generateRan)
  const form = useStudio((s) => s.generateForm)
  const modelGuides = useStudio((s) => (model ? s.guides[model.id] : undefined))
  const fresh = !!job && !!ran && ran.job === job.id && ran.form === form && ran.guides === modelGuides
  const shownJob = job && (job.state === 'queued' || job.state === 'running' || job.kind !== 'generate' || fresh) ? job : undefined
  const runs = useRuns(model)
  const differs = runs?.differs && Object.keys(runs.differs).length ? runsText(runs.differs) : null
  const busy = job && (job.state === 'queued' || job.state === 'running')
  /** A second press before the core has answered the first is the same press. */
  const asking = useRef(false)
  const vals = useMemo(() => {
    const out: Record<string, unknown> = {}
    for (const i of model?.inputs ?? []) if (i.default !== undefined) out[i.id] = i.default
    return { ...out, ...(model ? values[model.id] : {}) }
  }, [model, values])
  const takesLoras = !!model?.addons?.lora
  // ControlNets and IP-Adapters are used through Guides (plan 2d, Decision 9).
  const takesGuides = !!model?.addons && (model.addons.controlnet || model.addons.ipadapter)
  // The looks (stage 3b): the chosen one, when it is this model's, sets add-ons, guides and some settings itself: the
  // version this project pins (`inUse`), which is what the core runs.
  const entries = useLooks()
  // Techniques (stage 3c): the Model | Technique switch shows once there is one (or a deleted one this project used).
  const techniques = useTechniques()
  const techniqueOn = useStudio((s) => s.techniqueForm.on)
  const switchShown = !!techniques?.length
  const lookId = useStudio((s) => s.generateForm.look ?? null)
  const look = (lookId && entries?.filter(isLook).map(inUse).find((l) => l.id === lookId && l.model === model?.id)) || null
  const { list: installedAddons, failed: addonsFailed, retry: retryAddons } = useInstalledAddons(takesLoras || !!look)
  const { guides: served, failed: guidesFailed, retry: retryGuides } = useGuideAddons(takesGuides ? model?.id : undefined)
  const options = useMemo(() => (model && takesLoras ? fitting(installedAddons, model) : []), [model, takesLoras, installedAddons])
  // A row whose add-on went away (removed, blocked) stays, marked, and holds Generate shut until it is removed.
  const rows = useMemo(() => (model ? (picked[model.id] ?? []) : []), [model, picked])
  const guides = useGuides(takesGuides ? model?.id : undefined)
  const assets = useStudio((s) => s.project?.assets)
  // Why Generate is shut, said next to it (null: it can go): an empty required field, then an add-on row, then a guide.
  // The fields shown: with a look, the settings it sets are its chips instead.
  const shown = (model?.inputs ?? []).filter((i) => !look || !Object.hasOwn(look.defaults, i.id))
  const empty = shown.find((i) => i.required && (vals[i.id] === undefined || String(vals[i.id]).trim() === ''))
  const badGuide = look ? undefined : guides.map((g) => ({ g, p: guideProblem(g, served?.[g.kind], assets) })).find((x) => x.p !== null)
  // The control editor holds pose edits for this model not sent yet: a result must not come from the old map.
  const editing = useStudio((s) => !!model && s.controlEdit?.model === model.id && !!s.controlEdit.dirty)
  const why = !model
    ? null
    : empty
      ? m.generate.why.field(fieldLabel(empty, m))
      : !look && rows.some((r) => rowProblem(r, options.find((o) => o.id === r.id)) !== null)
        ? m.generate.why.addons
        : badGuide?.p
          ? m.generate.why.guide(m.generate.guides.kinds[badGuide.g.kind], problemText(badGuide.p, badGuide.g.kind, m))
          : editing && !look
            ? m.generate.why.editing
            : null
  const ready = !!model && why === null
  // A recipe card filled the form: the prompt takes focus once it shows.
  const focus = useStudio((s) => s.generateFocus)
  useEffect(() => {
    if (!focus || !model) return
    const el = document.getElementById('gen-input-prompt') as HTMLTextAreaElement | null
    // A model with no prompt: the request is dropped (it must not jump at a later one).
    if (!el) return void (!model.inputs.some((i) => i.id === 'prompt') && useStudio.setState({ generateFocus: 0 }))
    el.focus()
    // The caret at the end, to change or add to what is there.
    el.setSelectionRange?.(el.value.length, el.value.length)
    useStudio.setState({ generateFocus: 0 })
  }, [focus, model])

  // The models are not read yet: the list's rows and the form's lines, faint.
  if (!models)
    return (
      <div className="generate">
        <Skeleton kind="rows" count={3} className="gen-skel-models" label={m.loading.models} />
        <Skeleton kind="lines" count={4} className="gen-skel-form" />
      </div>
    )
  const makeWith = switchShown && <TechniqueSwitch />
  if (switchShown && techniqueOn)
    return (
      <div className="generate">
        {makeWith}
        <GenerateTechnique entries={techniques ?? []} models={listed ?? []} />
      </div>
    )
  const browse = (
    <button type="button" className="gen-browse" onClick={openModelStore}>
      {m.modelStore.browse}
    </button>
  )
  if (models.length === 0)
    return (
      <div className="generate">
        {makeWith}
        <EmptyState
          icon="sparkle"
          text={m.generate.noneInstalled}
          action={
            <button type="button" className="primary" onClick={openModelStore}>
              {m.modelStore.browse}
            </button>
          }
        />
      </div>
    )

  const set = (id: string, v: unknown) => model && setValues((all) => ({ ...all, [model.id]: { ...all[model.id], [id]: v } }))
  const generate = () => {
    if (!model || asking.current) return
    asking.current = true
    const answered = () => void (asking.current = false)
    const st = useStudio.getState()
    const asked = { form: st.generateForm, guides: st.guides[model.id] }
    if (look) {
      // What the look sets comes from the core; only the fields shown are sent.
      const sent = Object.fromEntries(Object.entries(vals).filter(([k, v]) => v !== undefined && v !== '' && shown.some((i) => i.id === k)))
      void generateWithLook(look, sent, asked, { addonName: (id) => installedAddons.find((a) => a.id === id)?.name ?? id }).finally(answered)
      return
    }
    const inputs = Object.fromEntries(Object.entries(vals).filter(([, v]) => v !== undefined && v !== ''))
    const uses = [...body(rows), ...guideUses(guides, served)]
    void api
      .post<Job>('/api/generate', { model: model.id, inputs, ...(uses.length ? { addons: uses } : {}), actor: HUMAN })
      .then((j) => useStudio.setState((s) => ({ jobs: s.jobs.some((x) => x.id === j.id) ? s.jobs : [...s.jobs, j], generateRan: { job: j.id, ...asked } })))
      .catch((e) => useStudio.getState().showToast(addonRefusal(e, m)))
      .finally(answered)
  }
  const trigger = (word: string) => {
    const now = String(vals.prompt ?? '')
    if (now.toLowerCase().includes(word.toLowerCase())) return
    set('prompt', now.trim() ? `${now.trimEnd()}, ${word}` : word)
  }

  return (
    <div className="generate">
      {makeWith}
      <div className="gen-top">
        <p className="gen-gpu muted">{gpu ? gpuLine(gpu, m) : m.generate.noGpu}</p>
        {browse}
      </div>
      <div role="radiogroup" aria-label={m.generate.models} className="gen-models">
        {models.map((x) => (
          <label key={x.id} className={x.id === model?.id ? 'gen-model on' : 'gen-model'}>
            <input type="radio" name="gen-model" checked={x.id === model?.id} onChange={() => setChosen(x.id)} />
            <span className="gen-model-name">{x.name}</span>
            <span className="gen-model-kind">{Object.hasOwn(m.generate.kind, x.kind) ? m.generate.kind[x.kind as keyof Messages['generate']['kind']] : x.kind}</span>
            <span className="gen-model-state">
              {modelState(x, jobs, m)}
            </span>
          </label>
        ))}
      </div>
      {/* Looks (stage 3b): shown once there is one, or a deleted one this project used. */}
      {!!entries?.length && <LookPicker entries={entries} chosen={look?.id ?? null} models={listed ?? []} />}
      {model && (
        <section className="gen-form" aria-label={model.name}>
          {(model.summary || Object.hasOwn(m.generate.summary, model.id)) && (
            <p className="gen-summary">{Object.hasOwn(m.generate.summary, model.id) ? m.generate.summary[model.id as keyof Messages['generate']['summary']] : model.summary}</p>
          )}
          {/* The version that runs is not the one installed by choice (FP8 chosen, bf16 from its files fits). */}
          {differs && <p className="gen-runs muted">{runs?.slow ? m.generate.runsSlow(differs) : m.generate.runs(differs)}</p>}
          {(
            <>
              {look && <LookSets look={look} model={model} installed={installedAddons} />}
              {shown.map((i) => (
                <Field key={i.id} i={i} value={vals[i.id]} onChange={(v) => set(i.id, v)} />
              ))}
              {takesLoras && !look && (
                <AddonsBlock
                  options={options}
                  all={installedAddons}
                  failed={addonsFailed}
                  onRetry={retryAddons}
                  rows={rows}
                  onChange={(next) => setPicked((all) => ({ ...all, [model.id]: next }))}
                  onTrigger={model.inputs.some((i) => i.id === 'prompt') ? trigger : undefined}
                />
              )}
              {takesGuides && !look && <GuidesBlock model={model} served={served} failed={guidesFailed} onRetry={retryGuides} models={listed ?? []} />}
              <div className="gen-foot">
                <button type="button" className="primary" disabled={!ready || !!busy} aria-describedby={why && !busy ? 'gen-why' : undefined} onClick={generate}>
                  {m.generate.generate}
                </button>
                {model.addons && (
                  <LicenceBadge
                    label={strictest([
                      labelOf(model.license, model.commercial, model.label),
                      ...(look
                        ? [
                            ...look.addons.flatMap((a) => {
                              const o = installedAddons.find((x) => x.id === a.id)
                              return o ? [addonLabel(o)] : []
                            }),
                            // The guide maps' own licences (a pose from a non-commercial detector).
                            ...look.references.flatMap((r) => (r.control?.label && typeof r.control.label.use === 'string' ? [r.control.label] : [])),
                          ]
                        : [
                            ...rows.flatMap((r) => {
                              const o = options.find((x) => x.id === r.id)
                              return o ? [addonLabel(o)] : []
                            }),
                            ...guideLabels(guides, served, assets),
                          ]),
                    ])}
                  />
                )}
                {why && !busy && (
                  <span id="gen-why" className="gen-hint gen-why">
                    {why}
                  </span>
                )}
              </div>
            </>
          )}
          {shownJob && <JobLine job={shownJob} />}
        </section>
      )}
    </div>
  )
}

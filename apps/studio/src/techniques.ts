// Techniques in the studio (model engine stage 3c, Decision 9; crates/ovs-core/src/techniques/): a pipeline's code
// kept per user under a name, with a form of its inputs, the models and add-ons it uses, versions kept and pinned per
// project like looks. `GET /api/techniques` lists them with this project's pin (`updateAvailable`, `familyChanged`,
// `pinned`: the pinned older version) and what is missing; Generate › Technique runs one (`POST /{id}/run`), Update
// moves the pin, Save as technique… keeps a pipeline card, Settings › Models renames and deletes them.
import { useEffect } from 'react'
import { api, ApiError } from './api'
import { plainError } from './errors'
import { addJob } from './controls'
import { t, type Messages } from './i18n'
import { formats } from './i18n/format'
import { HUMAN, madeBy, TECHNIQUES_EVENT, useStudio, type Job, type ToastAbout } from './store'
import { askConfirm } from './ui/ConfirmDialog'
import { addonRefusal } from './panels/AddonStore'
import { openAddonStore } from './panels/ModelStore'
import type { ModelInput } from './panels/GeneratePanel'
import { openLibrary } from './workspace/state'

/** Something a technique uses that is not installed here; `verified`: OVS can install it by itself. */
export type Missing = { id: string; kind: 'model' | 'addon'; name: string; verified: boolean }
export type TechniquePin = { version: number; models: Record<string, { familyVersion?: string; variants?: Record<string, string> }> }
/** One version's record. */
export type TechniqueRecord = {
  id: string
  name: string
  version: number
  description?: string
  inputs: ModelInput[]
  models: string[]
  addons: string[]
  preview?: string
  missing: Missing[]
  at?: number
}
/** A technique's newest version as listed, with this project's pin; `pinned`: the version the project pins when it is
 *  an older one still kept (what its runs use). */
export type Technique = TechniqueRecord & {
  versions: number[]
  pinned?: TechniqueRecord
  pin: TechniquePin | null
  updateAvailable: boolean
  familyChanged: boolean
}
/** A technique this project pinned that was deleted since; `name` its last name, when the core kept it. */
export type DeletedTechnique = { id: string; name?: string; deleted: true; pin: TechniquePin | null }
export type TechniqueEntry = Technique | DeletedTechnique
/** What `POST /api/techniques/{id}/run` says of the technique beside the job. */
export type TechniqueRun = {
  id: string
  version: number
  pins?: boolean
  note?: string
  without?: string[]
  /** Per model, the parts that ran on another version than the pin's. */
  notExact?: Record<string, Record<string, string>>
  familyChanged?: boolean
}

export const isTechnique = (e: TechniqueEntry): e is Technique => !(e as DeletedTechnique).deleted

/** The label the core makes from an input's key when it makes a form from a card ("negative_prompt" → "Negative
 *  prompt"; techniques/mod.rs `label_of`). */
export function keyLabel(id: string): string {
  const words = id.replace(/[_-]/g, ' ').trim()
  return words ? words[0]!.toUpperCase() + words.slice(1) : id
}

/** An input's label in a technique's form: one OVS made from a known key reads in the user's language; a label an
 *  agent or a person wrote is shown as written. */
export function techniqueLabel(i: ModelInput, m: Messages): string {
  if (i.label !== keyLabel(i.id)) return i.label
  if (Object.hasOwn(m.techniques.field, i.id)) return m.techniques.field[i.id as keyof Messages['techniques']['field']]
  if (Object.hasOwn(m.generate.field, i.id)) return m.generate.field[i.id as keyof Messages['generate']['field']]
  return i.label
}

/** The technique as this project's runs use it: the pinned version's record when the project pins an older one (the
 *  newest's version list, pin and Update line stay); else the newest. */
export function inUse(x: Technique): Technique {
  const p = x.pinned
  if (!p) return x
  return { ...x, version: p.version, description: p.description, inputs: p.inputs, models: p.models, addons: p.addons, missing: p.missing, preview: p.preview ?? x.preview }
}
/** The version the newest is: `inUse` keeps the pinned one's number in `version`. */
export const newest = (x: Technique): number => Math.max(x.version, ...x.versions)

const isObj = (v: unknown): v is Record<string, unknown> => !!v && typeof v === 'object' && !Array.isArray(v)
const ids = (v: unknown): string[] => (Array.isArray(v) ? v.filter((x): x is string => typeof x === 'string') : [])
const TYPES = ['text', 'choice', 'integer', 'number', 'asset']

/** A version's record, every field checked (null: malformed). */
function readRecord(v: Record<string, unknown>): TechniqueRecord | null {
  if (typeof v.id !== 'string' || typeof v.name !== 'string' || typeof v.version !== 'number') return null
  const inputs = (Array.isArray(v.inputs) ? v.inputs : []).filter(
    (i): i is ModelInput => isObj(i) && typeof i.id === 'string' && typeof i.label === 'string' && TYPES.includes(i.type as string),
  )
  const missing = (Array.isArray(v.missing) ? v.missing : []).filter(
    (x): x is Missing => isObj(x) && typeof x.id === 'string' && (x.kind === 'model' || x.kind === 'addon') && typeof x.name === 'string',
  )
  return {
    id: v.id,
    name: v.name,
    version: v.version,
    ...(typeof v.description === 'string' && v.description ? { description: v.description } : {}),
    inputs,
    models: ids(v.models),
    addons: ids(v.addons),
    ...(typeof v.preview === 'string' ? { preview: v.preview } : {}),
    missing: missing.map((x) => ({ ...x, verified: x.verified === true })),
    ...(typeof v.at === 'number' ? { at: v.at } : {}),
  }
}

/** An entry as listed, every field checked: a malformed one is left out, never breaks the view. */
export function readEntry(v: unknown): TechniqueEntry[] {
  if (!isObj(v) || typeof v.id !== 'string') return []
  const pin = isObj(v.pin) && typeof v.pin.version === 'number' ? ({ version: v.pin.version, models: isObj(v.pin.models) ? v.pin.models : {} } as TechniquePin) : null
  if (v.deleted === true) return [{ id: v.id, ...(typeof v.name === 'string' && v.name ? { name: v.name } : {}), deleted: true, pin }]
  const rec = readRecord(v)
  if (!rec) return []
  const pinned = isObj(v.pinned) ? readRecord(v.pinned) : null
  return [
    {
      ...rec,
      ...(pinned && pinned.id === rec.id && pinned.version !== rec.version ? { pinned } : {}),
      versions: Array.isArray(v.versions) ? v.versions.filter((n): n is number => typeof n === 'number') : [rec.version],
      pin,
      updateAvailable: v.updateAvailable === true,
      familyChanged: v.familyChanged === true,
    },
  ]
}

let readSeq = 0
/** Reads the techniques again (the newest answer wins); a failed read keeps what was there (or none). */
export async function loadTechniques(): Promise<void> {
  const seq = ++readSeq
  try {
    const r = await api.get<unknown>('/api/techniques')
    if (seq === readSeq) useStudio.setState({ techniques: Array.isArray(r) ? r.flatMap(readEntry) : [] })
  } catch {
    if (seq === readSeq && useStudio.getState().techniques === null) useStudio.setState({ techniques: [] })
  }
}

/** The techniques, read when shown, when another project opens, when this project's pins change (a first run, Update,
 *  an undo, the agent), when an install of a model or an add-on ends (what is missing changes; the core sends no
 *  `techniques` event for it), when the core says they changed (saved, renamed or removed anywhere) and when the window
 *  comes back to the front. */
export function useTechniques(): TechniqueEntry[] | null {
  const list = useStudio((s) => s.techniques)
  const dir = useStudio((s) => s.dir)
  const pins = useStudio((s) => (s.project as { techniquePins?: unknown } | null)?.techniquePins)
  const installed = useStudio((s) => s.jobs.filter((j) => INSTALLS.includes(j.kind) && (j.state === 'done' || j.state === 'failed')).length)
  useEffect(() => {
    void loadTechniques()
  }, [dir, pins, installed])
  useEffect(watchTechniques, [])
  return list
}

/** The jobs whose end can change what a technique is missing (as `useModels` reads the models again). */
const INSTALLS = ['install-model', 'install-addon', 'agent-model']

// One read per change however many places show the techniques: the listeners are added while any is shown.
let shown = 0
const readAgain = () => void loadTechniques()
function watchTechniques(): () => void {
  if (shown++ === 0) {
    window.addEventListener(TECHNIQUES_EVENT, readAgain)
    window.addEventListener('focus', readAgain)
  }
  return () => {
    if (--shown === 0) {
      window.removeEventListener(TECHNIQUES_EVENT, readAgain)
      window.removeEventListener('focus', readAgain)
    }
  }
}

/** A technique's preview picture: fetched with the API token, as add-on previews are. */
export const pictureRoute = (technique: string, file: string) => `/api/techniques/${encodeURIComponent(technique)}/picture/${encodeURIComponent(file)}`

/** One version's code (`GET /{id}/code?version=n`). */
export async function readCode(technique: string, version: number): Promise<string> {
  const r = await api.get<{ code?: unknown }>(`/api/techniques/${encodeURIComponent(technique)}/code?version=${version}`)
  return typeof r?.code === 'string' ? r.code : ''
}

const toast = (s: string, about?: ToastAbout) => useStudio.getState().showToast(s, about)

/** Installs what a technique uses: a model OVS verified straight away (its size was on the button), anything else in
 *  the library, found by its name. */
export async function installMissing(x: Missing): Promise<void> {
  if (x.kind === 'addon' || !x.verified) return void openAddonStore({ view: x.kind === 'addon' ? 'addons' : 'models', q: x.name })
  try {
    addJob(await api.post<Job>(`/api/models/${encodeURIComponent(x.id)}/install`, {}))
  } catch (e) {
    toast(addonRefusal(e, t()))
    openAddonStore({ view: 'models', q: x.name })
  }
}

/** A refusal of a technique's run, Update or Make again, in the user's language. */
export function techniqueRefusal(e: unknown, x: { name: string; inputs?: ModelInput[] }, m: Messages = t()): string {
  if (!(e instanceof ApiError)) return addonRefusal(e, m)
  const f = e.error as { code: string; whyCode?: string; version?: number; input?: string; missing?: unknown; model?: string; modelName?: string }
  const r = m.techniques.refusal
  switch (f.code) {
    case 'TechniqueNotFound':
      return r.notFound(x.name)
    case 'TechniqueDeleted':
      return r.deleted(x.name)
    case 'TechniqueCodeMissing':
      return r.codeMissing(x.name, f.version ?? 0)
    case 'TechniqueNotPinned':
      return r.notPinned(x.name)
    case 'TechniqueNeedsModels': {
      const list = (Array.isArray(f.missing) ? f.missing : []).flatMap((y) => (isObj(y) && typeof y.name === 'string' ? [y.name] : []))
      return r.needsModels(x.name, formats().list(list), list.length)
    }
    case 'MissingInput': {
      const i = x.inputs?.find((y) => y.id === f.input)
      const label = i ? (Object.hasOwn(m.generate.field, i.id) ? m.generate.field[i.id as keyof Messages['generate']['field']] : i.label) : (f.input ?? '')
      return r.missingInput(label)
    }
    case 'UnknownAsset':
      return r.unknownAsset
    case 'CardInvalid':
      return r.cardInvalid
    case 'ModelNotInstalled':
      return m.recipe.refusal.modelNotInstalled(f.modelName ?? f.model ?? '')
  }
  return addonRefusal(e, m)
}

/** The toast of a technique's result: what it was made with, then what the core noted. */
export function resultToast(name: string, info: TechniqueRun, m: Messages = t(), modelName: (id: string) => string = (id) => id): string {
  const n = m.techniques.notes
  const parts = [m.techniques.made(name, info.version)]
  if (info.pins) parts.push(n.pinned(info.version))
  if (info.note === 'pinnedVersionGone') parts.push(n.versionGone)
  if (info.without?.length) parts.push(n.without(formats().list(info.without)))
  const notExact = Object.entries(info.notExact ?? {}).flatMap(([model, parts]) => Object.entries(isObj(parts) ? parts : {}).map(([part, v]) => `${modelName(model)} ${part} ${String(v)}`))
  if (notExact.length) parts.push(n.notExact(formats().list(notExact)))
  if (info.familyChanged) parts.push(n.familyChanged)
  return parts.join(' ')
}

// --- Runs: a toast when each ends --------------------------------------------------------------------------------------

const ENDED = ['done', 'failed', 'cancelled']
const waiting = new Map<string, (j: Job) => void>()
let watching = false
function checkEnded(): void {
  for (const [id, f] of [...waiting]) {
    const j = useStudio.getState().jobs.find((x) => x.id === id)
    if (j && ENDED.includes(j.state)) {
      waiting.delete(id)
      f(j)
    }
  }
}
function whenEnded(id: string, f: (j: Job) => void): void {
  waiting.set(id, f)
  if (!watching) {
    watching = true
    useStudio.subscribe((s, prev) => {
      if (s.jobs !== prev.jobs && waiting.size) checkEnded()
    })
  }
  checkEnded()
}

/** Runs a technique (`POST /api/techniques/{id}/run {inputs}`): the core runs the version this project pins (the
 *  newest on a first run, which pins it). Add-ons it uses that are gone ask to go on without them (`withoutMissing`);
 *  a model that is gone is said (Uses offers its install). */
export async function runTechnique(x: Technique, inputs: Record<string, unknown>, opts: { withoutMissing?: boolean; modelName?: (id: string) => string } = {}): Promise<void> {
  const m = t()
  try {
    const r = await api.post<Job & { technique?: TechniqueRun }>(`/api/techniques/${encodeURIComponent(x.id)}/run`, {
      inputs,
      ...(opts.withoutMissing ? { withoutMissing: true } : {}),
      actor: HUMAN,
    })
    const { technique: info, ...job } = r
    addJob(job)
    useStudio.setState((s) => ({ techniqueForm: { ...s.techniqueForm, ran: { job: job.id, technique: x.id } } }))
    whenEnded(job.id, (j) => {
      if (j.state === 'done') toast(resultToast(x.name, info ?? { id: x.id, version: x.version }, t(), opts.modelName), { assets: madeBy(j) })
    })
  } catch (e) {
    const f = e instanceof ApiError ? (e.error as { code: string; missing?: unknown }) : null
    if (f?.code === 'TechniqueNeedsModels' && !opts.withoutMissing) {
      const missing = (Array.isArray(f.missing) ? f.missing : []).filter((y): y is Missing => isObj(y) && typeof y.name === 'string')
      // Only add-ons gone: the core can run without them.
      if (missing.length && missing.every((y) => y.kind === 'addon')) {
        const list = formats().list(missing.map((y) => y.name))
        if (await askConfirm(m.techniques.addonMissingAsk(x.name, list), m.techniques.runWithout(list))) return runTechnique(x, inputs, { ...opts, withoutMissing: true })
        return
      }
    }
    toast(techniqueRefusal(e, x, m))
  }
}

/** Update: this project's pin moves to the newest version (new runs only; results keep their cards). */
export async function updateTechnique(x: Technique): Promise<void> {
  const m = t()
  try {
    const r = await api.post<{ version?: number; pin?: { version?: number } }>(`/api/techniques/${encodeURIComponent(x.id)}/update`, { actor: HUMAN })
    const version = r?.pin?.version ?? r?.version ?? newest(x)
    toast(m.techniques.updated(x.name, version), { pin: { technique: x.id, version } })
  } catch (e) {
    toast(techniqueRefusal(e, x, m))
  }
  await loadTechniques()
}

/** Save as technique…: asks for the name (SaveTechniqueDialog). */
export const openSaveTechnique = (asset: string): void => useStudio.setState({ saveTechnique: { asset } })

/** Saves the pipeline card of `asset` as technique `name` (`overwrite`: as the next version of the one of that name). */
export async function saveTechnique(
  asset: string,
  name: string,
  description: string,
  overwrite = false,
): Promise<{ saved: { name: string } } | { exists: { name: string; version: number; description?: string } } | { error: string }> {
  const m = t()
  try {
    // A new version gets the description as the dialog shows it (it starts from the version before's): even cleared.
    const r = await api.post<unknown>('/api/techniques', { from: { asset }, name, ...(description || overwrite ? { description } : {}), ...(overwrite ? { overwrite: true } : {}), actor: HUMAN })
    void loadTechniques()
    return { saved: { name: isObj(r) && typeof r.name === 'string' ? r.name : name } }
  } catch (e) {
    if (!(e instanceof ApiError)) return { error: m.techniques.saveFailed(plainError(e, m)) }
    const f = e.error as { code: string; whyCode?: string; name?: string; version?: number; description?: string }
    if (f.code === 'TechniqueExists')
      return { exists: { name: f.name ?? name, version: typeof f.version === 'number' ? f.version : 1, ...(typeof f.description === 'string' ? { description: f.description } : {}) } }
    if (f.code === 'CardInvalid') return { error: m.techniques.refusal.cardInvalid }
    if (f.code === 'NoRecipe' && f.whyCode && Object.hasOwn(m.recipe.why, f.whyCode)) return { error: m.recipe.why[f.whyCode as keyof Messages['recipe']['why']] }
    return { error: m.techniques.saveFailed(plainError(e, m)) }
  }
}

/** Deletes a technique (only the user does; it asks first). A Technique view that had it chosen lets it go. */
export async function deleteTechnique(x: Technique): Promise<void> {
  const m = t().techniques
  if (!(await askConfirm(m.deleteAsk(x.name), m.delete, undefined, true))) return
  try {
    await api.delete(`/api/techniques/${encodeURIComponent(x.id)}`, { actor: HUMAN })
    useStudio.setState((s) => (s.techniqueForm.chosen === x.id ? { techniqueForm: { ...s.techniqueForm, chosen: null } } : {}))
    toast(m.deleted(x.name))
  } catch (e) {
    toast(plainError(e, t()))
  }
  await loadTechniques()
}

/** Renames a technique (its name only). Null when done; else why not, in words. */
export async function renameTechnique(x: Technique, name: string): Promise<string | null> {
  const m = t().techniques
  try {
    await api.post(`/api/techniques/${encodeURIComponent(x.id)}/rename`, { name, actor: HUMAN })
    await loadTechniques()
    return null
  } catch (e) {
    if (e instanceof ApiError && e.error.code === 'TechniqueExists') return m.renameExists((e.error as { name?: string }).name ?? name)
    return plainError(e, t())
  }
}

/** Change the inputs… of a technique's result: Generate › Technique with it chosen and the card's inputs in the form
 *  (assets by id; the seed left out, so the result is new). It runs the version this project pins. */
export async function changeInputs(card: { technique?: { id: string }; inputs?: Record<string, unknown>; modelName: string }): Promise<void> {
  if (!card.technique) return
  if (useStudio.getState().techniques === null) await loadTechniques()
  const x = useStudio.getState().techniques?.filter(isTechnique).find((y) => y.id === card.technique!.id)
  if (!x) return toast(t().techniques.changeGone(card.modelName))
  const { seed: _seed, ...rest } = card.inputs ?? {}
  const values = Object.fromEntries(Object.entries(rest).map(([k, v]) => [k, isObj(v) && typeof v.asset === 'string' && Object.keys(v).length === 1 ? v.asset : v]))
  useStudio.setState((s) => ({
    techniqueForm: { ...s.techniqueForm, on: true, chosen: x.id, values: { ...s.techniqueForm.values, [x.id]: values } },
  }))
  openLibrary('generate')
}

// Looks in the studio (model engine stage 3b, Decision 7; crates/ovs-core/src/looks/): a named set of ingredients (a
// model, add-ons with strengths, a style joined to the prompt, reference pictures, settings) kept per user and pinned
// per project. `GET /api/looks` lists them with this project's pin (`updateAvailable`, `familyChanged`) and the
// deleted looks it still pins; the Generate tab chooses one (`POST /api/generate {look}`), Update moves the pin, Save
// as look… keeps a card's ingredients, Settings › Models deletes one.
import { useEffect } from 'react'
import type { Asset } from '@ovs/project'
import { api, ApiError } from './api'
import { plainError } from './errors'
import { addJob, GUIDE_KINDS, setGuides } from './controls'
import { t, type Messages } from './i18n'
import { formats } from './i18n/format'
import { HUMAN, LOOKS_EVENT, madeBy, useStudio, type Guide, type GuideKind, type Job, type LoraRow, type ToastAbout } from './store'
import { askConfirm } from './ui/ConfirmDialog'
import { addonRefusal, type InstalledAddon } from './panels/AddonStore'
import { openAddonStore } from './panels/ModelStore'
import type { ModelInfo } from './panels/GeneratePanel'
import { startStrength } from './panels/GenerateGuides'
import type { Label } from './ui/LicenceBadge'

export type LookAddon = { id: string; strength: number; mode?: string; start?: number; end?: number }
/** A reference picture in the look's folder: a ControlNet's map (`control`, with the map's kind) or an IP-Adapter's
 *  picture (`reference`), for the add-on it guides. */
export type LookRef = { file: string; kind: 'reference' | 'control'; addon?: string; control?: { kind?: string; label?: Label } }
export type LookPin = { version: number; familyVersion?: string; variants?: Record<string, string> }
/** One version's ingredients. */
export type LookRecord = {
  id: string
  name: string
  version: number
  model: string
  addons: LookAddon[]
  style: { before?: string; after?: string }
  references: LookRef[]
  defaults: Record<string, unknown>
  preview?: string
  at?: number
}
/** A look's newest version as `GET /api/looks` lists it, with this project's pin; `pinned`: the version the project
 *  pins when it is an older one still kept (what its generations use). */
export type Look = LookRecord & {
  versions: number[]
  pinned?: LookRecord
  pin: LookPin | null
  updateAvailable: boolean
  familyChanged: boolean
}
/** A look this project pinned that was deleted since. */
export type DeletedLook = { id: string; deleted: true; pin: LookPin | null }
export type LookEntry = Look | DeletedLook
/** What `POST /api/generate {look}` says of the look beside the job. */
export type LookRun = {
  id: string
  version: number
  pins?: boolean
  note?: string
  without?: string[]
  notExact?: Record<string, string>
  familyChanged?: boolean
  droppedDefaults?: string[]
  notes?: string[]
}

export const isLook = (e: LookEntry): e is Look => !(e as DeletedLook).deleted

/** The look as this project's generations use it: the pinned version's ingredients when the project pins an older one
 *  (the newest's version, pin and Update line stay); else the newest. */
export function inUse(l: Look): Look {
  const p = l.pinned
  if (!p) return l
  return { ...l, model: p.model, addons: p.addons, style: p.style, references: p.references, defaults: p.defaults, preview: p.preview ?? l.preview }
}

const isObj = (v: unknown): v is Record<string, unknown> => !!v && typeof v === 'object' && !Array.isArray(v)
/** A version's record, every field checked (null: malformed). */
function readRecord(v: Record<string, unknown>): LookRecord | null {
  if (typeof v.id !== 'string' || typeof v.name !== 'string' || typeof v.model !== 'string' || typeof v.version !== 'number') return null
  const addons = (Array.isArray(v.addons) ? v.addons : []).filter((a): a is LookAddon => isObj(a) && typeof a.id === 'string' && typeof a.strength === 'number')
  // A reference no add-on takes is never used by a generation (a look saved before the core refused them): it is not
  // shown as a guide, and Change leaves it, so what the look shows is what it runs.
  const references = (Array.isArray(v.references) ? v.references : []).filter(
    (r): r is LookRef => isObj(r) && typeof r.file === 'string' && (r.kind === 'reference' || r.kind === 'control') && typeof r.addon === 'string',
  )
  const style = isObj(v.style) ? { ...(typeof v.style.before === 'string' ? { before: v.style.before } : {}), ...(typeof v.style.after === 'string' ? { after: v.style.after } : {}) } : {}
  return {
    id: v.id,
    name: v.name,
    version: v.version,
    model: v.model,
    addons,
    style,
    references,
    defaults: isObj(v.defaults) ? v.defaults : {},
    ...(typeof v.preview === 'string' ? { preview: v.preview } : {}),
    ...(typeof v.at === 'number' ? { at: v.at } : {}),
  }
}

/** An entry as listed, every field checked: a malformed one is left out, never breaks the picker. */
function readEntry(v: unknown): LookEntry[] {
  if (!isObj(v) || typeof v.id !== 'string') return []
  const pin = isObj(v.pin) && typeof v.pin.version === 'number' ? (v.pin as LookPin) : null
  if (v.deleted === true) return [{ id: v.id, deleted: true, pin }]
  const rec = readRecord(v)
  if (!rec) return []
  const pinned = isObj(v.pinned) ? readRecord(v.pinned) : null
  return [
    {
      ...rec,
      ...(pinned && pinned.id === rec.id ? { pinned } : {}),
      versions: Array.isArray(v.versions) ? v.versions.filter((n): n is number => typeof n === 'number') : [rec.version],
      pin,
      updateAvailable: v.updateAvailable === true,
      familyChanged: v.familyChanged === true,
    },
  ]
}

let readSeq = 0
/** Reads the looks again (the newest answer wins); a failed read keeps what was there (or none). */
export async function loadLooks(): Promise<void> {
  const seq = ++readSeq
  try {
    const r = await api.get<unknown>('/api/looks')
    if (seq === readSeq) useStudio.setState({ looks: Array.isArray(r) ? r.flatMap(readEntry) : [] })
  } catch {
    if (seq === readSeq && useStudio.getState().looks === null) useStudio.setState({ looks: [] })
  }
}

/** The looks, read when shown, when another project opens, when this project's pins change (a first generation
 *  with a look, Update, an undo, the agent), when the core says the looks changed (saved, renamed or removed anywhere)
 *  and when the window comes back to the front. */
export function useLooks(): LookEntry[] | null {
  const looks = useStudio((s) => s.looks)
  const dir = useStudio((s) => s.dir)
  const pins = useStudio((s) => (s.project as { lookPins?: unknown } | null)?.lookPins)
  useEffect(() => {
    void loadLooks()
  }, [dir, pins])
  useEffect(watchLooks, [])
  return looks
}

// One read per change however many places show the looks: the listeners are added while any is shown.
let shown = 0
const readAgain = () => void loadLooks()
function watchLooks(): () => void {
  if (shown++ === 0) {
    window.addEventListener(LOOKS_EVENT, readAgain)
    window.addEventListener('focus', readAgain)
  }
  return () => {
    if (--shown === 0) {
      window.removeEventListener(LOOKS_EVENT, readAgain)
      window.removeEventListener('focus', readAgain)
    }
  }
}

/** A picture of a look (its preview or a reference): fetched with the API token, as add-on previews are. */
export const pictureRoute = (look: string, file: string) => `/api/looks/${encodeURIComponent(look)}/picture/${encodeURIComponent(file)}`

const toast = (s: string, about?: ToastAbout) => useStudio.getState().showToast(s, about)
const openLibrary = (q: string) => openAddonStore({ view: 'models', q })

/** Chooses a look in the Generate tab (null: None): its model is chosen with it. A look whose model is not installed
 *  offers the model library; one whose model this OVS does not know says so. */
export async function chooseLook(look: Look | null, models: ModelInfo[]): Promise<void> {
  if (!look) return useStudio.setState((s) => ({ generateForm: { ...s.generateForm, look: null } }))
  const m = t().looks
  const model = models.find((x) => x.id === look.model)
  if (!model) return toast(m.refusal.modelUnavailable(look.name))
  if (!model.installed) {
    if (await askConfirm(m.modelMissingAsk(look.name, model.name), m.openLibrary)) openLibrary(model.name)
    return
  }
  useStudio.setState((s) => ({ generateForm: { ...s.generateForm, chosen: look.model, look: look.id } }))
}

/** The kind of guide a reference is in the Generate form, or null when it cannot be told. */
export function refGuideKind(r: LookRef): GuideKind | null {
  if (r.kind === 'reference') return 'reference'
  const k = r.control?.kind
  return GUIDE_KINDS.includes(k as GuideKind) ? (k as GuideKind) : null
}

/** The project's copy of a reference picture (imported by an earlier generation with the look), if there is one. */
function refAsset(look: Look, r: LookRef, assets: Record<string, Asset> | undefined): Asset | undefined {
  return Object.values(assets ?? {}).find((a) => {
    const ref = (a.meta as { lookRef?: { look?: string; file?: string } } | undefined)?.lookRef
    return !a.missing && a.kind === 'image' && ref?.look === look.id && ref.file === r.file
  })
}

/** The add-ons of a look that are LoRAs (no reference picture guides them, and not installed as anything else). */
export function lookLoras(look: Look, installed: InstalledAddon[]): LookAddon[] {
  const guided = new Set(look.references.flatMap((r) => (r.addon ? [r.addon] : [])))
  return look.addons.filter((a) => !guided.has(a.id) && (installed.find((x) => x.id === a.id)?.kind ?? 'lora') === 'lora')
}

/** Joins a look's style around the prompt as the core does (Decision 2): each part trimmed, one space between; the
 *  prompt's own spacing inside is kept. */
export const joinStyle = (style: Look['style'], prompt: string): string =>
  [style.before, prompt, style.after]
    .map((s) => (s ?? '').trim())
    .filter(Boolean)
    .join(' ')

let keySeq = 0
const guideKey = () => `l${Date.now().toString(36)}${(keySeq++).toString(36)}`

/** Change: the look's settings, LoRAs, guides and style go into the normal fields and the look is let go, so the next
 *  picture is a generation without it. A reference picture not yet in this project (no generation with the look has
 *  brought it in) is left out, and a toast says so. */
export async function detachLook(look: Look, installed: InstalledAddon[]): Promise<void> {
  const st = useStudio.getState()
  const m = t()
  const editing = st.controlEdit
  if (editing?.dirty && editing.model === look.model) {
    if (!(await askConfirm(m.control.discard, m.control.discardOk, m.control.keepEditing, true))) return
    useStudio.setState({ controlEdit: null })
  }
  const assets = st.project?.assets
  const rows: LoraRow[] = lookLoras(look, installed).map((a) => {
    const name = installed.find((x) => x.id === a.id)?.name
    return { id: a.id, ...(name ? { name } : {}), strength: a.strength }
  })
  const guides: Guide[] = []
  const left: string[] = []
  for (const r of look.references) {
    const kind = refGuideKind(r)
    const asset = kind ? refAsset(look, r, assets) : undefined
    if (!kind || !asset) {
      left.push(m.looks.refKinds[kind ?? r.control?.kind ?? r.kind] ?? r.kind)
      continue
    }
    const a = look.addons.find((x) => x.id === r.addon)
    const control = kind !== 'reference'
    guides.push({
      key: guideKey(),
      kind,
      ...(control ? { source: 'map' as const } : { source: 'asset' as const, asset: asset.id }),
      map: asset.id,
      strength: a?.strength ?? startStrength(kind),
      start: control ? (a?.start ?? 0) : null,
      end: control ? (a?.end ?? 1) : null,
    })
  }
  setGuides(look.model, guides)
  useStudio.setState((s) => {
    const now = s.generateForm.values[look.model] ?? {}
    const prompt = joinStyle(look.style, typeof now.prompt === 'string' ? now.prompt : '')
    return {
      generateForm: {
        ...s.generateForm,
        chosen: look.model,
        look: null,
        values: { ...s.generateForm.values, [look.model]: { ...now, ...look.defaults, ...(prompt ? { prompt } : {}) } },
        picked: { ...s.generateForm.picked, [look.model]: rows },
      },
    }
  })
  if (left.length) toast(m.looks.refMissing(left))
}

/** A refusal of a generation with a look, or of its Update, in the user's language. */
export function lookRefusal(e: unknown, look: string, m: Messages = t()): string {
  if (!(e instanceof ApiError)) return addonRefusal(e, m)
  const f = e.error as { code: string; whyCode?: string; model?: string; modelName?: string }
  const r = m.looks.refusal
  switch (f.code) {
    case 'LookNotFound':
      return r.lookNotFound(look)
    case 'LookDeleted':
      return r.lookDeleted(look)
    case 'LookOtherModel':
      return r.lookOtherModel(look, f.modelName ?? f.model ?? '')
    case 'LookPictureMissing':
      return r.lookPictureMissing(look)
    case 'LookNotPinned':
      return r.lookNotPinned(look)
    case 'ModelNotInstalled':
      return f.whyCode === 'modelUnavailable' ? r.modelUnavailable(look) : m.recipe.refusal.modelNotInstalled(f.modelName ?? f.model ?? '')
  }
  return addonRefusal(e, m)
}

/** A model's setting by its name in the forms, else its id in quotes. */
const settingName = (id: string, m: Messages): string => ({ ...m.techniques.field, ...m.generate.field })[id as keyof Messages['techniques']['field']] ?? formats().quote(id)

/** The toast of a picture made with a look: what it was made with, then what the core noted. */
export function resultToast(name: string, info: LookRun, m: Messages = t()): string {
  const n = m.looks.notes
  const parts = [m.looks.made(name, info.version)]
  if (info.pins) parts.push(n.pinned(info.version))
  if (info.note === 'pinnedVersionGone') parts.push(n.versionGone)
  if (info.without?.length) parts.push(n.without(formats().list(info.without)))
  const notExact = Object.entries(info.notExact ?? {})
  if (notExact.length) parts.push(n.notExact(formats().list(notExact.map(([part, v]) => `${part} ${v}`))))
  if (info.familyChanged) parts.push(n.familyChanged)
  // The core's `notes` are English; what they say (settings the model no longer takes) is said from `droppedDefaults`.
  if (info.droppedDefaults?.length) parts.push(n.droppedDefaults(formats().list(info.droppedDefaults.map((id) => settingName(id, m)))))
  return parts.join(' ')
}

// --- Jobs started with a look: a toast when each ends ---------------------------------------------------------------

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

/** Generates with a look (`POST /api/generate {look, inputs}`): the look's model, add-ons, references, settings and
 *  style come from the core. An add-on of the look that is gone asks to go on without it (`withoutMissing`); a model
 *  that is not installed offers the model library. `ran`: the form as it was, for the Generate line. */
export async function generateWithLook(
  look: Look,
  inputs: Record<string, unknown>,
  ran: { form: unknown; guides: unknown },
  opts: { withoutMissing?: boolean; addonName?: (id: string) => string } = {},
): Promise<void> {
  const m = t()
  try {
    const r = await api.post<Job & { look?: LookRun }>('/api/generate', { look: look.id, inputs, ...(opts.withoutMissing ? { withoutMissing: true } : {}), actor: HUMAN })
    const { look: info, ...job } = r
    addJob(job)
    useStudio.setState({ generateRan: { job: job.id, ...(ran as { form: never; guides: never }) } })
    whenEnded(job.id, (j) => {
      if (j.state === 'done') toast(resultToast(look.name, info ?? { id: look.id, version: look.version }), { assets: madeBy(j) })
    })
  } catch (e) {
    const f = e instanceof ApiError ? (e.error as { code: string; whyCode?: string; addon?: string; installed?: boolean; model?: string; modelName?: string }) : null
    if (f?.code === 'LookAddonMissing' && f.addon) {
      const name = opts.addonName?.(f.addon) ?? f.addon
      if (await askConfirm(m.looks.addonMissingAsk(name, look.name, !!f.installed), m.looks.runWithout)) return generateWithLook(look, inputs, ran, { ...opts, withoutMissing: true })
      return
    }
    if (f?.code === 'ModelNotInstalled' && f.whyCode === 'modelNotInstalled') {
      const model = f.modelName ?? f.model ?? look.model
      if (await askConfirm(m.looks.modelMissingAsk(look.name, model), m.looks.openLibrary)) openLibrary(model)
      return
    }
    toast(lookRefusal(e, look.name, m))
  }
}

/** Update: this project's pin moves to the look's newest version (new generations only; pictures keep their cards). */
export async function updateLook(look: Look): Promise<void> {
  const m = t()
  try {
    const l = await api.post<{ version?: number }>(`/api/looks/${encodeURIComponent(look.id)}/update`, { actor: HUMAN })
    toast(m.looks.updated(look.name, l?.version ?? look.version))
  } catch (e) {
    toast(lookRefusal(e, look.name, m))
  }
  await loadLooks()
}

/** Save as look…: asks for the name (SaveLookDialog). */
export const openSaveLook = (asset: string): void => useStudio.setState({ saveLook: { asset } })

/** Saves the card of `asset` as look `name` (`overwrite`: as the next version of the look of that name). */
export async function saveLook(asset: string, name: string, overwrite = false): Promise<{ saved: Look } | { exists: { name: string; version: number } } | { error: string }> {
  const m = t()
  try {
    const l = await api.post<unknown>('/api/looks', { from: { asset }, name, ...(overwrite ? { overwrite: true } : {}), actor: HUMAN })
    void loadLooks()
    const got = readEntry(l)[0]
    return { saved: got && isLook(got) ? got : ({ id: '', name, version: 1 } as Look) }
  } catch (e) {
    if (!(e instanceof ApiError)) return { error: m.looks.saveFailed(plainError(e, m)) }
    const f = e.error as { code: string; whyCode?: string; name?: string; version?: number }
    if (f.code === 'LookExists') return { exists: { name: f.name ?? name, version: typeof f.version === 'number' ? f.version : 1 } }
    if (f.code === 'GuideMissing') return { error: m.looks.saveRefusal.guideMissing }
    if (f.code === 'NoRecipe' && f.whyCode && Object.hasOwn(m.recipe.why, f.whyCode)) return { error: m.recipe.why[f.whyCode as keyof Messages['recipe']['why']] }
    return { error: m.looks.saveFailed(plainError(e, m)) }
  }
}

/** Deletes a look (only the user does; it asks first). A form that had it chosen lets it go. */
export async function deleteLook(look: Look): Promise<void> {
  const m = t().looks
  if (!(await askConfirm(m.deleteAsk(look.name), m.delete, undefined, true))) return
  try {
    await api.delete(`/api/looks/${encodeURIComponent(look.id)}`, { actor: HUMAN })
    useStudio.setState((s) => (s.generateForm.look === look.id ? { generateForm: { ...s.generateForm, look: null } } : {}))
    toast(m.deleted(look.name))
  } catch (e) {
    toast(plainError(e, t()))
  }
  await loadLooks()
}

/** Renames a look (its name only). Null when done; else why not, in words. */
export async function renameLook(look: Look, name: string): Promise<string | null> {
  const m = t().looks
  try {
    await api.post(`/api/looks/${encodeURIComponent(look.id)}/rename`, { name, actor: HUMAN })
    await loadLooks()
    return null
  } catch (e) {
    if (e instanceof ApiError && e.error.code === 'LookExists') return m.renameExists((e.error as { name?: string }).name ?? name)
    return plainError(e, t())
  }
}

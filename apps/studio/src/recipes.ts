// Recipe cards in the studio (stage 3a, Decision 5): what a generated asset keeps in `meta.recipe`
// (crates/ovs-core/src/models/recipe_card.rs) and the three ways to use it: Make again (exact), More like this (two
// with new seeds), Change the prompt… (the Generate form filled from the card). Make again and More like this go to
// `POST /api/recipes/again`; results land in Media like any generation, and nothing on the timeline changes.
import type { Asset } from '@ovs/project'
import { api, ApiError } from './api'
import { plainError, storeRefusal } from './errors'
import { addJob, setGuides } from './controls'
import { t, type Messages } from './i18n'
import { HUMAN, madeBy, useStudio, type AgainAsk, type Guide, type GuideKind, type Job, type LoraRow } from './store'
import type { Label } from './ui/LicenceBadge'
import { askConfirm } from './ui/ConfirmDialog'
import { openAddonStore as openStore } from './panels/ModelStore'
import type { ModelInfo } from './panels/GeneratePanel'
import { isLook, joinStyle, loadLooks, openSaveLook } from './looks'
import { changeInputs, openSaveTechnique } from './techniques'
import { openLibrary } from './workspace/state'

export type CardAddon = {
  id: string
  kind: 'lora' | 'controlnet' | 'ipadapter'
  revision?: string
  sha256?: string
  strength: number
  image?: string
  mode?: string
  start?: number
  end?: number
}
/** `meta.recipe`, version 1 (Decision 1), as `cardOf` hands it out: every field checked, what is malformed left out. */
export type RecipeCard = {
  v: number
  model: string
  modelName: string
  family?: string
  familyVersion?: string
  variants?: Record<string, string>
  quality?: string
  addons?: CardAddon[]
  inputs?: Record<string, unknown>
  seed?: number
  size?: { width: number; height: number }
  engine?: { ovs?: string; python?: string; torch?: string; diffusers?: string; transformers?: string; cuda?: string }
  gpu?: string
  at?: number
  index?: number
  approximate?: 'olderEngine' | 'familyChanged' | 'addonChanged' | 'noSeed'
  notExact?: Record<string, string>
  from?: { asset: string; mode: AgainMode }
  /** Made with a look (stage 3b): which version, and what it noted (`pinnedVersionGone`; add-ons left out). */
  look?: { id: string; version: number; note?: string; without?: string[] }
  /** The look's style around the prompt (the prompt in `inputs` is the person's own). */
  style?: { before?: string; after?: string }
  /** Made by a pipeline (stage 3c): its code, the models and add-ons it declared, and each model's step as it ran. */
  pipeline?: CardPipeline
  /** Made by a technique: which version, and what it noted (`versionGone`, `pinnedVersionGone`; add-ons left out). */
  technique?: { id: string; version: number; note?: string; without?: string[] }
}
/** A pipeline card's code and steps (`meta.recipe.pipeline`). */
export type CardPipeline = {
  code: string
  sha256?: string
  name?: string
  models: string[]
  addons: { id: string; kind?: string }[]
  steps: { model: string; familyVersion?: string; variants?: Record<string, string>; notExact?: Record<string, string> }[]
}
/** `meta.made` (what made it, for the licence badge): the add-ons' and guides' names and kinds are read from here. */
export type Made = {
  modelName?: string
  /** A pipeline's: every model it declared, by name. */
  models?: { id: string; name?: string }[]
  status?: Label
  label?: Label
  addons?: { id: string; name?: string; kind?: string }[]
  guides?: { asset: string; kind?: string }[]
}
export type AgainMode = 'exact' | 'more' | 'change'
/** Why an asset's recipe cannot be used (the core's `NoRecipe` whyCodes). */
export type NoCard = keyof Messages['recipe']['why']

/** The card format this studio reads. */
export const CARD_VERSION = 1
/** More like this makes this many. */
export const MORE_COUNT = 2
/** The parts a family OVS made from a Hugging Face repository installs by version (`inspect::main_denoiser`). */
const MAIN_DENOISERS = ['transformer', 'unet']

const isObj = (v: unknown): v is Record<string, unknown> => !!v && typeof v === 'object' && !Array.isArray(v)
const str = (v: unknown): string | undefined => (typeof v === 'string' ? v : undefined)
const num = (v: unknown): number | undefined => (typeof v === 'number' && Number.isFinite(v) ? v : undefined)
/** A `{key: string}` map, other values left out. */
const words = (v: unknown): Record<string, string> | undefined =>
  isObj(v) ? Object.fromEntries(Object.entries(v).filter((e): e is [string, string] => typeof e[1] === 'string')) : undefined
const KINDS = ['lora', 'controlnet', 'ipadapter']

/** The card with every field checked: a malformed one shows what it can, never breaks the view. */
function readCard(r: Record<string, unknown>): RecipeCard {
  const addons = (Array.isArray(r.addons) ? r.addons : []).flatMap((a): CardAddon[] => {
    if (!isObj(a) || typeof a.id !== 'string' || !KINDS.includes(a.kind as string)) return []
    const out: CardAddon = { id: a.id, kind: a.kind as CardAddon['kind'], strength: num(a.strength) ?? 0 }
    for (const k of ['revision', 'sha256', 'image', 'mode'] as const) if (str(a[k])) out[k] = str(a[k])
    for (const k of ['start', 'end'] as const) if (num(a[k]) !== undefined) out[k] = num(a[k])
    return [out]
  })
  const size = isObj(r.size) && num(r.size.width) && num(r.size.height) ? { width: num(r.size.width)!, height: num(r.size.height)! } : undefined
  const from = isObj(r.from) && str(r.from.asset) ? { asset: str(r.from.asset)!, mode: (str(r.from.mode) ?? 'exact') as AgainMode } : undefined
  const card: RecipeCard = { v: num(r.v) ?? CARD_VERSION, model: r.model as string, modelName: r.modelName as string, addons }
  const opt = {
    family: str(r.family),
    familyVersion: str(r.familyVersion),
    variants: words(r.variants),
    quality: str(r.quality),
    inputs: isObj(r.inputs) ? r.inputs : undefined,
    seed: num(r.seed),
    size,
    engine: words(r.engine),
    gpu: str(r.gpu),
    at: num(r.at),
    index: num(r.index),
    approximate: str(r.approximate) as RecipeCard['approximate'],
    notExact: words(r.notExact),
    from,
    look:
      isObj(r.look) && str(r.look.id) && num(r.look.version) !== undefined
        ? {
            id: str(r.look.id)!,
            version: num(r.look.version)!,
            ...(str(r.look.note) ? { note: str(r.look.note) } : {}),
            ...(Array.isArray(r.look.without) ? { without: r.look.without.filter((x): x is string => typeof x === 'string') } : {}),
          }
        : undefined,
    pipeline: readPipeline(r.pipeline),
    technique:
      isObj(r.technique) && str(r.technique.id) && num(r.technique.version) !== undefined
        ? {
            id: str(r.technique.id)!,
            version: num(r.technique.version)!,
            ...(str(r.technique.note) ? { note: str(r.technique.note) } : {}),
            ...(Array.isArray(r.technique.without) ? { without: r.technique.without.filter((x): x is string => typeof x === 'string') } : {}),
          }
        : undefined,
    style: isObj(r.style) ? { ...(str(r.style.before) ? { before: str(r.style.before) } : {}), ...(str(r.style.after) ? { after: str(r.style.after) } : {}) } : undefined,
  }
  for (const [k, v] of Object.entries(opt)) if (v !== undefined) (card as Record<string, unknown>)[k] = v
  return card
}

/** A pipeline card's part, every field checked (undefined: none, or no code to show). */
function readPipeline(v: unknown): CardPipeline | undefined {
  if (!isObj(v) || typeof v.code !== 'string') return undefined
  const ids = (x: unknown) => (Array.isArray(x) ? x.filter((y): y is string => typeof y === 'string') : [])
  return {
    code: v.code,
    ...(str(v.sha256) ? { sha256: str(v.sha256) } : {}),
    ...(str(v.name) ? { name: str(v.name) } : {}),
    models: ids(v.models),
    addons: (Array.isArray(v.addons) ? v.addons : []).flatMap((a) => (isObj(a) && str(a.id) ? [{ id: str(a.id)!, ...(str(a.kind) ? { kind: str(a.kind) } : {}) }] : typeof a === 'string' ? [{ id: a }] : [])),
    steps: (Array.isArray(v.steps) ? v.steps : []).flatMap((x) =>
      isObj(x) && str(x.model)
        ? [
            {
              model: str(x.model)!,
              ...(str(x.familyVersion) ? { familyVersion: str(x.familyVersion) } : {}),
              ...(words(x.variants) && Object.keys(words(x.variants)!).length ? { variants: words(x.variants) } : {}),
              ...(words(x.notExact) && Object.keys(words(x.notExact)!).length ? { notExact: words(x.notExact) } : {}),
            },
          ]
        : [],
    ),
  }
}

/** An asset's card, or why there is none (as the core would refuse it). */
export function cardOf(asset: Asset | undefined): { card: RecipeCard; made: Made | null } | { why: NoCard } {
  const meta = (asset?.meta ?? {}) as { recipe?: unknown; made?: unknown }
  const made = isObj(meta.made) ? (meta.made as Made) : null
  const r = meta.recipe
  if (!isObj(r)) return { why: made ? 'madeBeforeCards' : 'noCard' }
  if (typeof r.v === 'number' && r.v > CARD_VERSION) return { why: 'cardNewer' }
  if (typeof r.model !== 'string' || typeof r.modelName !== 'string') return { why: 'cardUnreadable' }
  return { card: readCard(r), made: made && { ...made, addons: Array.isArray(made.addons) ? made.addons : [], guides: Array.isArray(made.guides) ? made.guides : [] } }
}

// --- Make again: jobs started, and the toast when they are all done --------------------------------------------------

/** Make-again jobs still running, by batch: when every job of one has ended, one toast. `notExact`: the core ran
 *  some of the card's parts on other versions. */
type Batch = { ids: string[]; notExact: boolean; /** A line said after the usual words (a technique version gone). */ also?: string }
let batches: Batch[] = []
let watching = false
const ENDED = ['done', 'failed', 'cancelled']

/** The toast of a batch that has ended (null while one still runs). */
function batchToast(b: Batch, s: ReturnType<typeof useStudio.getState>): string | null {
  const said = batchWords(b, s)
  // Some of the usual words end without a full stop ("Made again — in Media").
  return said && b.also ? `${said}${/[.!?]$/.test(said) ? "" : "."} ${b.also}` : said
}

function batchWords(b: Batch, s: ReturnType<typeof useStudio.getState>): string | null {
  const jobs = b.ids.map((id) => s.jobs.find((j) => j.id === id))
  if (!jobs.every((j) => j && ENDED.includes(j.state))) return null
  const m = t().recipe
  const done = jobs.filter((j) => j!.state === 'done')
  const failed = jobs.filter((j) => j!.state === 'failed')
  if (!done.length) return failed.length ? m.failed(failed[0]!.error ?? '') : null
  if (failed.length) return m.mixed(done.length, failed.length)
  if (b.notExact) return m.doneNotExact
  // A result whose card says it may differ (another engine, model code or add-on).
  const made = done.flatMap((j) => ((j!.result as { assets?: unknown } | null)?.assets as string[] | undefined) ?? [])
  const differs = made.some((id) => {
    const got = cardOf(s.project?.assets[id])
    return 'card' in got && (!!got.card.approximate || !!got.card.notExact)
  })
  // More like this: how many were made.
  if (done.length > 1) return differs ? m.doneManyApprox(done.length) : m.doneMany(done.length)
  return differs ? m.doneApprox : m.done
}

function checkBatches(): void {
  const s = useStudio.getState()
  const left: Batch[] = []
  for (const b of batches) {
    const ended = b.ids.every((id) => ENDED.includes(s.jobs.find((j) => j.id === id)?.state ?? ''))
    if (!ended) {
      left.push(b)
      continue
    }
    const say = batchToast(b, s)
    // About what it made: an undo that takes it all away closes it.
    const made = b.ids.flatMap((id) => {
      const j = s.jobs.find((x) => x.id === id)
      return j?.state === 'done' ? madeBy(j) : []
    })
    if (say) s.showToast(say, made.length ? { assets: made } : undefined)
  }
  batches = left
}

function watch(ids: string[], notExact: boolean, also?: string): void {
  if (!ids.length) return
  batches.push({ ids, notExact, ...(also ? { also } : {}) })
  if (!watching) {
    watching = true
    useStudio.subscribe((s, prev) => {
      if (s.jobs !== prev.jobs && batches.length) checkBatches()
    })
  }
  // Jobs that ended before their answer came back (their events came first) are told now.
  checkBatches()
}

/** A Make-again refusal in the user's language. */
export function againRefusal(e: unknown, m: Messages = t()): string {
  if (!(e instanceof ApiError)) return m.recipe.failed(plainError(e, m))
  const f = e.error as { whyCode?: string; modelName?: string; addon?: string; asset?: string }
  const r = m.recipe.refusal
  switch (f.whyCode) {
    case 'noCard':
    case 'madeBeforeCards':
    case 'cardNewer':
    case 'cardUnreadable':
      return m.recipe.why[f.whyCode]
    case 'modelNotInstalled':
      return r.modelNotInstalled(f.modelName ?? '')
    case 'addonMissing':
      return r.addonMissing(f.addon ?? '')
    case 'guideMissing':
      return r.guideMissing(assetLabel(f.asset))
    case 'inputMissing':
      return r.inputMissing(assetLabel(f.asset))
    case 'cardInvalid':
      return r.cardInvalid
  }
  return m.recipe.failed(plainError(e, m))
}

const assetLabel = (id: string | undefined): string => {
  const a = id ? useStudio.getState().project?.assets[id] : undefined
  return a ? (a.path.split(/[\\/]/).at(-1) ?? a.id) : (id ?? '')
}

/** The library's install of one version, when that is what is missing: the main denoiser of a family OVS made from a
 *  Hugging Face repository (`/api/models/hf/install {repo, version}` takes only that part's version), and only a
 *  version the repository has (the inspection's list, as the library offers them). */
async function installOf(model: string, missing: { part: string; variant: string }[]): Promise<AgainAsk['install']> {
  const only = missing.length === 1 ? missing[0]! : null
  if (!only || !MAIN_DENOISERS.includes(only.part)) return null
  try {
    const r = await api.get<{ cards: { id: string; source?: string; repo?: string | null }[] }>('/api/models/store?source=installed')
    const card = r.cards?.find((c) => c.id === model)
    if (card?.source !== 'huggingface' || !card.repo) return null
    const look = await api.get<{ versions?: { id: string }[] }>(`/api/models/hf/inspect?repo=${encodeURIComponent(card.repo)}`)
    return look.versions?.some((v) => v.id === only.variant) ? { repo: card.repo, variant: only.variant } : null
  } catch {
    return null
  }
}

/** Make agains being asked, by asset and mode: a second click while one is asked does not post again. */
const asking = new Set<string>()

/** Make again (`exact`, or `more`: two with new seeds). A version the card names that is not installed asks the user
 *  (MakeAgainDialog); `allowNotExact` goes on with what is installed. */
export async function makeAgain(asset: string, mode: 'exact' | 'more', opts: { allowNotExact?: boolean } = {}): Promise<void> {
  const key = `${asset} ${mode}`
  if (asking.has(key)) return
  asking.add(key)
  try {
    const r = await api.post<{ jobs: Job[]; notExact?: Record<string, unknown>; technique?: { note?: string } }>('/api/recipes/again', {
      asset,
      mode,
      ...(mode === 'more' ? { count: MORE_COUNT } : {}),
      ...(opts.allowNotExact ? { allowNotExact: true } : {}),
      actor: HUMAN,
    })
    const jobs = r.jobs ?? []
    for (const j of jobs) addJob(j)
    watch(
      jobs.map((j) => j.id),
      !!r.notExact && Object.keys(r.notExact).length > 0,
      // A technique's result whose version is no longer kept: the code on its card ran (stage 3c).
      r.technique?.note === 'versionGone' ? t().techniques.againVersionGone : undefined,
    )
  } catch (e) {
    const f = e instanceof ApiError ? (e.error as { code: string; part?: string; variant?: string; missing?: unknown; model?: string; modelName?: string }) : null
    if (f?.code === 'VariantMissing' && f.part && f.variant) {
      const listed = Array.isArray(f.missing)
        ? f.missing.filter((x): x is { model?: string; part: string; variant: string } => isObj(x) && typeof x.part === 'string' && typeof x.variant === 'string')
        : []
      const missing = listed.length ? listed.map(({ part, variant }) => ({ part, variant })) : [{ part: f.part, variant: f.variant }]
      const model = f.model ?? ''
      // A pipeline's result with versions missing in several models: each said with its model, under the pipeline's name.
      const got = cardOf(useStudio.getState().project?.assets[asset])
      const models = new Set(listed.map((x) => x.model ?? model))
      if ('card' in got && got.card.pipeline && models.size > 1) {
        const name = (id: string) => got.made?.models?.find((x) => x?.id === id)?.name ?? id
        const byModel = listed.map((x) => ({ part: `${name(x.model ?? model)} ${x.part}`, variant: x.variant }))
        useStudio.setState({ againAsk: { asset, model, modelName: got.card.modelName, missing: byModel, install: null } })
        return
      }
      useStudio.setState({ againAsk: { asset, model, modelName: f.modelName ?? '', missing, install: await installOf(model, missing) } })
      return
    }
    useStudio.getState().showToast(againRefusal(e))
  } finally {
    asking.delete(key)
  }
}

/** The model library opened on a model (to install what a recipe needs). */
export const openModelIn = (q: string): void => void openStore({ view: 'models', q })

/** Installs the one version a Make again missed (`AgainAsk.install`); when the library refuses, a toast says why and
 *  the library opens on the model. */
export async function installVariant(ask: AgainAsk): Promise<void> {
  if (!ask.install) return openModelIn(ask.modelName || ask.model)
  try {
    addJob(await api.post<Job>('/api/models/hf/install', { repo: ask.install.repo, version: ask.install.variant, actor: HUMAN }))
    useStudio.getState().showToast(t().recipe.variant.installing(ask.install.variant))
  } catch (e) {
    useStudio.getState().showToast(t().recipe.variant.installFailed(ask.install.variant, storeRefusal(e, t(), true) ?? plainError(e, t())))
    openModelIn(ask.modelName || ask.model)
  }
}

// --- Change the prompt…: the Generate form filled from the card ------------------------------------------------------

let keySeq = 0
const guideKey = () => `r${Date.now().toString(36)}${(keySeq++).toString(36)}`
const GUIDE_KINDS: GuideKind[] = ['pose', 'depth', 'edges', 'softedge', 'normal', 'reference']

/** What kind of guide a card's ControlNet or IP-Adapter was: `meta.made`'s guide for its picture, else the picture's
 *  own control kind; an IP-Adapter is a reference. */
function guideKind(a: CardAddon, made: Made | null, assets: Record<string, Asset> | undefined): GuideKind | null {
  if (a.kind === 'ipadapter') return 'reference'
  const k = made?.guides?.find((g) => g?.asset === a.image)?.kind ?? (assets?.[a.image ?? '']?.meta as { control?: { kind?: string } } | undefined)?.control?.kind
  return GUIDE_KINDS.includes(k as GuideKind) ? (k as GuideKind) : null
}

/** The card's add-ons as the form holds them: LoRA rows, and guides (each map used as it is). `unknown`: the ids of
 *  ControlNets and IP-Adapters whose guide cannot be worked out (no picture, or a kind no guide has): left out. */
export function formOf(card: RecipeCard, made: Made | null, assets: Record<string, Asset> | undefined): { rows: LoraRow[]; guides: Guide[]; unknown: string[] } {
  const rows: LoraRow[] = []
  const guides: Guide[] = []
  const unknown: string[] = []
  for (const a of card.addons ?? []) {
    if (a.kind === 'lora') {
      const name = made?.addons?.find((x) => x?.id === a.id)?.name
      rows.push({ id: a.id, ...(name ? { name } : {}), strength: a.strength })
      continue
    }
    const kind = a.image ? guideKind(a, made, assets) : null
    if (!kind || !a.image) {
      unknown.push(a.id)
      continue
    }
    guides.push({
      key: guideKey(),
      kind,
      // A reference picture is its own map; a ControlNet's map is used as it is.
      ...(kind === 'reference' ? { source: 'asset' as const, asset: a.image } : { source: 'map' as const }),
      map: a.image,
      strength: a.strength,
      start: a.kind === 'controlnet' ? (a.start ?? 0) : null,
      end: a.kind === 'controlnet' ? (a.end ?? 1) : null,
    })
  }
  return { rows, guides, unknown }
}

/** Change the prompt…: the Generate tab with the card's model chosen and its inputs, LoRAs and guides filled in, the
 *  prompt focused. The seed is left out, so the result is new unless the person types one (as the core's `change`).
 *  The control editor holding pose edits for that model asks first (its guides are replaced). */
export async function changeThePrompt(asset: string): Promise<void> {
  const st = useStudio.getState()
  const got = cardOf(st.project?.assets[asset])
  if (!('card' in got)) return st.showToast(t().recipe.why[got.why])
  const { card, made } = got
  // A technique's result: the technique's own form (a one-off pipeline's has none).
  if (card.pipeline) return changeInputs(card)
  const editing = st.controlEdit
  if (editing?.dirty && editing.model === card.model) {
    const c = t().control
    if (!(await askConfirm(c.discard, c.discardOk, c.keepEditing, true))) return
    useStudio.setState({ controlEdit: null })
  }
  let installed = true
  try {
    const r = await api.get<{ models: ModelInfo[] }>('/api/models')
    installed = !!r.models?.some((x) => x.id === card.model && x.installed)
  } catch {
    /* the form says what is wrong */
  }
  if (!installed) {
    useStudio.getState().showToast(t().recipe.refusal.modelNotInstalled(card.modelName))
    return openModelIn(card.modelName)
  }
  const { seed: _seed, ...inputs } = card.inputs ?? {}
  const { rows, guides, unknown } = formOf(card, made, useStudio.getState().project?.assets)
  setGuides(card.model, guides)
  // A picture made with a look: the look is chosen again (when it is still here, for this model: it runs the version
  // this project pins), the prompt the person's own. Without it, the look's style goes into the prompt, so it is not
  // lost.
  let look: string | null = null
  if (card.look) {
    if (useStudio.getState().looks === null) await loadLooks()
    const l = useStudio.getState().looks?.filter(isLook).find((x) => x.id === card.look!.id && x.model === card.model)
    look = l?.id ?? null
  }
  if (!look && card.style && (card.style.before || card.style.after)) {
    const joined = joinStyle(card.style, typeof inputs.prompt === 'string' ? inputs.prompt : '')
    if (joined) inputs.prompt = joined
  }
  useStudio.setState((s) => ({
    generateForm: {
      chosen: card.model,
      values: { ...s.generateForm.values, [card.model]: inputs },
      picked: { ...s.generateForm.picked, [card.model]: rows },
      look,
    },
    generateFocus: s.generateFocus + 1,
  }))
  openLibrary('generate')
  if (unknown.length) useStudio.getState().showToast(unknown.map((id) => t().recipe.card.guideUnknown(id)).join(' '))
}

/** Show recipe: the Media tab shows the card in place of its list. */
export function showRecipe(asset: string): void {
  useStudio.setState({ recipeView: asset })
  openLibrary('media')
}

/** The context menu of an asset (a Media item, a timeline clip): the three actions and Show recipe, off with the reason
 *  when it has no card. */
export function recipeMenu(asset: Asset | undefined, m: Messages): { items: { id: string; label: string; run: () => void }[]; why: string | null } {
  const got = cardOf(asset)
  const why = 'why' in got ? m.recipe.why[got.why] : null
  const id = asset?.id ?? ''
  // A pipeline's result: Change the inputs… only for a technique's (a one-off pipeline has no form), and it is kept as
  // a technique, not a look.
  const pipeline = 'card' in got ? got.card.pipeline : undefined
  const technique = 'card' in got ? got.card.technique : undefined
  return {
    why,
    items: [
      { id: 'again', label: m.recipe.makeAgain, run: () => void makeAgain(id, 'exact') },
      { id: 'more', label: m.recipe.more, run: () => void makeAgain(id, 'more') },
      ...(!pipeline
        ? [{ id: 'change', label: m.recipe.change, run: () => void changeThePrompt(id) }]
        : technique
          ? [{ id: 'change', label: m.techniques.changeInputs, run: () => void changeThePrompt(id) }]
          : []),
      { id: 'show', label: m.recipe.show, run: () => showRecipe(id) },
      pipeline ? { id: 'technique', label: m.techniques.save, run: () => openSaveTechnique(id) } : { id: 'look', label: m.looks.save, run: () => openSaveLook(id) },
    ],
  }
}

// Which jobs have a model here, and the one card that says what a tool needs (NeedsModel.tsx). OVS brings no model and
// installs none by itself: a press on the mark or the card downloads nothing, it only hands the user's agent a request.
import { useEffect } from 'react'
import { create } from 'zustand'
import { api, ApiError } from '../api'
import { CHANGED } from '../modelsFolder'
import type { ModelInfo, Gpu } from '../panels/GeneratePanel'
import { useStudio } from '../store'

export type Need = {
  /** The tool's name, as its button says it. */
  tool: string
  /** The job it asks a model for (a recipe's `capabilities`). */
  job: string
  /** The library's id of the model that is missing, when the core named one. */
  model?: string
  /** Another tool that does something like it without a model: its name and what a press does. */
  other?: { name: string; run: () => void }
}

type Known = Pick<ModelInfo, 'id' | 'name' | 'installed' | 'output'> & { capabilities?: string[]; agentState?: string }
type NeedsState = { need: Need | null; models: Known[] | null; gpu: Gpu | null; /** What it was read after: the installs that had ended, and how often the models' folder changed. */ at: string }
export const useNeeds = create<NeedsState>(() => ({ need: null, models: null, gpu: null, at: '' }))

/** Jobs whose end changes which models are here. */
const INSTALLS = ['install-model', 'agent-model', 'move-models']
const ended = (jobs: { kind: string; state: string }[]) => jobs.filter((j) => INSTALLS.includes(j.kind) && (j.state === 'done' || j.state === 'failed')).length

/** How often the models' folder changed, or a model was taken out of it. */
let changes = 0
const nowIs = () => `${ended(useStudio.getState().jobs)} ${changes}`
window.addEventListener(CHANGED, () => {
  changes++
  // Read before: whoever shows it now, or looks later, has it anew.
  if (useNeeds.getState().at) read(nowIs())
})

let reading: Promise<void> | null = null
/** What was asked for last, also while an older reading still goes on. */
let wanted = ''
function read(at: string): void {
  wanted = at
  if (reading || useNeeds.getState().at === at) return
  reading = api
    .get<{ gpu?: Gpu; models?: Known[]; storage?: { there?: boolean; moving?: boolean } }>('/api/models')
    // Their folder away or being moved: which are here is not known, and a tool that is pressed says why.
    .then((r) => useNeeds.setState({ models: r.storage?.there === false || r.storage?.moving ? null : (r.models ?? []), gpu: r.gpu ?? null, at }))
    // Not known: no mark; the tool itself still says what it needs.
    .catch(() => useNeeds.setState({ models: null, at }))
    .finally(() => {
      reading = null
      if (wanted !== at) read(wanted)
    })
}

/** What the recipe OVS ships for a job calls it (vfx/choice.rs). */
const SHIPPED: Record<string, string> = { 'remove-object': 'inpaint', 'cut-out': 'matte' }
/** Whether a model with these `capabilities` does `job`. */
export const doesJob = (capabilities: readonly string[] | undefined, job: string): boolean => !!capabilities && (capabilities.includes(job) || capabilities.includes(SHIPPED[job] ?? job))

const does = (models: Known[] | null, job: string) => (models ? models.some((m) => m.installed && m.agentState !== 'notWorkingYet' && doesJob(m.capabilities, job)) : null)

/** What an agent called such a model before the job had a name and rules (contract.rs, `older`). */
const ALIKE: Record<string, RegExp> = { 'upscale-video': /upscal|super-?res/i, 'frames-between': /interpol/i }

/** Installed models that do this kind of work and were connected before `job` was there: OVS cannot call them for it. */
export const olderFor = (models: readonly Known[] | null, job: string): Known[] => {
  const alike = ALIKE[job]
  if (!alike || !models) return []
  return models.filter((m) => m.installed && m.output === 'video' && !doesJob(m.capabilities, job) && !!m.capabilities?.some((c) => alike.test(c)))
}

/** Changes when a model came or went: for what else the core knows of them. */
export const useModelsAt = (): string => {
  const installs = useStudio((s) => ended(s.jobs))
  return useNeeds((s) => `${installs} ${s.at}`)
}

/** Whether an installed model does `job`; null while that is not known. */
export function useHasModel(job: string): boolean | null {
  const installs = useStudio((s) => ended(s.jobs))
  useEffect(() => read(nowIs()), [installs])
  return useNeeds((s) => does(s.models, job))
}

/** Opens the card. */
export const openNeedsModel = (need: Need): void => useNeeds.setState({ need })
export const closeNeedsModel = (): void => useNeeds.setState({ need: null })

/** Whether `e` says that a model is missing; then the card opens for `need`. */
export function askedForModel(e: unknown, need: Need): boolean {
  if (!(e instanceof ApiError) || !['NeedsModel', 'ModelNotInstalled'].includes(e.error.code)) return false
  openNeedsModel({ ...need, ...(e.error.item ? { model: e.error.item } : {}) })
  return true
}

/** Read again (tests). */
export const forgetModels = (): void => useNeeds.setState({ need: null, models: null, gpu: null, at: '' })

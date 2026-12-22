// Which jobs have a model here, and the one card that says what a tool needs (NeedsModel.tsx). OVS brings no model and
// installs none by itself: a press on the mark or the card downloads nothing, it only hands the user's agent a request.
import { useEffect } from 'react'
import { create } from 'zustand'
import { api, ApiError } from '../api'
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

type Known = Pick<ModelInfo, 'id' | 'name' | 'installed'> & { capabilities?: string[]; agentState?: string }
type NeedsState = { need: Need | null; models: Known[] | null; gpu: Gpu | null; /** The installs that had ended when it was read. */ at: number }
export const useNeeds = create<NeedsState>(() => ({ need: null, models: null, gpu: null, at: -1 }))

/** Jobs whose end changes which models are here. */
const INSTALLS = ['install-model', 'agent-model']
const ended = (jobs: { kind: string; state: string }[]) => jobs.filter((j) => INSTALLS.includes(j.kind) && (j.state === 'done' || j.state === 'failed')).length

let reading: Promise<void> | null = null
function read(at: number): void {
  if (reading || useNeeds.getState().at === at) return
  reading = api
    .get<{ gpu?: Gpu; models?: Known[] }>('/api/models')
    .then((r) => useNeeds.setState({ models: r.models ?? [], gpu: r.gpu ?? null, at }))
    // Not known: no mark; the tool itself still says what it needs.
    .catch(() => useNeeds.setState({ models: null, at }))
    .finally(() => {
      reading = null
      const now = ended(useStudio.getState().jobs)
      if (now !== at) read(now)
    })
}

const does = (models: Known[] | null, job: string) => (models ? models.some((m) => m.installed && m.agentState !== 'notWorkingYet' && !!m.capabilities?.includes(job)) : null)

/** Whether an installed model does `job`; null while that is not known. */
export function useHasModel(job: string): boolean | null {
  const now = useStudio((s) => ended(s.jobs))
  useEffect(() => read(now), [now])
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
export const forgetModels = (): void => useNeeds.setState({ need: null, models: null, gpu: null, at: -1 })

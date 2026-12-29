// The newer versions of installed models of the public collection (crates/ovs-core/src/models/collection.rs, `Update`),
// for the notice that says them by itself (panels/ModelUpdates.tsx). The core asks the list once a day; here is only
// read what it found.
import { create } from 'zustand'
import { api } from './api'
import { modelSummary } from './cardWords'
import { plainError, storeRefusal } from './errors'
import { t, type Lang } from './i18n'
import { readKept, writeKept } from './kept'
import { useStudio, type Job } from './store'

export type News = { date: string; text: string; textKo?: string }
export type ModelUpdate = { id: string; name: string; version: string; news: News[] }

/** What a version changed, in the maintainers' words: Korean where there is some, else English. */
export const newsText = (n: News, lang: Lang): string => modelSummary({ summary: n.text, summaryKo: n.textKo }, lang)

const LATER = 'ovs.modelUpdates.later'
/** How long one that was put off stays so; its next version is said at once. */
const PUT_OFF_MS = 7 * 24 * 3600_000
type Later = Record<string, { version: string; until: number }>

function kept(): Later {
  try {
    const v: unknown = JSON.parse(readKept(LATER) || '{}')
    return v && typeof v === 'object' ? (v as Later) : {}
  } catch {
    return {}
  }
}

export const useModelUpdates = create<{ list: ModelUpdate[]; later: Later }>(() => ({ list: [], later: kept() }))

/** Those to say now. */
export const toSay = (list: ModelUpdate[], later: Later, now: number): ModelUpdate[] =>
  list.filter((u) => later[u.id]?.version !== u.version || !(now < later[u.id]!.until))

export function putOff(list: ModelUpdate[]): void {
  const now = Date.now()
  // What is over is forgotten with it.
  const still = Object.entries(kept()).filter(([, l]) => l.until > now)
  const later: Later = { ...Object.fromEntries(still), ...Object.fromEntries(list.map((u) => [u.id, { version: u.version, until: now + PUT_OFF_MS }])) }
  writeKept(LATER, JSON.stringify(later))
  useModelUpdates.setState({ later })
}

export async function readUpdates(): Promise<void> {
  try {
    const list = await api.get<ModelUpdate[]>('/api/models/updates')
    if (Array.isArray(list)) useModelUpdates.setState({ list })
  } catch {
    // Said another time.
  }
}

export const updating = (jobs: Job[], u: ModelUpdate): boolean => jobs.some((j) => j.kind === 'install-model' && j.subject === u.name && (j.state === 'queued' || j.state === 'running'))

export async function takeUpdate(u: ModelUpdate): Promise<void> {
  try {
    const j = await api.post<Job>(`/api/models/${encodeURIComponent(u.id)}/install`, { update: true })
    useStudio.setState((s) => ({ jobs: s.jobs.some((x) => x.id === j.id) ? s.jobs : [...s.jobs, j] }))
  } catch (e) {
    useStudio.getState().showToast(storeRefusal(e, t()) ?? plainError(e, t()))
    void readUpdates()
  }
}

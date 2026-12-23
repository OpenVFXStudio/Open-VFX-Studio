// Keeping someone in a frame of another shape: a wide clip in an upright timeline is moved with ordinary keys. What is asked
// of the core (core: track/reframe.rs), what is being pointed at, and what is said when it is done.
import { create } from 'zustand'
import { clipValuesAt } from '@ovs/project/values'
import { itemEnd, type ClipItem } from '@ovs/project'
import { api, ApiError } from '../api'
import { plainError } from '../errors'
import { t } from '../i18n'
import { formats } from '../i18n/format'
import { clock } from '../media'
import { askedForModel, type Need } from '../needs/state'
import { shownSize } from '../shownSize'
import { HUMAN, useStudio, type Job, type StudioState } from '../store'
import type { Inspected } from '../workspace/inspected'
import { live, whenEnded, type Method, type Place } from './follow'

export type Whole = 'bars' | 'blur'
type Asked = { items?: string[]; sequence: string; atSec?: number } & ({ whole: Whole } | ({ method: Method; onPicture: true } & Place) | { find: string } | object)

type ReframeState = {
  /** Whose picture is shown whole over the preview, for a drag or a click on who stays. */
  pointing: { item: string; method: Method } | null
  /** The jobs under way: of a clip by its id, of a whole timeline by the timeline's. */
  jobs: Record<string, string>
}
export const useReframe = create<ReframeState>(() => ({ pointing: null, jobs: {} }))

/** The job that works on this clip. */
export const reframeJob = (jobs: Job[], of: ReframeState['jobs'], item: string, sequence: string): Job | undefined => jobs.find((j) => (j.id === of[item] || j.id === of[sequence]) && live(j))

/** Whether the clip's picture has another shape than the frame, or is larger: else there is nothing to choose from. */
export function canReframe({ item, asset, project }: Pick<Inspected, 'item' | 'asset' | 'project'>): boolean {
  if (item.type !== 'clip' || !asset || asset.kind === 'audio') return false
  const seen = shownSize(asset)
  if (!seen) return true
  const shapes = seen.w / seen.h / (project.width / project.height)
  return Math.abs(shapes - 1) > 0.02 || clipValuesAt(item as ClipItem, item.start).scale > 1.01 || typeof item.transform.scale !== 'number'
}

/** The frame of the timeline the playhead is on, in seconds, when the clip is shown there: the shot that is meant. */
function shotAt(s: StudioState, item: string): number | undefined {
  const f = (s.sequences.get(s.currentSequence ?? '')?.tracks ?? []).flatMap((x) => x.items).find((i) => i.id === item)
  if (!f || f.type !== 'clip' || !s.project) return undefined
  return clipHas(f, s.playhead) ? s.playhead / s.project.fps : undefined
}
const clipHas = (c: ClipItem, frame: number) => frame >= c.start && frame < itemEnd(c)

export const findNeed = (canFind: boolean | null, instead?: () => void): Need => {
  const w = t().reframe
  return { tool: w.find, job: canFind === false ? 'detect' : 'segment', ...(instead ? { other: { name: w.area, run: instead } } : {}) }
}
export const pointNeed = (instead: () => void): Need => ({ tool: t().reframe.point, job: 'segment', other: { name: t().reframe.area, run: instead } })

async function ask(what: Asked, need?: Need): Promise<void> {
  const s = useStudio.getState()
  useReframe.setState({ pointing: null })
  if (s.refusedNow()) return
  // Edits on their way are of the clip as it is.
  await s.sendHeld()
  try {
    const job = await api.post<Job>('/api/track/reframe', { ...what, actor: HUMAN })
    useReframe.setState((r) => ({ jobs: { ...r.jobs, [what.items?.[0] ?? what.sequence]: job.id } }))
    whenEnded(job.id, (j) => say(j, what.sequence))
  } catch (e) {
    if (need && askedForModel(e, need)) return
    const failed = t().reframe.failed
    const code = e instanceof ApiError ? e.error.code : ''
    s.showToast(Object.hasOwn(failed, code) ? failed[code as keyof typeof failed] : plainError(e, t()))
  }
}

/** Finds the person in every shot of the clip; without a clip, in every clip of the timeline that reaches over the frame. */
export const findPerson = (sequence: string, item?: string, need?: Need): Promise<void> => ask({ sequence, ...(item ? { items: [item] } : {}), find: 'person' }, need ?? findNeed(null))

/** The one pointed at on the clip's whole picture, at a frame of the timeline. */
export function keepThis(place: Place, frame: number): Promise<void> {
  const s = useStudio.getState()
  const on = useReframe.getState().pointing
  if (!on || !s.project || !s.currentSequence) return Promise.resolve()
  return ask({ sequence: s.currentSequence, items: [on.item], ...place, onPicture: true, method: on.method, atSec: frame / s.project.fps }, pointNeed(() => pointAt(on.item, 'area')))
}

/** The shot at the playhead (or at `atSec`) whole; of a clip that is not shown there, all of it. */
export function showWhole(sequence: string, item: string, whole: Whole, atSec = shotAt(useStudio.getState(), item)): Promise<void> {
  return ask({ sequence, items: [item], whole, ...(atSec === undefined ? {} : { atSec }) })
}

/** Takes the tool up, or puts it down again. */
export function pointAt(item: string, method: Method): void {
  const s = useStudio.getState()
  const on = useReframe.getState().pointing
  if (on?.item === item && on.method === method) return useReframe.setState({ pointing: null })
  if (shotAt(s, item) === undefined) return s.showToast(t().reframe.failed.NotThere)
  useReframe.setState({ pointing: { item, method } })
}

type Shot = { item: string; fromSec: number; toSec: number; did: 'followed' | 'whole' | 'nobody'; apart?: number[]; unseen?: { fromSec: number }[] }

/** What is said of how it ended, or null when nothing need be; and the shots in which two people did not fit. */
export function reframed(j: Pick<Job, 'state' | 'errorCode' | 'result'>): { say: string; apart: Shot[] } | null {
  const w = t().reframe
  if (j.state === 'failed') return { say: (j.errorCode && Object.hasOwn(w.failed, j.errorCode) ? w.failed[j.errorCode as keyof typeof w.failed] : null) ?? w.notDone, apart: [] }
  if (j.state !== 'done') return null
  const shots = (j.result as { shots?: Shot[] } | null)?.shots ?? []
  // It waits for its project: Jobs says so.
  if (!shots.length) return null
  // Three times say enough: the rest is found in the same way.
  const times = (at: number[]) => formats().list(at.slice(0, 3).map((sec) => clock(Math.round(sec * 1000), 1000))) + (at.length > 3 ? '…' : '')
  const apart = shots.filter((x) => x.apart?.length)
  const nobody = shots.filter((x) => x.did === 'nobody')
  const lost = shots.flatMap((x) => x.unseen ?? [])
  const said = [apart.length > 0 && w.apart(times(apart.map((x) => x.apart![0]!))), nobody.length > 0 && w.nobody(times(nobody.map((x) => x.fromSec))), lost.length > 0 && w.lost(times(lost.map((x) => x.fromSec)))]
  // What was shown whole is seen at once.
  if (!said.some(Boolean)) return shots.every((x) => x.did === 'whole') ? null : { say: w.done, apart }
  return { say: formats().sentences(said), apart }
}

function say(j: Job, sequence: string): void {
  const r = reframed(j)
  if (!r) return
  const all = async () => {
    for (const x of r.apart) await showWhole(sequence, x.item, 'bars', x.apart![0]!)
  }
  useStudio.getState().showToast(r.say, r.apart.length ? { offer: { label: t().reframe.whole, run: () => void all() } } : undefined)
}

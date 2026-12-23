// Following something in the picture for what is pinned to it (a clip, a scene, a drawn mask): what is being pointed at on
// the preview, the jobs under way, and what is said when one ends. The core does the work (core: track/follow.rs).
import { create } from 'zustand'
import { api } from '../api'
import { plainError } from '../errors'
import { t } from '../i18n'
import { formats } from '../i18n/format'
import { clock } from '../media'
import { askedForModel, type Need } from '../needs/state'
import { HUMAN, useStudio, type FrameBox, type Job } from '../store'

/** `area`: by the picture itself, no model. `object`: by the person's models. */
export type Method = 'area' | 'object'
export type Target = { item: string; shape?: string }
export type Place = { box: FrameBox } | { point: { x: number; y: number } }

export type FollowState = {
  /** What the next drag or click on the preview is for. */
  pointing: { target: Target; method: Method } | null
  size: boolean
  turn: boolean
  /** The job of each target, by [`keyOf`]. */
  jobs: Record<string, string>
}
export const useFollow = create<FollowState>(() => ({ pointing: null, size: false, turn: false, jobs: {} }))
export const keyOf = (x: Target): string => (x.shape ? `${x.item} ${x.shape}` : x.item)

export const live = (j: Job) => j.state === 'queued' || j.state === 'running'
/** The target's job while it runs. */
export const followJob = (jobs: Job[], of: FollowState['jobs'], target: Target): Job | undefined => jobs.find((j) => j.id === of[keyOf(target)] && live(j))

/** What Follow object asks for: a model that follows points, then one that outlines. */
export const objectNeed = (canTrack: boolean | null, instead: () => void): Need => {
  const m = t().track.follow
  return { tool: m.object, job: canTrack === false ? 'track-points' : 'segment', other: { name: m.area, run: instead } }
}

/** Starts it: a drawn mask follows what lies under it (`place` not needed). */
export async function follow(target: Target, method: Method, place?: Place): Promise<void> {
  const s = useStudio.getState()
  const { size, turn } = useFollow.getState()
  useFollow.setState({ pointing: null })
  if (!s.project) return
  try {
    const job = await api.post<Job>('/api/track/follow', { ...target, sequence: s.currentSequence, ...place, method, atSec: s.playhead / s.project.fps, size, turn, actor: HUMAN })
    useFollow.setState((f) => ({ jobs: { ...f.jobs, [keyOf(target)]: job.id } }))
    whenEnded(job.id, (j) => {
      const said = outcome(j)
      if (said) useStudio.getState().showToast(said)
    })
  } catch (e) {
    const instead = () => begin(target, 'area')
    if (!askedForModel(e, objectNeed(null, instead))) s.showToast(plainError(e, t()))
  }
}

/** A press on one of the two tools: a mask knows its place, anything else is pointed at on the preview first. */
export function begin(target: Target, method: Method): void {
  if (target.shape) return void follow(target, method)
  const on = useFollow.getState().pointing
  useFollow.setState({ pointing: on && on.method === method && on.target.item === target.item ? null : { target, method } })
}

type Result = { method: Method; lost?: { beforeSec?: number; afterSec?: number } }

/** What is said when a follow ends, or null when nothing need be. */
export function outcome(j: Pick<Job, 'state' | 'error' | 'errorCode' | 'result'>): string | null {
  const m = t()
  const w = m.track.follow
  if (j.state === 'failed') return (j.errorCode && Object.hasOwn(w.failed, j.errorCode) ? w.failed[j.errorCode as keyof typeof w.failed] : null) ?? w.notDone
  if (j.state !== 'done') return null
  const r = j.result as Result | null
  const { beforeSec, afterSec } = r?.lost ?? {}
  if (beforeSec === undefined && afterSec === undefined) return w.done
  const at = (sec: number) => clock(Math.round(sec * 1000), 1000)
  const kept = beforeSec !== undefined && afterSec !== undefined ? w.keptBetween(at(beforeSec), at(afterSec)) : afterSec !== undefined ? w.keptUpTo(at(afterSec)) : w.keptFrom(at(beforeSec!))
  return formats().sentences([kept, r?.method === 'area' && w.objectFinds])
}

/** Calls `say` once, when the job has ended. */
export function whenEnded(id: string, say: (j: Job) => void): void {
  const look = (): boolean => {
    const j = useStudio.getState().jobs.find((x) => x.id === id)
    if (!j || live(j)) return false
    say(j)
    return true
  }
  if (look()) return
  const stop = useStudio.subscribe((s, was) => {
    if (s.jobs !== was.jobs && look()) stop()
  })
}

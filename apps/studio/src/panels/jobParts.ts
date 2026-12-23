// The jobs in the parts the Jobs panel shows them in (now, waiting, done), and what its button on the rail says of them.
import { create } from 'zustand'
import { readKept, writeKept } from '../kept'
import { madeBy, useStudio, type Job } from '../store'

/** Work nobody asked for: files made ready for playback, the player's preview copies, and measuring how loud the sound
 *  is. Not counted and not listed; while files are made ready, one quiet line says so. */
const READYING = new Set(['proxy', 'thumbs', 'waveform', 'speed-preview', 'vfx-preview', 'steady-preview'])
const quiet = (j: Job): boolean => READYING.has(j.kind) || j.kind === 'loudness'
/** Exports and all that needs the graphics card go through this queue, one at a time. */
export const GPU_LANE = 'gpu'
const laneOf = (j: Job): string => j.lane ?? ''
const live = (j: Job): boolean => j.state === 'running' || j.state === 'queued'

/** A chain's steps and its time left (spec: agent chains). */
export type ChainResult = { etaSec?: number | null; guess?: boolean; steps?: { tool: string; state: string; jobId?: string }[] }
export const chainOf = (j: Job): ChainResult | null => (j.kind === 'chain' && j.result && typeof j.result === 'object' ? (j.result as ChainResult) : null)

export interface Parts {
  /** What runs; what the graphics card works on first. */
  now: Job[]
  /** What waits, in the order it starts: a list per queue, exports and graphics card work first. */
  waiting: { lane: string; jobs: Job[] }[]
  /** Finished, failed and cancelled, newest first. */
  done: Job[]
  /** How many files are being made ready for playback. */
  readying: number
}

/** `cleared`: what ended until then was put away. The jobs a chain runs are its steps, not rows of their own. */
export function partsOf(jobs: readonly Job[], cleared = 0): Parts {
  const steps = new Set(jobs.flatMap((j) => chainOf(j)?.steps?.map((s) => s.jobId) ?? []))
  const own = jobs.filter((j) => !quiet(j) && !steps.has(j.id))
  // A file that could not be made ready is said; one that was is not.
  const unready = jobs.filter((j) => READYING.has(j.kind) && j.state === 'failed')
  const gpuFirst = (a: string, b: string) => Number(b === GPU_LANE) - Number(a === GPU_LANE)
  // One added after the order was changed has no place yet: it is last.
  const place = (j: Job) => j.place ?? Number.MAX_SAFE_INTEGER
  const queued = own.filter((j) => j.state === 'queued')
  const lanes = [...new Set(queued.map(laneOf))].sort(gpuFirst)
  return {
    now: own.filter((j) => j.state === 'running').sort((a, b) => gpuFirst(laneOf(a), laneOf(b))),
    waiting: lanes.map((lane) => ({ lane, jobs: queued.filter((j) => laneOf(j) === lane).sort((a, b) => place(a) - place(b)) })),
    done: jobs
      .filter((j) => (unready.includes(j) || (own.includes(j) && !live(j))) && (cleared === 0 || (j.endedAt ?? 0) > cleared))
      .reverse()
      .sort((a, b) => (b.endedAt ?? 0) - (a.endedAt ?? 0)),
    readying: new Set(jobs.filter((j) => READYING.has(j.kind) && live(j)).map((j) => j.subject ?? j.label)).size,
  }
}

/** What to send to move the `k`th of the queue `list` one place up (or down): before which one it goes (`null`: last). */
export const beforeWhich = (list: readonly Job[], k: number, up: boolean): string | null => (up ? list[k - 1] : list[k + 2])?.id ?? null

/** The file a finished job wrote, and what it added to Media (a chain: what its steps made). */
export function outcome(j: Job, jobs: readonly Job[]): { file: string | null; assets: string[] } {
  if (j.state !== 'done') return { file: null, assets: [] }
  const ids = chainOf(j)?.steps?.map((s) => s.jobId)
  const of = ids ? jobs.filter((x) => ids.includes(x.id) && x.state === 'done') : [j]
  return { file: of.map(writtenFile).filter((f) => f !== null).at(-1) ?? null, assets: of.flatMap(madeBy) }
}
/** The file an export wrote. */
function writtenFile(j: Job): string | null {
  const r = j.result as { outFile?: unknown } | string | null
  const out = typeof r === 'string' ? r : r?.outFile
  return (j.kind === 'render' || j.kind === 'export-otio') && typeof out === 'string' ? out : null
}

/** How many whole dB quieter than chosen an export came out, where its loud moments left no more room; else `null`. */
export function quieterBy(j: Job): number | null {
  const by = (j.result as { quieterBy?: unknown } | null)?.quieterBy
  return j.kind === 'render' && typeof by === 'number' ? Math.max(1, Math.round(by)) : null
}

const KEY = { cleared: 'ovs.jobs.cleared', seen: 'ovs.jobs.seen' } as const
const kept = (key: string): number => Number(readKept(key)) || 0
/** When Clear was last pressed, and when the panel was last open (ms). */
export const useJobMarks = create<{ cleared: number; seen: number }>(() => ({ cleared: kept(KEY.cleared), seen: kept(KEY.seen) }))
export function markJobs(what: keyof typeof KEY, at = Date.now()): void {
  writeKept(KEY[what], String(at))
  useJobMarks.setState({ [what]: at })
}

/** The rail button's state: how many run and wait, how far the first is (0..1; `null`: nothing runs), and whether one
 *  failed since the panel was last open. */
export function railState(jobs: readonly Job[], marks: { cleared: number; seen: number }): { running: number; waiting: number; at: number | null; failed: boolean } {
  const p = partsOf(jobs, marks.cleared)
  return {
    running: p.now.length,
    waiting: p.waiting.reduce((n, w) => n + w.jobs.length, 0),
    at: p.now[0]?.progress ?? null,
    failed: p.done.some((j) => j.state === 'failed' && !quiet(j) && (j.endedAt ?? 0) > marks.seen),
  }
}

/** The jobs, but for downloads refused for want of the account once it is connected. */
export function useJobs(): Job[] {
  const all = useStudio((s) => s.jobs)
  const hidden = useStudio((s) => s.hiddenRefusals)
  return hidden.length ? all.filter((j) => !hidden.includes(j.id)) : all
}

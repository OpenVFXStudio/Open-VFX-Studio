// Smooth slow motion: what the core knows of a clip's (GET /api/smooth), and the job that makes it.
import { useEffect, useState } from 'react'
import type { ClipItem } from '@ovs/project'
import { api } from '../api'
import { assetName } from '../media'
import { useStudio, type Job } from '../store'
import { useSmoothMade } from './made'

/** What `/api/smooth` says of a clip. */
export type SmoothStatus = {
  /** Some of it plays slower than it was filmed. */
  useful: boolean
  /** The file's own frames do not suffice. */
  needsModel: boolean
  /** The installed model that makes those in between. */
  model: { id: string; name: string } | null
  /** All it shows is made. */
  ready: boolean
  /** How long making it takes here; null until that was measured on this PC, and when it is ready. */
  seconds: number | null
}

const live = (j: Job) => j.state === 'running' || j.state === 'queued'
const smoothing = (j: Job) => j.kind === 'smooth' || j.kind === 'smooth-own'

/** The job that makes the clip's file smooth. */
export function smoothingOf(jobs: readonly Job[], clip: ClipItem): Job | undefined {
  const asset = useStudio.getState().project?.assets[clip.asset]
  const file = asset && assetName(asset)
  return jobs.find((j) => smoothing(j) && live(j) && j.subject === file)
}

/** The status of `clip`, asked again when it changes, when `of` does and when such a job ended. `now`: it is of the clip as
 *  it is; meanwhile the one before stands. */
export function useSmoothStatus(sequence: string, clip: ClipItem, of: string): { status: SmoothStatus | null; now: boolean } {
  const made = useSmoothMade((s) => s.n)
  const url = `/api/smooth?sequence=${encodeURIComponent(sequence)}&item=${encodeURIComponent(clip.id)}`
  const key = [url, clip.version, of, made].join(' ')
  const [got, set] = useState<{ url: string; key: string; status: SmoothStatus | null } | null>(null)
  useEffect(() => {
    let live = true
    const take = (status: SmoothStatus | null) => live && set({ url, key, status })
    api.get<SmoothStatus>(url).then(take, () => take(null))
    return () => {
      live = false
    }
  }, [url, key])
  return { status: got?.url === url ? got.status : null, now: got?.key === key }
}

// One that ended: the preview asks for its file, wherever it was started.
useStudio.subscribe((s, was) => {
  if (s.jobs === was.jobs) return
  if (s.jobs.some((j) => smoothing(j) && !live(j) && was.jobs.some((p) => p.id === j.id && live(p)))) useSmoothMade.setState((t) => ({ n: t.n + 1 }))
})

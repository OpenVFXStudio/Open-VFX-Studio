// The Noise section's own state: which clip is heard as it was before its noise tools, and what the core knows of a
// clip's noise (GET /api/noise).
import { useEffect, useState } from 'react'
import { create } from 'zustand'
import { api } from '../api'
import { assetName } from '../media'
import { madeMediaChanged } from '../preview/player'
import { useStudio, type Job } from '../store'
import type { SoundClip } from './inspected'
import { useBefore } from './before'

/** Plays `item` without its noise tools, or (null) every clip as it is. */
export function hearBefore(item: string | null): void {
  if (useBefore.getState().item === item) return
  useBefore.setState({ item })
  madeMediaChanged() // the preview's layers are worked out again
}

/** What `/api/noise` says of a clip. */
export type NoiseStatus = {
  /** The noise comes and goes; null: not measured yet. */
  unsteady: boolean | null
  /** The installed model that removes noise; `oneVoice`: it can keep the main voice alone. */
  model: { id: string; name: string; oneVoice: boolean } | null
  /** Whether all that the clip plays is cleaned, for each choice of who to keep. */
  cleaned: { everyone: boolean; oneVoice: boolean }
  /** What the clip has was cleaned by another model than the one installed now. */
  older: boolean
  /** How long cleaning the clip so takes here; null until that was measured on this PC, and when nothing is left to do. */
  seconds: { everyone: number | null; oneVoice: number | null }
}

const live = (j: Job) => j.state === 'running' || j.state === 'queued'
const cleaning = (j: Job) => j.kind === 'clean-sound'
/** The job that removes the noise of the clip's file. */
export function cleaningOf(jobs: readonly Job[], clip: SoundClip): Job | undefined {
  const asset = clip.project.assets[clip.item.asset]
  const file = asset && assetName(asset)
  return jobs.find((j) => cleaning(j) && live(j) && j.subject === file)
}

/** Bumped when something it says may have changed besides the clip. */
export const useNoiseTold = create<{ n: number }>(() => ({ n: 0 }))

/** The status of `clip`, asked again when `of` changes; null until it is there. */
export function useNoiseStatus(clip: SoundClip, of: string): NoiseStatus | null {
  const told = useNoiseTold((s) => s.n)
  const url = `/api/noise?sequence=${encodeURIComponent(clip.sequence.id)}&item=${encodeURIComponent(clip.item.id)}`
  const [status, setStatus] = useState<{ url: string; s: NoiseStatus } | null>(null)
  useEffect(() => {
    let live = true
    api.get<NoiseStatus>(url).then(
      (s) => live && setStatus({ url, s }),
      () => live && setStatus(null),
    )
    return () => {
      live = false
    }
  }, [url, of, told])
  return status?.url === url ? status.s : null
}

// A cleaning that ended: what plays a cleaned sound asks for it again, wherever it was started.
useStudio.subscribe((s, was) => {
  if (s.jobs === was.jobs) return
  const ended = s.jobs.some((j) => cleaning(j) && !live(j) && was.jobs.some((p) => p.id === j.id && live(p)))
  if (!ended) return
  useNoiseTold.setState((t) => ({ n: t.n + 1 }))
  useBefore.setState((b) => ({ cleanings: b.cleanings + 1 }))
  madeMediaChanged()
})

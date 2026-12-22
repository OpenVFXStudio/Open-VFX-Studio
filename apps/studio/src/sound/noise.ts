// The Noise section's own state: which clip is heard as it was before its noise tools, and what the core knows of a
// clip's noise (GET /api/noise).
import { useEffect, useState } from 'react'
import { create } from 'zustand'
import { api } from '../api'
import { madeMediaChanged } from '../preview/player'
import type { SoundClip } from './inspected'
import { useBefore } from './before'

/** Plays `item` without its noise tools, or (null) every clip as it is. */
export function hearBefore(item: string | null): void {
  if (useBefore.getState().item === item) return
  useBefore.setState({ item })
  madeMediaChanged() // the preview's layers are worked out again
}

/** What `/api/noise` says of a clip. */
export type NoiseStatus = { /** The noise comes and goes; null: not measured yet. */ unsteady: boolean | null }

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

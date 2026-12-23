// The file the viewer shows in place of the timeline (SourceViewer.tsx), and where it is in it. This window's alone: only
// its marks are the project's. Nothing but the state is here, so whoever puts files on the timeline can ask for it.
import { create } from 'zustand'
import type { Asset } from '@ovs/project'

export interface Shown {
  /** The asset's id; null: the viewer shows the timeline. */
  asset: string | null
  /** The frame of the file on screen, in the project's rate. */
  at: number
  /** As the timeline's: 0 stands still, negative goes backwards. */
  rate: number
  /** Counts up when the place was set by hand, not by playing: the picture goes there. */
  seeks: number
  /** What of it is taken to the timeline; never neither. */
  picture: boolean
  sound: boolean
}
const NOTHING: Omit<Shown, 'seeks'> = { asset: null, at: 0, rate: 0, picture: true, sound: true }
export const useSource = create<Shown>(() => ({ ...NOTHING, seeks: 0 }))
export const clearShown = (): void => useSource.setState(NOTHING)

export const fileShown = (): boolean => useSource.getState().asset !== null
/** It has a picture and a sound, so one of them can be left out. */
export const hasBoth = (a: Pick<Asset, 'kind' | 'hasAudio'>): boolean => a.kind === 'video' && a.hasAudio
/** What of a file goes on the timeline: all, but for the one shown, whose switches say it. */
export function sidesOf(a: Asset): { picture: boolean; sound: boolean } {
  const s = useSource.getState()
  return s.asset === a.id && hasBoth(a) ? { picture: s.picture, sound: s.sound } : { picture: true, sound: true }
}

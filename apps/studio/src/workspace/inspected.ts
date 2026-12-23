// What the inspector shows: the first selected item, with what a part needs to know about it.
import type { Asset, Item, Project, Sequence, Track } from '@ovs/project'
import { useMemo } from 'react'
import { useStudio, type StudioState } from '../store'

export interface Inspected {
  project: Project
  sequence: Sequence
  track: Track
  item: Item
  /** A clip's file. */
  asset?: Asset
  /** It has a picture (a clip of a video or an image, a scene); on a sound track a video is only heard. */
  picture: boolean
  /** It has a look: colour and effects (a clip with a picture, an adjustment clip). */
  looks: boolean
  /** It has sound (a clip of a sound, or of a video with sound). */
  sound: boolean
}

type Of = Pick<StudioState, 'project' | 'sequences' | 'currentSequence' | 'selection'>
let last: { project: Project; sequence: Sequence; id: string; is: Inspected | null } | null = null

/** What is inspected, or null with nothing selected. For a `shows` of a part: `(s) => inspectedOf(s)?.sound ?? false`. */
export function inspectedOf(s: Of): Inspected | null {
  const { project } = s
  const sequence = s.currentSequence ? s.sequences.get(s.currentSequence) : undefined
  const id = s.selection[0]
  if (!project || !sequence || !id) return null
  // Asked by many parts on every frame of playback: the same answer until one of the three changes.
  if (last && last.project === project && last.sequence === sequence && last.id === id) return last.is
  last = { project, sequence, id, is: look(project, sequence, id) }
  return last.is
}
function look(project: Project, sequence: Sequence, id: string): Inspected | null {
  for (const track of sequence.tracks) {
    const item = track.items.find((i) => i.id === id)
    if (!item) continue
    const asset = item.type === 'clip' ? project.assets[item.asset] : undefined
    const seen = asset !== undefined && asset.kind !== 'audio' && track.kind !== 'audio'
    return {
      project,
      sequence,
      track,
      item,
      ...(asset ? { asset } : {}),
      picture: item.type === 'scene' || seen,
      looks: item.type === 'adjustment' || seen,
      sound: asset !== undefined && asset.kind !== 'image' && asset.hasAudio,
    }
  }
  return null
}

/** What is inspected, in a component (it renders again when that changes, not with the playhead). */
export function useInspected(): Inspected | null {
  const project = useStudio((s) => s.project)
  const sequences = useStudio((s) => s.sequences)
  const currentSequence = useStudio((s) => s.currentSequence)
  const selection = useStudio((s) => s.selection)
  return useMemo(() => inspectedOf({ project, sequences, currentSequence, selection }), [project, sequences, currentSequence, selection])
}

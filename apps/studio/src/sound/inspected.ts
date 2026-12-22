// The clip the Sound tab is about: the first selected item, when it is a clip with sound.
import type { ClipItem, Project, Sequence, Track } from '@ovs/project'
import { useMemo } from 'react'
import { useStudio, type StudioState } from '../store'

export type SoundClip = { project: Project; sequence: Sequence; track: Track; item: ClipItem }
type Of = Pick<StudioState, 'project' | 'sequences' | 'currentSequence' | 'selection'>

export function soundClipOf({ project, sequences, currentSequence, selection }: Of): SoundClip | null {
  const sequence = currentSequence ? sequences.get(currentSequence) : undefined
  if (!project || !sequence || !selection[0]) return null
  for (const track of sequence.tracks) {
    const item = track.items.find((i) => i.id === selection[0])
    if (!item) continue
    const asset = item.type === 'clip' ? project.assets[item.asset] : undefined
    return item.type === 'clip' && asset && asset.kind !== 'image' && asset.hasAudio ? { project, sequence, track, item } : null
  }
  return null
}

export function useSoundClip(): SoundClip | null {
  const project = useStudio((s) => s.project)
  const sequences = useStudio((s) => s.sequences)
  const currentSequence = useStudio((s) => s.currentSequence)
  const selection = useStudio((s) => s.selection)
  return useMemo(() => soundClipOf({ project, sequences, currentSequence, selection }), [project, sequences, currentSequence, selection])
}

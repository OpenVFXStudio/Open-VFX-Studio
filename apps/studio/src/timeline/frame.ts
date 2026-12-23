// The frame of the open timeline: a project's timelines may each have a size of their own.
import { useStudio, type StudioState } from '../store'

/** What a page's address says of its size: nothing where that is the project's, which is what the core takes. */
export const sizeQuery = (s: Pick<StudioState, 'sequences' | 'currentSequence'>): string => {
  const size = s.sequences.get(s.currentSequence ?? '')?.size
  return size ? `&size=${size.width}x${size.height}` : ''
}

export const useSizeQuery = (): string => useStudio(sizeQuery)

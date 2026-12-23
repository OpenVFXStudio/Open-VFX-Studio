// A part of the timeline played on its own, from its start to its end, without the loop or the range: what a list lets
// one hear (pauses/). Preview.tsx plays it; it is over when playback stops or goes elsewhere.
import { create } from 'zustand'

/** `id`: whose it is, so that a list can show which of its rows plays. `to`: the frame after the last. */
export type Part = { id: string; from: number; to: number }

/** What is played of it: nothing after the end of the video (0 for none). */
export const partSpan = ({ from, to }: Part, end: number) => ({ from, to: end > from ? Math.min(to, end) : to })

export const usePart = create<{ part: Part | null }>(() => ({ part: null }))
export const playPart = (part: Part): void => usePart.setState({ part })
/** Playback stops with it. */
export const endPart = (): void => {
  if (usePart.getState().part) usePart.setState({ part: null })
}

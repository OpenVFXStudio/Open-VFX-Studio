// Files of smooth slow motion the preview plays. The core answers only for what is made, so it is asked again when a job that
// makes them ended (state.ts counts those).
import { create } from 'zustand'

export const useSmoothMade = create<{ n: number }>(() => ({ n: 0 }))

/** The speed frame a smooth file begins with: it is named for those it holds, "<from>_<to>". */
export function firstOf(path: string): number | null {
  const m = /(-?\d+)_-?\d+\.\w+$/.exec(path)
  return m ? Number(m[1]) : null
}

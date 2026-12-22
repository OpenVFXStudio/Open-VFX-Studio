// The clip the preview plays without its noise tools (sound/noise.ts `hearBefore`), and how many cleanings ended. By itself,
// as the player model reads it.
import { create } from 'zustand'

export const useBefore = create<{ item: string | null; cleanings: number }>(() => ({ item: null, cleanings: 0 }))

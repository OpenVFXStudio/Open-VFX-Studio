// The clip the preview plays without its noise tools (sound/noise.ts `hearBefore`). By itself, as the player model reads it.
import { create } from 'zustand'

export const useBefore = create<{ item: string | null }>(() => ({ item: null }))

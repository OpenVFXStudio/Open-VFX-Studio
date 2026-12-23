// The preview's own settings: the review tool in use, whether the tools are folded to that one, and how loud the
// preview plays (on top of each clip's own volume; never part of the project or the render). Folding and the volume
// are kept across restarts (kept.ts).
import { create } from 'zustand'
import { readKept, writeKept } from '../kept'

/** The speeds beside Play. L doubles on from where it plays. */
export const SPEEDS = [1, 1.25, 1.5, 2] as const

export type Tool = 'select' | 'box' | 'pen' | 'comment'

const VOLUME_KEY = 'ovs.previewVolume'
const TOOLS_KEY = 'ovs.previewTools'

const read = readKept
const write = writeKept

const clamp01 = (v: number) => Math.min(1, Math.max(0, v))

function savedVolume(): number {
  const v = read(VOLUME_KEY)
  return v !== null && Number.isFinite(Number(v)) ? clamp01(Number(v)) : 1
}

type PreviewPrefs = {
  tool: Tool
  toolsOpen: boolean
  volume: number
  muted: boolean
  /** How fast Play plays: for this window, not kept (nobody wonders tomorrow why all goes too fast). */
  speed: number
  setSpeed(speed: number): void
  /** Silent for the time of a voice's recording (voice/), so that the microphone does not hear the project. */
  hushed: boolean
  setTool(tool: Tool): void
  setToolsOpen(open: boolean): void
  setVolume(volume: number): void
  setMuted(muted: boolean): void
}

export const usePreviewPrefs = create<PreviewPrefs>((set) => ({
  tool: 'select',
  toolsOpen: read(TOOLS_KEY) !== 'closed',
  volume: savedVolume(),
  muted: false,
  speed: 1,
  setSpeed: (speed) => set({ speed }),
  hushed: false,
  setTool: (tool) => set({ tool }),
  setToolsOpen: (toolsOpen) => {
    write(TOOLS_KEY, toolsOpen ? 'open' : 'closed')
    set({ toolsOpen })
  },
  setVolume: (v) => {
    const volume = clamp01(v)
    write(VOLUME_KEY, String(volume))
    set({ volume })
  },
  setMuted: (muted) => set({ muted }),
}))

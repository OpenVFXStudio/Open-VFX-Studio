// The editor's screen as the user has it: what is open and how large. This window's own, never the project's; kept
// across restarts (kept.ts). Only the user changes a size: selecting, hovering or an agent at work never does.
import { create } from 'zustand'
import { forgetKept, readKept, writeKept } from '../kept'
import { useStudio, type SideTab } from '../store'

/** A side panel's width: its first one, the least and the most, in CSS pixels. */
export const LIBRARY_W = { first: 316, min: 260, max: 520 }
export const INSPECTOR_W = { first: 330, min: 300, max: 520 }
/** The timeline's share of the window's height at first, its least height and the viewer's above it, in pixels (the same
 *  numbers as .grid's rows in styles/workspace.css). */
export const TIMELINE_H = { first: 0.4, min: 160, viewer: 220 }
/** A timeline panel's share of the timeline's height. */
export const UNDER = { first: 0.5, min: 0.25, max: 0.75 }
/** Under this width the library is only its rail, and opens over the viewer. */
export const NARROW = 1280

const KEY = { libraryOpen: 'ovs.library.open', inspectorOpen: 'ovs.inspector.open', libraryW: 'ovs.library.width', inspectorW: 'ovs.inspector.width', inspectorTab: 'ovs.inspector.tab', under: 'ovs.timeline.panel', underShare: 'ovs.timeline.panelShare', timelineShare: 'ovs.timeline.share' } as const

const clamp = (v: number, r: { min: number; max: number }) => Math.min(r.max, Math.max(r.min, v))
function keptNumber(key: string, r: { first: number; min: number; max: number }): number {
  const v = Number(readKept(key) || NaN)
  return Number.isFinite(v) ? clamp(v, r) : r.first
}

export interface Workspace {
  /** The library beside its rail. In a narrow window it opens over the viewer instead (`libraryOver`), and starts shut. */
  libraryOpen: boolean
  libraryOver: boolean
  libraryW: number
  inspectorOpen: boolean
  inspectorW: number
  /** The inspector's tab the user chose (one that does not fit what is selected gives way while it is). */
  inspectorTab: string
  /** The timeline panel that is open (registry.ts, `place: 'under'`), and its share of the timeline's height. */
  under: string | null
  underShare: number
  /** The timeline's share of the window's height. */
  timelineShare: number
  setLibraryOpen(open: boolean): void
  setLibraryOver(open: boolean): void
  setLibraryW(px: number): void
  setInspectorOpen(open: boolean): void
  setInspectorW(px: number): void
  setInspectorTab(id: string): void
  setUnder(id: string | null): void
  setUnderShare(share: number): void
  setTimelineShare(share: number): void
}

const first = () => ({
  libraryOpen: readKept(KEY.libraryOpen) !== '0',
  libraryOver: false,
  libraryW: keptNumber(KEY.libraryW, LIBRARY_W),
  inspectorOpen: readKept(KEY.inspectorOpen) !== '0',
  inspectorW: keptNumber(KEY.inspectorW, INSPECTOR_W),
  inspectorTab: readKept(KEY.inspectorTab) || 'video',
  under: readKept(KEY.under) || null,
  underShare: keptNumber(KEY.underShare, UNDER),
  timelineShare: keptNumber(KEY.timelineShare, { first: TIMELINE_H.first, min: 0.05, max: 0.95 }),
})

export const useWorkspace = create<Workspace>((set) => ({
  ...first(),
  setLibraryOpen: (libraryOpen) => {
    writeKept(KEY.libraryOpen, libraryOpen ? '1' : '0')
    set({ libraryOpen })
  },
  setLibraryOver: (libraryOver) => set({ libraryOver }),
  setLibraryW: (px) => {
    const libraryW = Math.round(clamp(px, LIBRARY_W))
    writeKept(KEY.libraryW, String(libraryW))
    set({ libraryW })
  },
  setInspectorOpen: (inspectorOpen) => {
    writeKept(KEY.inspectorOpen, inspectorOpen ? '1' : '0')
    set({ inspectorOpen })
  },
  setInspectorW: (px) => {
    const inspectorW = Math.round(clamp(px, INSPECTOR_W))
    writeKept(KEY.inspectorW, String(inspectorW))
    set({ inspectorW })
  },
  setInspectorTab: (inspectorTab) => {
    writeKept(KEY.inspectorTab, inspectorTab)
    set({ inspectorTab })
  },
  setUnder: (under) => {
    writeKept(KEY.under, under ?? '')
    set({ under })
  },
  setUnderShare: (share) => {
    const underShare = Math.round(clamp(share, UNDER) * 1000) / 1000
    writeKept(KEY.underShare, String(underShare))
    set({ underShare })
  },
  setTimelineShare: (share) => {
    const timelineShare = Math.round(share * 1000) / 1000
    writeKept(KEY.timelineShare, String(timelineShare))
    set({ timelineShare })
  },
}))

/** Reads what is kept again. */
export const rereadWorkspace = (): void => useWorkspace.setState(first())
/** The first sizes, the library and the inspector open, no panel under the tracks. */
export function resetWorkspace(): void {
  for (const key of Object.values(KEY)) forgetKept(key)
  rereadWorkspace()
}

/** Whether the window is too narrow for the library beside its rail. */
export const isNarrow = (): boolean => (typeof window === 'undefined' ? false : (window.innerWidth || NARROW) < NARROW)

/** Shows a section of the library, opening the library where it is shut. */
export function openLibrary(id: SideTab): void {
  useStudio.getState().setTab(id)
  const w = useWorkspace.getState()
  if (isNarrow()) w.setLibraryOver(true)
  else if (!w.libraryOpen) w.setLibraryOpen(true)
}
/** Whether the library is open: beside its rail, or over the viewer in a narrow window. */
export const libraryShown = (): boolean => (isNarrow() ? useWorkspace.getState().libraryOver : useWorkspace.getState().libraryOpen)
export function toggleLibrary(): void {
  const w = useWorkspace.getState()
  if (isNarrow()) w.setLibraryOver(!w.libraryOver)
  else w.setLibraryOpen(!w.libraryOpen)
}
/** Shows a tab of the inspector, opening the inspector where it is shut. */
export function openInspector(tab: string): void {
  const w = useWorkspace.getState()
  w.setInspectorTab(tab)
  if (!w.inspectorOpen) w.setInspectorOpen(true)
}
/** Opens a panel under the tracks, or shuts it when it is the open one. */
export function toggleTimelinePanel(id: string): void {
  const w = useWorkspace.getState()
  w.setUnder(w.under === id ? null : id)
}

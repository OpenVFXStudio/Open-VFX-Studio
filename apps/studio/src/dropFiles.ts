// Files dropped from the system's file manager (Explorer, Finder) onto OVS: imported into the project; dropped on the
// timeline, also placed there, one after another from the drop point; with no project open they make one. The desktop shell says each file's path
// (webUtils.getPathForFile); a browser has none, so a drop there does nothing.
import { useEffect } from 'react'
import { create } from 'zustand'
import { itemEnd, type Asset, type Marks, type Op, type Sequence } from '@ovs/project'
import { api } from './api'
import { plainError } from './errors'
import { t } from './i18n'
import { addToTimelineOps } from './media'
import { projectFromFiles } from './newProject'
import { HUMAN, useStudio } from './store'
import { bringIn, isSubtitles } from './subtitles/files'
import { showAllMedia } from './workspace/find'
import { openLibrary } from './workspace/state'

type PathBridge = { pathOf?: (file: File) => string }

/** Whether files are held over the window where a drop imports them: the Media panel lights up. */
export const useFilesOver = create<{ over: boolean }>(() => ({ over: false }))
const light = (over: boolean) => {
  if (useFilesOver.getState().over !== over) useFilesOver.setState({ over })
}

/** Whether a drag carries files from the system (not a clip from the Media tab). */
export const hasFiles = (dt: DataTransfer | null | undefined): boolean => !!dt && Array.from(dt.types ?? []).includes('Files')

/** The dropped files' paths, from the desktop shell; none outside it. */
export function droppedPaths(dt: DataTransfer): string[] {
  const pathOf = (globalThis as { ovsDesktop?: PathBridge }).ovsDesktop?.pathOf
  if (!pathOf) return []
  return Array.from(dt.files ?? [])
    .map((f) => {
      try {
        return pathOf(f)
      } catch {
        return ''
      }
    })
    .filter((p) => !!p)
}

/** The ops that put `assets` one after another from `at`, on `track` when it has room (else the next that fits, or a
 *  new one): each clip starts where the one before ends. */
export function dropOps(seq: Sequence, assets: Asset[], fps: number, place: { at: number; track?: string; part?: Marks }): Op[] {
  let cur: Sequence = seq
  let at = Math.max(0, Math.round(place.at))
  const all: Op[] = []
  for (const asset of assets) {
    const ops = addToTimelineOps(cur, asset, fps, { at, ...(place.track ? { track: place.track } : {}), ...(place.part ? { part: place.part } : {}) })
    if (!ops.length) continue
    all.push(...ops)
    // What the next clip sees: this one's track (new or not) with this clip on it.
    let tracks = cur.tracks
    for (const op of ops) {
      if (op.op === 'addTrack') tracks = [...tracks, { id: op.id!, kind: op.kind, name: op.name ?? '', muted: false, items: [] }]
      if (op.op === 'moveTrack') {
        const moved = tracks.find((tr) => tr.id === op.track)!
        tracks = tracks.filter((tr) => tr !== moved)
        tracks.splice(op.index!, 0, moved)
      }
      if (op.op === 'addItem') {
        const item = { ...op.item, id: `drop-${all.length}`, version: 1 } as Sequence['tracks'][number]['items'][number]
        tracks = tracks.map((tr) => (tr.id === op.track ? { ...tr, items: [...tr.items, item].sort((a, b) => a.start - b.start) } : tr))
        at = itemEnd(item)
      }
    }
    cur = { ...cur, tracks }
  }
  return all
}

/** Imports the dropped files into the open project; with `place`, puts them on the timeline there, else shows the Media
 *  tab. A subtitle file becomes captions wherever it is dropped. */
export async function importDropped(dropped: string[], place?: { at: number; track?: string }): Promise<void> {
  const st = useStudio.getState()
  if (!st.project) {
    if (dropped.length) await projectFromFiles(dropped)
    return
  }
  // The timeline they were dropped on: another may be open by the time they are here.
  const on = st.currentSequence
  const subtitles = dropped.filter(isSubtitles)
  if (subtitles.length) await bringIn(subtitles, place?.at)
  const paths = dropped.filter((p) => !isSubtitles(p))
  if (!paths.length) return
  try {
    const { assets } = await api.post<{ assets: Asset[] }>('/api/import', { paths, actor: HUMAN })
    // A clip needs its asset known here first: when the live update has not brought them yet, ask for the project.
    if (place && assets.some((x) => !useStudio.getState().project?.assets[x.id])) await useStudio.getState().resync()
    const now = useStudio.getState()
    const seq = on ? now.sequences.get(on) : undefined
    if (now.dir !== st.dir) return
    if (place && seq && now.project) {
      const ops = dropOps(seq, assets, now.project.fps, place)
      if (ops.length) await now.applyLocal(ops)
    } else {
      showAllMedia()
      openLibrary('media')
    }
  } catch (err) {
    useStudio.getState().showToast(plainError(err, t()))
  }
}

/** Files dropped anywhere in the window are imported (the timeline places its own first); without this the window
 *  would open the file instead. */
export function useFileDrop(): void {
  useEffect(() => {
    const over = (e: DragEvent) => {
      if (!hasFiles(e.dataTransfer)) return
      // The timeline has taken it: the clips go there.
      light(!e.defaultPrevented)
      e.preventDefault()
      if (e.dataTransfer) e.dataTransfer.dropEffect = 'copy'
    }
    // Out of the window, or given up with Escape: nothing is entered instead.
    const leave = (e: DragEvent) => {
      if (!e.relatedTarget) light(false)
    }
    const drop = (e: DragEvent) => {
      light(false)
      if (!hasFiles(e.dataTransfer)) return
      // The timeline took it (and placed the clips): only keep the window from opening the file.
      const taken = e.defaultPrevented
      e.preventDefault()
      if (!taken && e.dataTransfer) void importDropped(droppedPaths(e.dataTransfer))
    }
    window.addEventListener('dragover', over)
    window.addEventListener('dragleave', leave)
    window.addEventListener('drop', drop)
    return () => {
      window.removeEventListener('dragover', over)
      window.removeEventListener('dragleave', leave)
      window.removeEventListener('drop', drop)
      light(false)
    }
  }, [])
}

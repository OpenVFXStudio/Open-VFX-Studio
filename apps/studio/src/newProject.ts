// A new project in one step, from the home screen: a click on a shape, or files dropped where no project is open. The
// core finds the name and folder (`GET /api/project/suggest`), and lays the files on the timeline.
import { useEffect, useState } from 'react'
import { createProject, showOpened } from './actions'
import { api, ApiError } from './api'
import { baseName } from './desktop'
import { hasFiles } from './dropFiles'
import { plainError } from './errors'
import { t } from './i18n'
import { formats } from './i18n/format'
import { mayLeave } from './leaving'
import { HUMAN, useStudio } from './store'
import { bringIn, isSubtitles } from './subtitles/files'

/** The rate of a project no file has said one for. */
export const DEFAULT_FPS = 30

export type Suggested = { name: string; dir: string; parent: string }
/** A free name and folder for a project called `name`, where the person's projects are. */
export const suggestProject = (name: string): Promise<Suggested> => api.get<Suggested>(`/api/project/suggest?${new URLSearchParams({ name })}`)

// One at a time: a second click, or files dropped meanwhile, would make a second project.
let making = false
async function once(make: () => Promise<boolean>): Promise<boolean> {
  if (making) return false
  making = true
  try {
    return await make()
  } finally {
    making = false
  }
}

/** Makes and opens a project of this size, without a dialog. False (and a toast) when it cannot be made. */
export const startProject = (size: { width: number; height: number }): Promise<boolean> =>
  once(() => createProject({ name: t().newProject.untitled, fps: DEFAULT_FPS, width: size.width, height: size.height }))

type Refused = { path: string; why: 'missing' | 'folder' | 'unreadable' | 'empty' }

/** Says which files were left out: at most three names, then how many more. */
function sayLeftOut(refused: Refused[]): void {
  if (!refused.length) return
  const names = refused.slice(0, 3).map((r) => baseName(r.path))
  useStudio.getState().showToast(t().drop.leftOut(formats().list(names), Math.max(0, refused.length - 3)))
}

/** Makes and opens a project of these files: the name, shape and rate of the first video, one after another on the
 *  timeline; subtitles among them become captions. False (and a toast) when none can be used. */
export async function projectFromFiles(paths: string[]): Promise<boolean> {
  const say = useStudio.getState().showToast
  const subtitles = paths.filter(isSubtitles)
  const files = paths.filter((p) => !isSubtitles(p))
  if (!files.length) {
    if (subtitles.length) say(t().drop.noProject)
    return false
  }
  const made = await once(async () => {
    if (!(await mayLeave('create'))) return false
    try {
      const { refused } = await api.post<{ refused?: Refused[] }>('/api/project/create', { files, actor: HUMAN })
      await showOpened()
      sayLeftOut(refused ?? [])
      return true
    } catch (err) {
      const refused = err instanceof ApiError && err.error.code === 'NoUsableFiles' ? (err.error as { refused?: Refused[] }).refused : undefined
      say(refused?.length && refused.every((r) => r.why === 'folder') ? t().drop.folder : plainError(err, t()))
      return false
    }
  })
  // They may ask how their letters are written: the project is made whatever the answer.
  if (made && subtitles.length) await bringIn(subtitles, 0)
  return made
}

/** Whether files from Explorer or Finder are held over the window. */
export function useFilesOver(): boolean {
  const [over, setOver] = useState(false)
  useEffect(() => {
    const enter = (e: DragEvent) => hasFiles(e.dataTransfer) && setOver(true)
    // Without a related target the pointer (or Escape) took them out of the window, not to another part of the page.
    const leave = (e: DragEvent) => !e.relatedTarget && setOver(false)
    const drop = () => setOver(false)
    window.addEventListener('dragover', enter)
    window.addEventListener('dragleave', leave)
    // Before whoever takes the files, who may keep the drop to themselves.
    window.addEventListener('drop', drop, true)
    return () => {
      window.removeEventListener('dragover', enter)
      window.removeEventListener('dragleave', leave)
      window.removeEventListener('drop', drop, true)
    }
  }, [])
  return over
}

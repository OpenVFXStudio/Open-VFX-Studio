// Project actions shared by the project bar, the welcome screen and the Media tab: new/open/close project, import
// media, render. In the desktop app they open the system picker; in a browser they show the typed-path prompt.
import { api, ApiError } from './api'
import { plainError } from './errors'
import { baseName, hasPickers, pick, type PickRequest } from './desktop'
import { t } from './i18n'
import { formats } from './i18n/format'
import { jobLine } from './panels/JobsPanel'
import { askLicences, hasLicenceNews } from './panels/LicenceCheckDialog'
import { HUMAN, useStudio, type LicenceNotes, type PathAction } from './store'
import { askConfirm } from './ui/ConfirmDialog'
import { showAllMedia } from './workspace/find'
import { openLibrary } from './workspace/state'

/**
 * On the welcome screen, the agent may be in the middle of a task: opening a project now would let its remaining
 * steps edit that project. Asks first; yes stops the agent. True when the project may open.
 */
async function welcomeAgentLetsGo(): Promise<boolean> {
  const st = useStudio.getState()
  const busy = st.chat.status.state === 'working' || st.chat.status.queued > 0
  if (st.project || !busy) return true
  const m = t()
  if (!(await askConfirm(m.conversations.openWhileWorking, m.conversations.stopAndOpen))) return false
  await api.post('/api/chat/stop').catch(() => undefined)
  return true
}

/** `<project folder>/<project name>.mp4`, with characters Windows refuses in file names replaced. */
export function suggestedRenderPath(dir: string | null, name: string | undefined): string | undefined {
  if (!dir) return undefined
  const sep = dir.includes('\\') && !dir.includes('/') ? '\\' : '/'
  const file = `${(name ?? 'video').replace(/[<>:"/\\|?*]/g, '-').trim() || 'video'}.mp4`
  return `${dir.replace(/[\\/]+$/, '')}${sep}${file}`
}

/** The dialog to show; `lang` so the desktop shell titles it in the studio's language. */
function pickRequest(kind: PathAction): PickRequest {
  const lang = useStudio.getState().lang
  if (kind === 'new') return { kind: 'newProject', lang }
  if (kind === 'open') return { kind: 'openProject', lang }
  if (kind === 'import') return { kind: 'importMedia', lang }
  const st = useStudio.getState()
  const defaultPath = suggestedRenderPath(st.dir, st.project?.name)
  return defaultPath ? { kind: 'renderTo', defaultPath, lang } : { kind: 'renderTo', lang }
}

/** After a project opened: a fresh selection and playhead (the control editor and the guides, which held the last
 *  project's asset ids, go first), its state loaded, the Media tab. */
async function showOpened(): Promise<void> {
  useStudio.setState({ controlEdit: null, guides: {} })
  const st = useStudio.getState()
  st.setSelection([])
  st.setPlayhead(0)
  await st.load()
  st.setTab('media')
}

export type NewProject = { dir: string; name: string; fps: number; width: number; height: number; style?: string }

/** Makes and opens a project (the New project dialog). False (and a toast) when the core refuses. */
export async function createProject(p: NewProject): Promise<boolean> {
  if (!(await welcomeAgentLetsGo())) return false
  try {
    await api.post('/api/project/create', p)
    await showOpened()
    return true
  } catch (err) {
    useStudio.getState().showToast(plainError(err, t()))
    return false
  }
}

/** Runs `kind` with the chosen paths. False (and a toast) when the core refuses. */
export async function perform(kind: PathAction, paths: string[]): Promise<boolean> {
  const st = useStudio.getState()
  const first = paths[0]
  if (!first) return false
  if ((kind === 'open' || kind === 'new') && !(await welcomeAgentLetsGo())) return false
  try {
    if (kind === 'open') await api.post('/api/project/open', { dir: first })
    else if (kind === 'new') await api.post('/api/project/create', { dir: first, name: baseName(first) || 'Untitled' })
    else if (kind === 'import') await api.post('/api/import', { paths, actor: HUMAN })
    else await api.post('/api/render', { outFile: first })
    if (kind === 'open' || kind === 'new') await showOpened()
    else {
      // What was just brought in is in sight, whatever was searched for before.
      if (kind === 'import') showAllMedia()
      openLibrary(kind === 'import' ? 'media' : 'jobs')
    }
    return true
  } catch (err) {
    st.showToast(plainError(err, t()))
    return false
  }
}

/** Jobs that are not the open project's (the core's `APP_WIDE_JOBS`): they never hold Close project. */
const APP_WIDE_JOBS = ['install', 'install-model', 'install-addon', 'install-scene-package', 'agent-model', 'move-models']
const LIVE = ['queued', 'running']

/** Why the core would not close the project, in the user's language (the jobs it waits for named as Jobs names them). */
function closeRefusal(err: unknown): string {
  const m = t()
  if (!(err instanceof ApiError)) return plainError(err, m)
  const code = err.error.code
  if (code === 'AgentWorking') return m.menu.closeAgentWorking
  if (code === 'RecordingRunning') return m.menu.closeRecording
  if (code === 'JobsRunning') {
    const names = useStudio
      .getState()
      .jobs.filter((j) => LIVE.includes(j.state) && !APP_WIDE_JOBS.includes(j.kind))
      .map((j) => jobLine(j, m))
    if (names.length) return m.menu.closeJobsRunning(formats().list(names.slice(0, 3)), Math.max(0, names.length - 3))
  }
  return plainError(err, m)
}

/** File › Close project (Ctrl+W): back to the welcome screen. A recording that is recording goes on (it is saved into
 *  this project). False (and a toast saying why) when the core refuses: the agent works, the project's jobs run, or a
 *  recording is starting or being saved. */
export async function closeProject(): Promise<boolean> {
  const st = useStudio.getState()
  if (!st.project) return false
  // Pose edits in the control editor not kept yet: asked first, as leaving the editor does.
  if (st.controlEdit?.dirty) {
    const m = t()
    if (!(await askConfirm(m.control.discard, m.control.discardOk, m.control.keepEditing, true))) return false
  }
  try {
    await api.post('/api/project/close', {})
  } catch (err) {
    useStudio.getState().showToast(closeRefusal(err))
    return false
  }
  useStudio.setState({ pathPrompt: null })
  await useStudio.getState().load()
  return true
}

/**
 * Before a render: what the video's models and add-ons allow (plan 2c, Decision 16). True when the render may go on:
 * nothing to say, the check could not be made (an older core, an error: rendering is never blocked by it), or the user
 * picked Render anyway.
 */
async function licencesLetRender(): Promise<boolean> {
  const sequence = useStudio.getState().project?.mainSequence
  if (!sequence) return true
  let notes: LicenceNotes
  try {
    notes = await api.get<LicenceNotes>(`/api/render/licences?sequence=${encodeURIComponent(sequence)}`)
  } catch {
    return true
  }
  if (!notes || !Array.isArray(notes.items) || !Array.isArray(notes.credits) || !hasLicenceNews(notes)) return true
  return askLicences(notes)
}

/**
 * Starts an action: New project opens its dialog; the others the system picker in the desktop app (nothing happens
 * when cancelled), else the path prompt.
 */
export async function startAction(kind: PathAction): Promise<void> {
  if (kind === 'new') return useStudio.getState().setNewProjectOpen(true)
  // Render: after the licence notes, the Render video dialog (size, quality, where; spec 2026-12-12-render-dialog).
  if (kind === 'render') return void ((await licencesLetRender()) && useStudio.getState().setRenderOpen(true))
  if (!hasPickers()) return useStudio.getState().setPathPrompt(kind)
  const paths = await pick(pickRequest(kind))
  if (paths.length) await perform(kind, paths)
}

/** Splits the typed prompt value into paths (import takes several). */
export const typedPaths = (kind: PathAction, value: string): string[] =>
  kind === 'import' ? value.split(/[\n,]/).map((p) => p.trim()).filter(Boolean) : [value.trim()].filter(Boolean)

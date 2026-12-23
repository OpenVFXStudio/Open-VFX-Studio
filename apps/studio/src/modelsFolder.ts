// The folder with the downloaded models: where it is, whether it can be used now, and what a move left
// (crates/ovs-core/src/models/folder_routes.rs).
import { useCallback, useEffect, useState } from 'react'
import { api } from './api'
import { plainError } from './errors'
import { t, type Messages } from './i18n'
import { formats } from './i18n/format'
import { useStudio, type Job } from './store'
import { askConfirm } from './ui/ConfirmDialog'

export type FolderLeft = { state: 'old' | 'copy'; folder: string; usual: boolean; /** False: its drive is not connected; it is kept in mind. */ there: boolean; /** It is there, and another OVS uses it by now. */ taken?: boolean; bytes: number; why: string | null; file: string | null }
export type ModelsFolder = { folder: string | null; usual: boolean; there: boolean; moving: boolean; left?: FolderLeft }
export type FolderLook = { folder: string; usual: boolean; bytes: number; free: number; slow?: 'disk' | 'usb'; detachable: boolean; others: string[]; holds?: number; resumes: boolean }

/** The kind of the job that moves them. */
export const MOVE = 'move-models'
/** Said when the folder changed: Settings and the notice both show it. */
export const CHANGED = 'ovs:models-folder'
export const changed = () => window.dispatchEvent(new Event(CHANGED))
/** How often that was since this showed: what lists the installed models reads them again then. */
export function useFolderChanges(): number {
  const [n, setN] = useState(0)
  useEffect(() => {
    const on = () => setN((x) => x + 1)
    window.addEventListener(CHANGED, on)
    return () => window.removeEventListener(CHANGED, on)
  }, [])
  return n
}

/** Settings opens at Storage, further down, for who comes to move the models. */
export const toStorage = { wanted: false }

/** Bytes in the units Windows shows, one decimal under 10. */
export const sizeOf = (bytes: number): string => {
  const f = formats()
  const [gb, mb] = [bytes / 1024 ** 3, bytes / 1024 ** 2]
  return gb >= 1 ? f.gb(gb, gb < 10 ? 1 : 0) : mb >= 1 ? f.mb(Math.round(mb)) : f.kb(Math.ceil(bytes / 1024))
}

export const movingJob = (jobs: Job[]): Job | undefined => jobs.find((j) => j.kind === MOVE && (j.state === 'queued' || j.state === 'running'))

/** The folder now; read again when a move starts or ends and when something here changed it. Null until read. */
export function useModelsFolder(): ModelsFolder | null {
  const [v, setV] = useState<ModelsFolder | null>(null)
  const live = useStudio((s) => movingJob(s.jobs)?.id)
  const read = useCallback(() => {
    void api
      .get<ModelsFolder>('/api/models/folder')
      .then((x) => setV(typeof x?.there === 'boolean' ? x : null))
      .catch(() => undefined)
  }, [])
  useEffect(read, [read, live])
  useEffect(() => {
    window.addEventListener(CHANGED, read)
    return () => window.removeEventListener(CHANGED, read)
  }, [read])
  return v
}

const post = async <T>(what: string, body: unknown = {}): Promise<T | null> => {
  try {
    return await api.post<T>(`/api/models/folder/${what}`, body)
  } catch (e) {
    useStudio.getState().showToast(plainError(e, t()))
    return null
  } finally {
    changed()
  }
}

/** No folder: the usual one. False when it did not start. */
export async function startMove(folder: string | undefined): Promise<boolean> {
  const j = await post<Job>('move', folder === undefined ? {} : { folder })
  if (j) useStudio.setState((s) => ({ jobs: s.jobs.some((x) => x.id === j.id) ? s.jobs : [...s.jobs, j] }))
  return j !== null
}
/** A folder that has OVS's models already: used from now on, nothing copied. */
export const adoptFolder = async (folder: string): Promise<boolean> => (await post('use', { folder })) !== null

export async function lookAgain(): Promise<void> {
  const v = await post<ModelsFolder>('again')
  if (v && (!v.there || (v.left?.there === false && !v.left.taken))) useStudio.getState().showToast(t().storage.stillAway)
}
export async function backToUsual(): Promise<void> {
  const m = t().storage
  if (await askConfirm(m.usualAsk, m.useUsual)) await post('usual')
}

type Deleted = { bytes: number; kept: string[]; /** The folder is not there: nothing was deleted. */ away?: boolean }
/** What was freed, and the files that stayed, by name. */
const freed = (d: Deleted, left: FolderLeft, m: Messages): string => {
  if (d.away) return m.storage.leftAway(left.folder)
  if (!d.kept.length) return m.storage.deleted(sizeOf(d.bytes))
  const names = formats().list(d.kept.slice(0, 3).map((p) => p.split(/[\\/]/).at(-1) ?? p))
  return formats().sentences([m.storage.deleted(sizeOf(d.bytes)), m.storage.kept(d.kept.length), `${names}${d.kept.length > 3 ? '…' : ''}`])
}
/** Asks, then deletes the old folder's models, or what a stopped move had copied. */
export async function deleteLeft(left: FolderLeft): Promise<void> {
  const m = t().storage
  const yes = left.state === 'old' ? await askConfirm(m.deleteOldAsk(left.folder, sizeOf(left.bytes)), m.deleteOld, undefined, true) : await askConfirm(m.deleteCopyAsk(left.folder), m.deleteCopy, undefined, true)
  if (!yes) return
  const d = await post<Deleted>(left.state === 'old' ? 'old/delete' : 'copy/delete')
  if (d) useStudio.getState().showToast(freed(d, left, t()))
}
export const keepOld = () => void post('old/keep')
export const goOn = (left: FolderLeft) => startMove(left.usual ? undefined : left.folder)

/** Why the last move stopped; nothing written down: it was ended from outside. */
export const whyStopped = (left: FolderLeft, m: Messages): string => {
  const w = m.storage.why
  return left.why && Object.hasOwn(w, left.why) ? w[left.why as keyof typeof w] : w.ended
}

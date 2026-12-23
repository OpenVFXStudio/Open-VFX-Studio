// The projects of the home screen: `GET /api/recent`, read again whenever the core says the list changed.
import { useCallback, useEffect, useState } from 'react'
import { api, ApiError } from '../api'
import { hasPickers, pick } from '../desktop'
import { plainError } from '../errors'
import { t } from '../i18n'
import { formats } from '../i18n/format'
import { RECENT_EVENT, useStudio } from '../store'

/** The pictures of a project, made by the core when it is left; every address is complete. */
export type Picture = {
  /** The one that stands for it, and the same one small. */
  cover: string | null
  small?: string | null
  moments?: string[]
  /** A few silent seconds, only for the newest projects; `loopFrom`: where in it the cover is. */
  loop?: string | null
  loopFrom?: number
  width: number
  height: number
  /** How long the project's video is. */
  seconds?: number | null
  stamp?: string | number
}

export type Recent = {
  dir: string
  name: string
  openedAt: string
  id?: string | null
  /** Null while its drive has not answered: it may be there, so it is offered like any other. */
  exists: boolean | null
  /** Null when neither the list nor the project's file says. */
  fps?: number | null
  width?: number | null
  height?: number | null
  picture?: Picture | null
}

export const isGone = (r: Recent): boolean => r.exists === false

/** Width over height, 16:9 when nothing says. */
export const shapeOf = (r: Pick<Recent, 'width' | 'height'>): number => (r.width && r.height ? r.width / r.height : 16 / 9)

/** "Today", "Yesterday", "3 days ago", else the date. */
export function whenOpened(iso: string, now = new Date()): string {
  const when = new Date(iso)
  if (Number.isNaN(when.getTime())) return ''
  const day = (d: Date) => Math.floor(new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime() / 86_400_000)
  const days = day(now) - day(when)
  const m = t()
  if (days <= 0) return m.welcome.today
  if (days === 1) return m.welcome.yesterday
  if (days < 7) return m.welcome.daysAgo(days)
  return formats().date(when)
}

/** The list (null until it is read), and a way to read it again now. */
export function useRecent(): [Recent[] | null, () => void] {
  const [list, setList] = useState<Recent[] | null>(null)
  const [n, again] = useState(0)
  const read = useCallback(() => again((x) => x + 1), [])
  useEffect(() => {
    let live = true
    api
      .get<{ projects?: Recent[] }>('/api/recent')
      .then((r) => live && setList(r.projects ?? []))
      // A list that was read once stays: the next event brings it up to date.
      .catch(() => live && setList((was) => was ?? []))
    return () => {
      live = false
    }
  }, [n])
  useEffect(() => {
    window.addEventListener(RECENT_EVENT, read)
    return () => window.removeEventListener(RECENT_EVENT, read)
  }, [read])
  return [list, read]
}

/** Takes the project off the list; its files stay. */
export async function removeRecent(dir: string): Promise<void> {
  try {
    await api.post('/api/recent/remove', { dir })
  } catch (err) {
    useStudio.getState().showToast(plainError(err, t()))
  }
}

/** Whether a project that is gone can be shown where it is now (the desktop app's folder picker). */
export const canFind = (): boolean => hasPickers()

/** Asks where the project of `dir` is now; true when it was found there. */
export async function findRecent(dir: string): Promise<boolean> {
  const st = useStudio.getState()
  const [to] = await pick({ kind: 'openProject', lang: st.lang })
  if (!to) return false
  try {
    await api.post('/api/recent/find', { dir, to })
    return true
  } catch (err) {
    const code = err instanceof ApiError ? err.error.code : ''
    st.showToast(code === 'OtherProject' ? t().home.other : code === 'NotFound' ? t().home.noProject : plainError(err, t()))
    return false
  }
}

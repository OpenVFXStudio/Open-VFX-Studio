// Styles in the studio (spec 2026-12-11-styles-design.md; crates/ovs-core/src/styles/): how a kind of video is made
// (a document, prompt words, reference pictures, what it needs), kept per user in versions, one pinned per project.
// `GET /api/styles` lists them with this project's pin; Settings › Styles shows, renames, deletes, exports and imports
// them. Nothing in a style runs: the studio shows its document as text.
import { useEffect } from 'react'
import { api, ApiError } from './api'
import { hasPickers, pick } from './desktop'
import { t } from './i18n'
import { openSettings } from './panels/SettingsDialog'
import { HUMAN, useStudio } from './store'
import { readStyleList, type StyleEntry, type StyleList, type StylePin } from './styleList'
import { askConfirm } from './ui/ConfirmDialog'

export type { StyleEntry, StyleList, StylePin }

export type StyleActor = { kind: string; name: string }
export type RefKind = 'look' | 'cast' | 'other'
export type StyleRef = { file: string; sha256: string; kind: RefKind; label?: string }
export type StyleNeeds = {
  models: { id?: string; name: string; why?: string }[]
  looks: { name: string; why?: string }[]
  techniques: { name: string; what?: string }[]
  voices: { name: string; what?: string }[]
}
export type StyleVersion = { version: number; change?: string; at?: string; by?: StyleActor }
export type StyleHave = { models: { name: string; installed: boolean }[]; looks: { name: string; have: boolean }[]; techniques: { name: string; have: boolean }[] }
/** One version in full, with every version's line and what this PC has of its needs. */
export type StyleFull = {
  id: string
  name: string
  version: number
  description?: string
  doc: string
  words: Record<string, string>
  data?: Record<string, unknown>
  refs: StyleRef[]
  needs: StyleNeeds
  change?: string
  by?: StyleActor
  at?: string
  versions: StyleVersion[]
  have: StyleHave
}

const isObj = (v: unknown): v is Record<string, unknown> => !!v && typeof v === 'object' && !Array.isArray(v)
const str = (v: unknown): string | undefined => (typeof v === 'string' && v ? v : undefined)
const arr = (v: unknown): Record<string, unknown>[] => (Array.isArray(v) ? v.filter(isObj) : [])
const named = (v: unknown) => arr(v).filter((x) => typeof x.name === 'string')
const actor = (v: unknown): StyleActor | undefined => (isObj(v) && typeof v.kind === 'string' && typeof v.name === 'string' ? { kind: v.kind, name: v.name } : undefined)
const KINDS: RefKind[] = ['look', 'cast', 'other']
/** `{key: value}` with only the optional text fields that are there. */
const some = (o: Record<string, string | undefined>) => Object.fromEntries(Object.entries(o).filter(([, v]) => v !== undefined)) as Record<string, string>

/** A version as `GET /api/styles/{id}` gives it, every field checked (null: malformed). */
export function readStyle(v: unknown): StyleFull | null {
  if (!isObj(v) || typeof v.id !== 'string' || typeof v.name !== 'string' || typeof v.version !== 'number') return null
  const needs = isObj(v.needs) ? v.needs : {}
  const have = isObj(v.have) ? v.have : {}
  const by = actor(v.by)
  return {
    id: v.id,
    name: v.name,
    version: v.version,
    ...some({ description: str(v.description), change: str(v.change), at: str(v.at) }),
    doc: typeof v.doc === 'string' ? v.doc : '',
    words: isObj(v.words) ? (Object.fromEntries(Object.entries(v.words).filter(([, x]) => typeof x === 'string')) as Record<string, string>) : {},
    ...(isObj(v.data) ? { data: v.data } : {}),
    refs: arr(v.refs)
      .filter((r) => typeof r.file === 'string' && KINDS.includes(r.kind as RefKind))
      .map((r) => ({ file: r.file as string, sha256: typeof r.sha256 === 'string' ? r.sha256 : '', kind: r.kind as RefKind, ...some({ label: str(r.label) }) })),
    needs: {
      models: named(needs.models).map((n) => ({ name: n.name as string, ...some({ id: str(n.id), why: str(n.why) }) })),
      looks: named(needs.looks).map((n) => ({ name: n.name as string, ...some({ why: str(n.why) }) })),
      techniques: named(needs.techniques).map((n) => ({ name: n.name as string, ...some({ what: str(n.what) }) })),
      voices: named(needs.voices).map((n) => ({ name: n.name as string, ...some({ what: str(n.what) }) })),
    },
    ...(by ? { by } : {}),
    versions: arr(v.versions)
      .filter((x) => typeof x.version === 'number')
      .map((x) => {
        const who = actor(x.by)
        return { version: x.version as number, ...some({ change: str(x.change), at: str(x.at) }), ...(who ? { by: who } : {}) }
      }),
    have: {
      models: named(have.models).map((n) => ({ name: n.name as string, installed: n.installed === true })),
      looks: named(have.looks).map((n) => ({ name: n.name as string, have: n.have === true })),
      techniques: named(have.techniques).map((n) => ({ name: n.name as string, have: n.have === true })),
    },
  }
}

const route = (id: string) => `/api/styles/${encodeURIComponent(id)}`

/** `GET /api/styles`. */
export async function listStyles(): Promise<StyleList> {
  return readStyleList(await api.get<unknown>('/api/styles'))
}

let readSeq = 0
/** Reads the styles again (the newest answer wins); a failed read keeps what was there (or none). */
export async function loadStyles(): Promise<void> {
  const seq = ++readSeq
  try {
    const list = await listStyles()
    if (seq === readSeq) useStudio.setState({ styles: list })
  } catch {
    if (seq === readSeq && useStudio.getState().styles === null) useStudio.setState({ styles: { styles: [], pin: null } })
  }
}

/** One version in full (the newest without `version`). An answer that is not a style throws an error naming only the
 *  style (`id`): whoever shows it says "Couldn't read the style" around it. */
export async function getStyle(id: string, version?: number): Promise<StyleFull> {
  const s = readStyle(await api.get<unknown>(`${route(id)}${version ? `?version=${version}` : ''}`))
  if (!s) throw new Error(id)
  return s
}

/** A reference picture, fetched with the API token (usePreview); `max`: a smaller PNG at most that many pixels. */
export const refRoute = (id: string, file: string, max?: number) => `${route(id)}/ref/${encodeURIComponent(file)}${max ? `?max=${max}` : ''}`

/** The styles with this project's pin, read when shown, when another project opens, when this project's pin changes
 *  (Use, an undo, the agent) and when the window comes back to the front; the store reads them on every `styles`
 *  event (store.ts), which this follows. */
export function useStylesList(): StyleList | null {
  const list = useStudio((s) => s.styles)
  const dir = useStudio((s) => s.dir)
  const pin = useStudio((s) => (s.project as { stylePin?: { id: string; version: number } } | null)?.stylePin)
  const pinKey = pin ? `${pin.id}@${pin.version}` : ''
  useEffect(() => {
    void loadStyles()
  }, [dir, pinKey])
  useEffect(watchStyles, [])
  return list
}

// One read per focus however many places show the styles: the listener is added while any is shown.
let shown = 0
const readAgain = () => void loadStyles()
function watchStyles(): () => void {
  if (shown++ === 0) window.addEventListener('focus', readAgain)
  return () => {
    if (--shown === 0) window.removeEventListener('focus', readAgain)
  }
}

const toast = (s: string) => useStudio.getState().showToast(s)
const why = (e: unknown) => (e instanceof ApiError ? e.error.message : e instanceof Error ? e.message : String(e))

/** Renames a style (all its versions). Null when done; else why not, in words. */
export async function renameStyle(id: string, name: string): Promise<string | null> {
  try {
    await api.post(`${route(id)}/rename`, { name, actor: HUMAN })
    await loadStyles()
    return null
  } catch (e) {
    if (e instanceof ApiError && e.error.code === 'StyleExists') return t().styles.renameExists((e.error as { name?: string }).name ?? name)
    return why(e)
  }
}

/** Deletes a style (only the user does; it asks first). */
export async function deleteStyle(x: StyleEntry): Promise<void> {
  const m = t().styles
  if (!(await askConfirm(m.deleteAsk(x.name), m.delete, undefined, true))) return
  try {
    await api.delete(route(x.id), { actor: HUMAN })
    toast(m.deleted(x.name))
  } catch (e) {
    toast(why(e))
  }
  await loadStyles()
}

/** `POST /api/styles/{id}/export`: writes the version (the newest without one) as a `.ovsstyle` file at `path`. */
export async function exportStyle(id: string, path: string, version?: number): Promise<string> {
  const r = await api.post<{ path?: unknown }>(`${route(id)}/export`, { path, ...(version ? { version } : {}), actor: HUMAN })
  return typeof r?.path === 'string' ? r.path : path
}

/** `POST /api/styles/import`: a new style from a `.ovsstyle` file (`name` in place of the file's). */
export async function importStyle(path: string, name?: string): Promise<StyleEntry> {
  const r = await api.post<unknown>('/api/styles/import', { path, ...(name ? { name } : {}), actor: HUMAN })
  const s = readStyle(r)
  return s ? { id: s.id, name: s.name, version: s.version } : { id: '', name: name ?? '', version: 1 }
}

/** Pins this project to a version of the style (the newest without one): one undoable step. */
export async function useStyle(id: string, version?: number): Promise<void> {
  try {
    await api.post(`${route(id)}/use`, { ...(version ? { version } : {}), actor: HUMAN })
  } catch (e) {
    toast(t().styles.useFailed(why(e)))
  }
  await loadStyles()
}

/** This project stops using its style: one undoable step. */
export async function stopUsingStyle(): Promise<void> {
  try {
    await api.post('/api/styles/stop-using', { actor: HUMAN })
  } catch (e) {
    toast(t().styles.useFailed(why(e)))
  }
  await loadStyles()
}

/** A file name for a style, with the characters Windows refuses replaced. */
export const styleFileName = (name: string): string => `${name.replace(/[<>:"/\\|?*]/g, '-').trim() || 'style'}.ovsstyle`

/** Export…: the system save dialog in the desktop app (null when cancelled); `'type'` outside it, where the path is
 *  typed in place. */
export async function askExportPath(name: string): Promise<string | null | 'type'> {
  if (!hasPickers()) return 'type'
  const [path] = await pick({ kind: 'styleTo', defaultPath: styleFileName(name), lang: useStudio.getState().lang })
  return path ?? null
}

/** Import…: the system open dialog in the desktop app (null when cancelled); `'type'` outside it. */
export async function askImportPath(): Promise<string | null | 'type'> {
  if (!hasPickers()) return 'type'
  const [path] = await pick({ kind: 'styleFile', lang: useStudio.getState().lang })
  return path ?? null
}

/** Exports and says so in a toast. True when written. */
export async function exportTo(x: { id: string; name: string }, version: number, path: string): Promise<boolean> {
  const m = t().styles
  try {
    toast(m.exported(x.name, version, await exportStyle(x.id, path, version)))
    return true
  } catch (e) {
    if (e instanceof ApiError && e.error.code === 'Exists') toast(m.exportExists((e.error as { path?: string }).path ?? path))
    else toast(m.exportFailed(why(e)))
    return false
  }
}

/** Imports, and says so; a name that is taken asks to import under the first free one ("<name> (2)"). The new
 *  style's id, or null when nothing was imported. */
export async function importFrom(path: string): Promise<string | null> {
  const m = t().styles
  const done = async (name?: string) => {
    const s = await importStyle(path, name)
    toast(m.imported(s.name))
    await loadStyles()
    return s.id || null
  }
  try {
    return await done()
  } catch (e) {
    const f = e instanceof ApiError ? (e.error as { code: string; name?: string; next?: string }) : null
    if (f?.code === 'StyleExists' && f.next) {
      if (!(await askConfirm(m.importExists(f.name ?? f.next, f.next), m.importAs(f.next)))) return null
      try {
        return await done(f.next)
      } catch (e2) {
        toast(m.importFailed(why(e2)))
        return null
      }
    }
    toast(m.importFailed(why(e)))
    return null
  }
}

// --- Opening a style from elsewhere (the toast's Open) ----------------------------------------------------------------

/** Window event: Settings › Styles, when shown, opens the style in `detail`. */
export const OPEN_STYLE = 'ovs:open-style'
let wanted: string | null = null
/** The style asked to be opened before Settings › Styles was there to hear it (read when it mounts, then let go:
 *  reading it is pure, as React may call a state's first value twice). */
export const wantedStyle = (): string | null => wanted
export function forgetWantedStyle(): void {
  wanted = null
}
/** Opens Settings › Styles, at style `id` when given. */
export function openStyle(id: string | null): void {
  wanted = id
  openSettings('styles')
  if (id) window.dispatchEvent(new CustomEvent<string>(OPEN_STYLE, { detail: id }))
}

/** File › Save as style…: asks for the name (SaveStyleDialog), which goes to the agent as a request. */
export const openSaveStyle = (): void => useStudio.setState({ saveStyle: true })

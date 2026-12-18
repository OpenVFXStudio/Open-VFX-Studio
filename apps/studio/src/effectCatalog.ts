// The effect pages there are to choose from, as `GET /api/effects` lists them (stage 3): built-ins, kept effects and
// the open project's, each card with its header's title, settings and Korean words (`error` for a header the core
// could not read). One read serves every reader (the preview's effect frames, the Effects list and its Add effect
// menu) and is made again whenever the effects change: an `effects` core event (an effect written, copied in, kept or
// removed: EFFECTS_EVENT), an `effect` event (a file under `effects/` changed on disk: `effectVersions`), or another
// project. A failed read is read again with a back-off. Plan: Open-VFX-Studio-dev plans/2026-12-18-effect-pages
// (Tasks 13 and 15).
import { useEffect, useState, useSyncExternalStore } from 'react'
import type { SettingSpec } from '@ovs/scene/effect-protocol'
import { api } from './api'
import { EFFECTS_EVENT, useStudio } from './store'

/** An effect as the catalog lists it. `use` is what `POST /api/effects/use` takes (`builtin:<name>`, `kept:<id>`, or
 *  a project path); `path` a project effect's path; `id` a kept effect's id; `name` its file or folder name;
 *  `copyOf` the `use` of the built-in or kept effect a project effect holds the same bytes as (only while it does). */
export type EffectCard = {
  use: string
  name?: string
  path?: string
  id?: string
  copyOf?: string
  title: string
  about?: string
  settings: SettingSpec[]
  alpha?: boolean
  ko?: { title?: string; about?: string; labels?: Record<string, string> }
  error?: string
}
export type EffectCatalog = { builtin: EffectCard[]; kept: EffectCard[]; project: EffectCard[] }
/** The open project's cards by path. */
export type ProjectCards = Map<string, EffectCard>

/** The waits before `GET /api/effects` is read again after a failed read (the last one repeats). */
export const CARDS_RETRY_MS = [1000, 2000, 5000, 10_000, 30_000]

type Read = { key: string; catalog: EffectCatalog | null; cards: ProjectCards | null; error: string | null; wait: Promise<void> }

let current: Read | null = null
let gen = 0
/** Failed reads in a row, and the timer of the next try. */
let fails = 0
let retryTimer: ReturnType<typeof setTimeout> | null = null
const listeners = new Set<() => void>()
let listening = false
const changed = () => {
  gen++
  for (const f of [...listeners]) f()
}
function subscribe(l: () => void): () => void {
  if (!listening) {
    listening = true
    window.addEventListener(EFFECTS_EVENT, changed)
  }
  listeners.add(l)
  return () => listeners.delete(l)
}

/** What a read is for: the project, its effect files' versions and the changes told so far. */
const keyOf = (dir: string | null, versions: Record<string, string>, g: number) => JSON.stringify([dir, versions, g])
const keyNow = () => {
  const s = useStudio.getState()
  return keyOf(s.dir, s.effectVersions, gen)
}

const list = (v: unknown): EffectCard[] => (Array.isArray(v) ? (v as EffectCard[]) : [])

function read(key: string): Read {
  if (current?.key === key) return current
  const entry: Read = { key, catalog: null, cards: null, error: null, wait: Promise.resolve() }
  entry.wait = api.get<Partial<EffectCatalog>>('/api/effects').then(
    (r) => {
      fails = 0
      entry.catalog = { builtin: list(r?.builtin), kept: list(r?.kept), project: list(r?.project) }
      entry.cards = new Map(entry.catalog.project.map((c) => [c.path ?? c.use, c] as const))
    },
    (e: unknown) => {
      // Said, and read again a little later, longer each time: never run with settings it does not know.
      entry.error = e instanceof Error ? e.message : String(e)
      const wait = CARDS_RETRY_MS[Math.min(fails, CARDS_RETRY_MS.length - 1)]!
      fails++
      if (retryTimer) clearTimeout(retryTimer)
      retryTimer = setTimeout(() => {
        retryTimer = null
        if (current === entry) current = null
        changed()
      }, wait)
    },
  )
  current = entry
  return entry
}

/** Reads the catalog again now (an effect was just copied in or kept here) and waits for that read. */
export function refreshEffectCatalog(): Promise<void> {
  changed()
  return read(keyNow()).wait
}

/** Forgets the read (tests: each starts with none). */
export function resetEffectCatalog(): void {
  current = null
  fails = 0
  if (retryTimer) clearTimeout(retryTimer)
  retryTimer = null
}

export type CatalogState = {
  /** The last read (kept while the next is made, so nothing blinks). */
  catalog: EffectCatalog | null
  /** The open project's cards by path, from the same read. */
  cards: ProjectCards | null
  /** Read for the effects as they are now (after a change, stale until read again). */
  fresh: boolean
  /** A failed read, until a read succeeds. */
  error: string | null
}

/** The catalog, read once for every reader and again when an effect changes. */
export function useEffectCatalog(): CatalogState {
  const dir = useStudio((s) => s.dir)
  const versions = useStudio((s) => s.effectVersions)
  const g = useSyncExternalStore(subscribe, () => gen)
  const key = keyOf(dir, versions, g)
  /** `dir`: the project the read was for. */
  type Got = { key: string; dir: string | null; catalog: EffectCatalog | null; cards: ProjectCards | null; error: string | null }
  const [got, setGot] = useState<Got>(() => {
    const r = current?.key === key ? current : null
    return { key: r ? key : '', dir, catalog: r?.catalog ?? null, cards: r?.cards ?? null, error: r?.error ?? null }
  })
  useEffect(() => {
    let live = true
    const r = read(key)
    void r.wait.then(() => {
      if (live) setGot((old) => (r.catalog ? { key, dir, catalog: r.catalog, cards: r.cards, error: null } : { key, dir, catalog: old.dir === dir ? old.catalog : null, cards: old.dir === dir ? old.cards : null, error: r.error }))
    })
    return () => {
      live = false
    }
  }, [key, dir])
  // The last read is kept while the next is made only for the same project: another project's cards never show.
  if (got.dir !== dir) return { catalog: null, cards: null, fresh: false, error: null }
  // A failed read is said until a read succeeds (the tries between do not turn it back into "loading").
  return { catalog: got.catalog, cards: got.cards, fresh: got.key === key && got.error === null && got.catalog !== null, error: got.error }
}

/** A card's title in the language shown. */
export const cardTitle = (c: Pick<EffectCard, 'title' | 'ko'>, lang: string): string => (lang === 'ko' && c.ko?.title) || c.title

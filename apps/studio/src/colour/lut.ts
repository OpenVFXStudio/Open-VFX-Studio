// The points of the LUTs the preview draws (pro editor, stage 4): read once per project and file from the core (which
// alone reads .cube files, as the render does) and laid out for grade.frag. A file the core cannot read shows its reason
// in the Colour tab; the preview draws the clip without it meanwhile, and a render says it.
import { useEffect, useSyncExternalStore } from 'react'
import { lutPixels, type LutPixels } from '@ovs/scene/grade-gl'
import { api, ApiError } from '../api'
import { useStudio } from '../store'

export type LutState = { state: 'loading' } | { state: 'ready'; pixels: LutPixels; title?: string } | { state: 'failed'; why: string }
/** `GET /api/luts/points`: `values` are 16-bit levels, red, green, blue, red fastest. */
type Points = { path: string; title?: string; size: number; values: number[] }

const LOADING: LutState = { state: 'loading' }
const luts = new Map<string, LutState>()
const listeners = new Set<() => void>()
const subscribe = (l: () => void) => {
  listeners.add(l)
  return () => listeners.delete(l)
}
const keyOf = (path: string) => `${useStudio.getState().dir ?? ''}\n${path}`

function load(path: string): void {
  const key = keyOf(path)
  if (luts.has(key)) return
  luts.set(key, LOADING)
  const done = (s: LutState) => {
    luts.set(key, s)
    for (const l of [...listeners]) l()
  }
  api.get<Points>(`/api/luts/points?path=${encodeURIComponent(path)}`).then(
    (p) => {
      const values = Uint16Array.from(p.values ?? [])
      if (!(p.size >= 2) || values.length !== p.size ** 3 * 3) return done({ state: 'failed', why: 'its points could not be read' })
      done({ state: 'ready', pixels: lutPixels(p.size, values), ...(p.title ? { title: p.title } : {}) })
    },
    (e: unknown) => done({ state: 'failed', why: e instanceof ApiError ? e.error.message : e instanceof Error ? e.message : String(e) }),
  )
}

/** Reads a LUT again: its file was written anew, or could not be read before. */
export function reloadLut(path: string): void {
  luts.delete(keyOf(path))
  load(path)
}

/** The LUT at project path `path`, read when first asked for; null without one. */
export function useLut(path: string | undefined): LutState | null {
  const dir = useStudio((s) => s.dir)
  useEffect(() => {
    if (path !== undefined) load(path)
  }, [path, dir])
  return useSyncExternalStore(subscribe, () => (path === undefined ? null : (luts.get(keyOf(path)) ?? LOADING)))
}

/** Forgets every LUT (tests). */
export function forgetLuts(): void {
  luts.clear()
}

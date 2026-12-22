// The picture the preview shows, small, for the scopes (pro editor, stage 4). In the desktop app the shell takes it from
// the window as it is drawn (scenes, effects and captions included), at most every `EVERY_MS`, one at a time, and only
// while a scope shows. A browser cannot read a window: there the core renders the frame, once the playhead rests.
import { getToken } from '../api'
import { useStudio } from '../store'
import type { Pixels } from './scope'
import { useColourLive } from './live'

type Shell = { stagePicture?: (rect: { x: number; y: number; width: number; height: number }) => Promise<{ width: number; height: number; data: Uint8Array } | null> }
const shell = () => (globalThis as { ovsDesktop?: Shell }).ovsDesktop?.stagePicture

/** While something changes, the least time from one picture to the next. */
export const EVERY_MS = 120
/** At rest: what arrives late (a seek, a scene loading) is still seen. */
export const REST_MS = 700
/** How long the playhead rests before the core is asked for a frame (a browser). */
const SETTLE_MS = 350

const stage = () => document.querySelector<HTMLElement>('[data-testid="preview-stage"]')

/** Calls `on` with each new picture of the preview until the returned function is called. */
export function watchStage(on: (p: Pixels | null) => void): () => void {
  const take = shell()
  return take ? watchWindow(take, on) : watchCore(on)
}

function watchWindow(take: NonNullable<ReturnType<typeof shell>>, on: (p: Pixels | null) => void): () => void {
  let live = true
  let timer: ReturnType<typeof setTimeout> | undefined
  let last = 0
  let busy = false
  let again = false
  let due = Infinity
  // Only ever sooner: changes that keep coming do not put the next picture off.
  const plan = (ms: number) => {
    if (Date.now() + ms >= due) return
    due = Date.now() + ms
    clearTimeout(timer)
    timer = setTimeout(() => void shoot(), ms)
  }
  const shoot = async () => {
    due = Infinity
    busy = true
    again = false
    last = Date.now()
    try {
      const r = document.visibilityState === 'visible' ? stage()?.getBoundingClientRect() : undefined
      if (r && r.width >= 16 && r.height >= 16) {
        const p = await take({ x: r.left, y: r.top, width: r.width, height: r.height })
        if (live && p) on(p)
      }
    } catch {
      /* the window is closing or drawing nothing: the next one shows */
    }
    busy = false
    if (live) plan(again || useStudio.getState().playing ? EVERY_MS : REST_MS)
  }
  const soon = () => {
    if (busy) again = true
    // A frame's time later, so the change has been drawn.
    else plan(Math.max(40, last + EVERY_MS - Date.now()))
  }
  const off = [useStudio.subscribe((s, was) => (s.playhead !== was.playhead || s.sequences !== was.sequences || s.playing !== was.playing) && soon()), useColourLive.subscribe(soon)]
  plan(0)
  return () => {
    live = false
    clearTimeout(timer)
    for (const f of off) f()
  }
}

function watchCore(on: (p: Pixels | null) => void): () => void {
  let live = true
  let timer: ReturnType<typeof setTimeout> | undefined
  let turn = 0
  const shoot = async () => {
    const s = useStudio.getState()
    if (s.playing || !s.currentSequence) return
    const mine = ++turn
    try {
      const res = await fetch(`/api/frame?sequence=${encodeURIComponent(s.currentSequence)}&at=${s.playhead}&width=320`, { headers: { authorization: `Bearer ${getToken() ?? ''}` } })
      if (!res.ok) return
      const image = await createImageBitmap(await res.blob())
      const c = document.createElement('canvas')
      c.width = image.width
      c.height = image.height
      const g = c.getContext('2d', { willReadFrequently: true })
      if (!g) return
      g.drawImage(image, 0, 0)
      image.close()
      if (live && mine === turn) on(g.getImageData(0, 0, c.width, c.height))
    } catch {
      /* nothing to render here, or a browser without canvas: the scope stays as it is */
    }
  }
  const plan = () => {
    clearTimeout(timer)
    timer = setTimeout(() => void shoot(), SETTLE_MS)
  }
  const off = useStudio.subscribe((s, was) => (s.playhead !== was.playhead || s.sequences !== was.sequences || s.playing !== was.playing) && plan())
  plan()
  return () => {
    live = false
    clearTimeout(timer)
    off()
  }
}

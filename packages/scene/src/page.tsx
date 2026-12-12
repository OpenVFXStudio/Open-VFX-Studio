import type { ComponentType } from 'react'
import { flushSync } from 'react-dom'
import { createRoot, type Root } from 'react-dom/client'
import { SceneProvider, type SceneConfig } from './context'
import { holdsIdle, activeHolds } from './hold'

export interface SceneMeta {
  durationInFrames?: number
  transparent?: boolean
}

export interface OvsPage {
  ready: Promise<void>
  durationInFrames: number
  seek(frame: number): Promise<void>
  setProps(props: Record<string, unknown>): Promise<void>
}

declare global {
  interface Window {
    __ovs?: OvsPage
  }
}

const raf = (): Promise<void> =>
  new Promise((resolve) => {
    if (typeof requestAnimationFrame === 'function') requestAnimationFrame(() => resolve())
    else setTimeout(resolve, 16)
  })

async function settle(holdTimeoutMs: number): Promise<void> {
  // New holds can appear while waiting (late effects), so loop until stable.
  for (let guard = 0; guard < 100; guard++) {
    await holdsIdle(holdTimeoutMs)
    const fonts = (document as Document & { fonts?: { ready?: Promise<unknown> } }).fonts
    if (fonts?.ready) await fonts.ready
    await raf()
    await raf()
    if (activeHolds().length === 0) return
  }
  throw new Error(`seek did not settle; holds still appearing: ${activeHolds().join(', ')}`)
}

let currentRoot: Root | null = null

const DEFAULTS = { fps: 30, width: 1920, height: 1080 } as const

export function mountScene(
  Component: ComponentType<any>,
  meta: SceneMeta | undefined,
  config?: Partial<SceneConfig> & { holdTimeoutMs?: number },
): void {
  // A page opened without injected config (C2) still mounts, with the project defaults.
  const c = config ?? {}
  const holdTimeoutMs = c.holdTimeoutMs ?? 30000
  const m = meta ?? {}
  const effective: SceneConfig = {
    fps: c.fps ?? DEFAULTS.fps,
    width: c.width ?? DEFAULTS.width,
    height: c.height ?? DEFAULTS.height,
    durationInFrames: m.durationInFrames ?? c.durationInFrames ?? 1,
    props: c.props ?? {},
  }
  let container = document.getElementById('root')
  if (!container) {
    container = document.createElement('div')
    container.id = 'root'
    document.body.appendChild(container)
  }
  document.documentElement.style.background = m.transparent === false ? '#000' : 'transparent'
  document.body.style.cssText = `margin:0;overflow:hidden;background:${m.transparent === false ? '#000' : 'transparent'}`
  container.style.cssText = `position:relative;width:${effective.width}px;height:${effective.height}px;overflow:hidden`

  currentRoot?.unmount()
  container.replaceChildren()
  const root: Root = createRoot(container)
  currentRoot = root
  let frame = 0
  let props: Record<string, unknown> = effective.props ?? {}

  const commit = () => {
    flushSync(() => {
      root.render(
        <SceneProvider config={{ ...effective, props }} frame={frame}>
          <Component {...props} />
        </SceneProvider>,
      )
    })
  }

  // Serialise operations so concurrent seeks cannot interleave.
  let queue: Promise<void> = Promise.resolve()
  const enqueue = (fn: () => void): Promise<void> => {
    const run = queue.then(async () => {
      fn()
      await settle(holdTimeoutMs)
    })
    queue = run.catch(() => undefined)
    return run
  }

  const ready = enqueue(commit)

  window.__ovs = {
    ready,
    durationInFrames: effective.durationInFrames,
    seek: (f: number) =>
      enqueue(() => {
        frame = Math.round(f)
        commit()
      }),
    setProps: (p: Record<string, unknown>) =>
      enqueue(() => {
        props = p
        commit()
      }),
  }
}

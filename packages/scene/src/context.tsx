import { createContext, useContext, type ReactNode } from 'react'

export interface SceneConfig<P = Record<string, unknown>> {
  fps: number
  width: number
  height: number
  durationInFrames: number
  props: P
}

const ConfigContext = createContext<SceneConfig | null>(null)
const FrameContext = createContext<number>(0)

export function SceneProvider({ config, frame, children }: { config: SceneConfig; frame: number; children?: ReactNode }) {
  return (
    <ConfigContext.Provider value={config}>
      <FrameContext.Provider value={frame}>{children}</FrameContext.Provider>
    </ConfigContext.Provider>
  )
}

/** Frame relative to the nearest <Sequence> (or the scene start). */
export function useFrame(): number {
  return useContext(FrameContext)
}

export function useScene<P = Record<string, unknown>>(): SceneConfig<P> {
  const c = useContext(ConfigContext)
  if (!c) throw new Error('useScene must be used inside a mounted scene')
  return c as SceneConfig<P>
}

export function Sequence({ from, durationInFrames, children }: { from: number; durationInFrames?: number; children?: ReactNode }) {
  const parent = useContext(FrameContext)
  const local = parent - from
  if (local < 0) return null
  if (durationInFrames !== undefined && local >= durationInFrames) return null
  return <FrameContext.Provider value={local}>{children}</FrameContext.Provider>
}

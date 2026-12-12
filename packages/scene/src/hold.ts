import { createElement, useLayoutEffect, useRef, type ImgHTMLAttributes, type SyntheticEvent } from 'react'

export { acquireHold, activeHolds, holdsIdle } from './holds'
import { acquireHold } from './holds'
import { assetIn } from './asset'

/**
 * Block the page's seek() until the returned function is called (or the component unmounts).
 * The hold is taken at commit time, which seek() awaits.
 */
export function useHold(label: string): () => void {
  const state = useRef<{ release: (() => void) | null; released: boolean }>({ release: null, released: false })
  useLayoutEffect(() => {
    const s = state.current
    if (!s.released) s.release = acquireHold(label)
    return () => {
      s.released = true
      s.release?.()
    }
  }, [label])
  const releaseRef = useRef(() => {
    state.current.released = true
    state.current.release?.()
  })
  return releaseRef.current
}

/** <img> that holds seek until its source has loaded (or failed). */
export function Img(props: ImgHTMLAttributes<HTMLImageElement> & { src: string }) {
  const releaseRef = useRef<(() => void) | null>(null)
  useLayoutEffect(() => {
    releaseRef.current = acquireHold(`img:${props.src}`)
    return () => releaseRef.current?.()
  }, [props.src])
  const done = () => releaseRef.current?.()
  return createElement('img', { ...props, onLoad: (e: SyntheticEvent<HTMLImageElement>) => { done(); props.onLoad?.(e) }, onError: (e: SyntheticEvent<HTMLImageElement>) => { done(); props.onError?.(e) } })
}

/** Resolve a project-relative asset path to a URL (see assetIn). */
export function asset(path: string): string {
  return assetIn(globalThis, path)
}

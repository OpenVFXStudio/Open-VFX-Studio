// A <video> that gives its file and its decoder back when it goes (letGo.ts). Every video on the page is one of these, but the
// preview's own, whose sound goes too (preview/Preview.tsx).
import { forwardRef, useEffect, useImperativeHandle, useRef, type VideoHTMLAttributes } from 'react'
import { letGo } from './letGo'

export const Video = forwardRef<HTMLVideoElement, VideoHTMLAttributes<HTMLVideoElement>>(function Video(props, out) {
  const ref = useRef<HTMLVideoElement>(null)
  useImperativeHandle(out, () => ref.current!, [])
  useEffect(() => {
    const el = ref.current
    // Still on the page: the effect is only run again, as React does while developing.
    return () => void (el && !el.isConnected && letGo(el))
  }, [])
  return <video ref={ref} {...props} />
})

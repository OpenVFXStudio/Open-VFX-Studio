// A clip's picture graded in the preview: its colour block and flash washes drawn through one WebGL shader
// (grade.frag: the render's colour filters and wash, ported; crates/ovs-render/tests/color_parity.rs checks it against
// ffmpeg). Spec stage 1 in Open-VFX-Studio-dev (docs/superpowers/specs/2026-12-17-effects-keyframes-speed-design.md).
//
// The media element stays where it is, invisible: a <video> keeps the clock, the sound and a linked copy's sync. A
// canvas over the same box draws its picture, graded, on each new video frame, after a seek and when the values change.
// No WebGL, or a lost context: the plain element shows again.
import { useEffect, useRef, useState, type CSSProperties, type ReactNode } from 'react'
import type { FrameValues } from '@ovs/project/values'
import gradeFrag from './grade.frag?raw'

/** A quad over the canvas; vUv (0,0) is the picture's top left, as grade.frag expects. */
const VERT =
  'attribute vec2 aPos; varying vec2 vUv; void main() { vUv = vec2(aPos.x * 0.5 + 0.5, 0.5 - aPos.y * 0.5); gl_Position = vec4(aPos, 0.0, 1.0); }'

/** How many washes (flashes) the shader draws, in effect order. */
export const MAX_WASHES = 4

export type GradeUniforms = {
  uExposure: number
  uContrast: number
  uSaturation: number
  uTemperature: number
  uVibrance: number
  /** Three numbers 0..1 per wash. */
  uWashColor: Float32Array
  /** 0..1 per wash. */
  uWashAmount: Float32Array
  uWashes: number
}

/** `#rrggbb` as three 0..1 numbers; white when it is not a colour (as the render reads it). */
function rgb01(c: string): [number, number, number] {
  const hex = /^#[0-9a-fA-F]{6}$/.test(c) ? c.slice(1) : 'ffffff'
  return [0, 2, 4].map((i) => parseInt(hex.slice(i, i + 2), 16) / 255) as [number, number, number]
}

/** The shader's uniforms for a frame's values: the colour block as it is, up to four washes. */
export function gradeUniforms(v: FrameValues): GradeUniforms {
  const washes = v.washes.slice(0, MAX_WASHES)
  const uWashColor = new Float32Array(MAX_WASHES * 3)
  const uWashAmount = new Float32Array(MAX_WASHES)
  washes.forEach((w, i) => {
    uWashColor.set(rgb01(w.color), i * 3)
    uWashAmount[i] = Math.min(1, Math.max(0, w.amount))
  })
  return {
    uExposure: v.exposure,
    uContrast: v.contrast,
    uSaturation: v.saturation,
    uTemperature: v.temperature,
    uVibrance: v.vibrance,
    uWashColor,
    uWashAmount,
    uWashes: washes.length,
  }
}

type Media = HTMLVideoElement | HTMLImageElement

type Grader = { draw(media: Media, u: GradeUniforms): void; dispose(): void }

/** grade.frag on a canvas, or null when there is no WebGL (or the shader does not build). */
function createGrader(canvas: HTMLCanvasElement): Grader | null {
  const opts: WebGLContextAttributes = { preserveDrawingBuffer: true, premultipliedAlpha: false, antialias: false }
  let gl: WebGLRenderingContext | null = null
  try {
    gl = (canvas.getContext('webgl2', opts) ?? canvas.getContext('webgl', opts)) as WebGLRenderingContext | null
  } catch {
    return null
  }
  if (!gl) return null
  const g = gl
  const shader = (type: number, src: string): WebGLShader | null => {
    const s = g.createShader(type)
    if (!s) return null
    g.shaderSource(s, src)
    g.compileShader(s)
    return g.getShaderParameter(s, g.COMPILE_STATUS) ? s : null
  }
  const vs = shader(g.VERTEX_SHADER, VERT)
  const fs = shader(g.FRAGMENT_SHADER, gradeFrag)
  const prog = g.createProgram()
  if (!vs || !fs || !prog) return null
  g.attachShader(prog, vs)
  g.attachShader(prog, fs)
  g.linkProgram(prog)
  if (!g.getProgramParameter(prog, g.LINK_STATUS)) return null
  g.useProgram(prog)
  const buf = g.createBuffer()
  g.bindBuffer(g.ARRAY_BUFFER, buf)
  g.bufferData(g.ARRAY_BUFFER, new Float32Array([-1, -1, 1, -1, -1, 1, 1, 1]), g.STATIC_DRAW)
  const aPos = g.getAttribLocation(prog, 'aPos')
  g.enableVertexAttribArray(aPos)
  g.vertexAttribPointer(aPos, 2, g.FLOAT, false, 0, 0)
  const tex = g.createTexture()
  g.bindTexture(g.TEXTURE_2D, tex)
  for (const [k, v] of [
    [g.TEXTURE_MIN_FILTER, g.NEAREST],
    [g.TEXTURE_MAG_FILTER, g.NEAREST],
    [g.TEXTURE_WRAP_S, g.CLAMP_TO_EDGE],
    [g.TEXTURE_WRAP_T, g.CLAMP_TO_EDGE],
  ] as const)
    g.texParameteri(g.TEXTURE_2D, k, v)
  // The picture's own levels, untouched by colour management: the render works on them.
  g.pixelStorei(g.UNPACK_COLORSPACE_CONVERSION_WEBGL, g.NONE)
  const loc = (n: string) => g.getUniformLocation(prog, n)
  let hasPicture = false
  return {
    draw(media, u) {
      const video = media instanceof HTMLVideoElement
      const w = video ? media.videoWidth : media.naturalWidth
      const h = video ? media.videoHeight : media.naturalHeight
      const ready = (video ? media.readyState >= 2 : media.complete) && w > 0 && h > 0
      if (ready) {
        if (canvas.width !== w) canvas.width = w
        if (canvas.height !== h) canvas.height = h
        g.texImage2D(g.TEXTURE_2D, 0, g.RGBA, g.RGBA, g.UNSIGNED_BYTE, media)
        hasPicture = true
      }
      g.uniform1i(loc('uImage'), 0)
      g.uniform1f(loc('uExposure'), u.uExposure)
      g.uniform1f(loc('uContrast'), u.uContrast)
      g.uniform1f(loc('uSaturation'), u.uSaturation)
      g.uniform1f(loc('uTemperature'), u.uTemperature)
      g.uniform1f(loc('uVibrance'), u.uVibrance)
      g.uniform3fv(loc('uWashColor'), u.uWashColor)
      g.uniform1fv(loc('uWashAmount'), u.uWashAmount)
      g.uniform1i(loc('uWashes'), u.uWashes)
      if (!hasPicture) return
      g.viewport(0, 0, canvas.width, canvas.height)
      g.drawArrays(g.TRIANGLE_STRIP, 0, 4)
    },
    dispose() {
      g.deleteTexture(tex)
      g.deleteBuffer(buf)
      g.deleteProgram(prog)
      g.deleteShader(vs)
      g.deleteShader(fs)
    },
  }
}

/** The canvas covers the media's box and fits the picture in it as the media element does (contain). */
const CANVAS: CSSProperties = { position: 'absolute', left: 0, top: 0, width: '100%', height: '100%', objectFit: 'contain', pointerEvents: 'none' }

/**
 * Wraps a layer's media element (`<video>` or `<img>`, its only one) and draws it graded with `values`. `source`
 * names the media (its URL): a new one sets the drawing up again.
 */
export function GradedMedia({ values, source, id, children }: { values: FrameValues; source?: string; /** The item, for tests. */ id?: string; children: ReactNode }) {
  const wrap = useRef<HTMLDivElement>(null)
  const canvas = useRef<HTMLCanvasElement>(null)
  const grader = useRef<{ g: Grader; media: Media } | null>(null)
  const [lost, setLost] = useState(false)
  const u = gradeUniforms(values)
  const latest = useRef(u)
  latest.current = u
  // Uniforms that changed draw again; the same values (most frames of a clip) do not.
  const key = JSON.stringify([u.uExposure, u.uContrast, u.uSaturation, u.uTemperature, u.uVibrance, [...u.uWashColor], [...u.uWashAmount], u.uWashes])

  useEffect(() => {
    const c = canvas.current
    const media = wrap.current?.querySelector('video, img') as Media | null
    if (lost || !c || !media) return
    const g = createGrader(c)
    if (!g) {
      setLost(true)
      return
    }
    grader.current = { g, media }
    media.style.opacity = '0'
    let live = true
    const draw = () => {
      if (live) g.draw(media, latest.current)
    }
    const v = media instanceof HTMLVideoElement ? media : null
    let frameCb = 0
    const onFrame = () => {
      draw()
      if (live && v) frameCb = v.requestVideoFrameCallback(onFrame)
    }
    if (v && typeof v.requestVideoFrameCallback === 'function') frameCb = v.requestVideoFrameCallback(onFrame)
    const events = v ? ['seeked', 'loadeddata'] : ['load']
    for (const e of events) media.addEventListener(e, draw)
    const onLost = (e: Event) => {
      e.preventDefault()
      setLost(true)
    }
    c.addEventListener('webglcontextlost', onLost)
    draw()
    return () => {
      live = false
      if (v && frameCb && typeof v.cancelVideoFrameCallback === 'function') v.cancelVideoFrameCallback(frameCb)
      for (const e of events) media.removeEventListener(e, draw)
      c.removeEventListener('webglcontextlost', onLost)
      media.style.opacity = ''
      grader.current = null
      g.dispose()
    }
  }, [lost, source])

  useEffect(() => {
    const cur = grader.current
    if (cur) cur.g.draw(cur.media, latest.current)
  }, [key])

  return (
    <div ref={wrap} style={{ position: 'relative', width: '100%', height: '100%' }}>
      {children}
      {!lost && <canvas ref={canvas} data-testid={id ? `graded-${id}` : undefined} style={CANVAS} />}
    </div>
  )
}

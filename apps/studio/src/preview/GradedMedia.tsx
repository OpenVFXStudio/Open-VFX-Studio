// A clip's picture graded in the preview: its colour block and flash washes drawn through one WebGL shader
// (grade.frag: the render's colour filters and wash, ported; crates/ovs-render/tests/color_parity.rs checks it against
// ffmpeg). Spec stage 1 in Open-VFX-Studio-dev (docs/superpowers/specs/2026-12-17-effects-keyframes-speed-design.md).
//
// The media element stays where it is, invisible: a <video> keeps the clock, the sound and a linked copy's sync. A
// canvas over the same box draws its picture, graded, on each new video frame, after a seek and when the values change.
// A lost context gets a fresh canvas and context; no WebGL at all: the plain element shows again. Each context is
// given back when its clip leaves the screen.
import { useEffect, useRef, useState, type CSSProperties, type ReactNode } from 'react'
import type { Chroma } from '@ovs/project'
import type { FrameValues } from '@ovs/project/values'
import { cutOut } from '../cut/keyer'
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
  // Only washes that show draw (the render leaves out one at 0 too), so a flash beyond the fourth still shows while
  // the others rest.
  const washes = v.washes.filter((w) => w.amount > 0).slice(0, MAX_WASHES)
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

type Grader = {
  /** Draws `media` graded with `u`; `upload` takes its current picture first (a new frame), its key's colour taken out
   *  when it has a `chroma`, else the last one. */
  draw(media: Media, u: GradeUniforms, upload: boolean, chroma?: Chroma): void
  /** Frees the GL objects and the context itself. */
  dispose(): void
}

const UNIFORMS = ['uImage', 'uExposure', 'uContrast', 'uSaturation', 'uTemperature', 'uVibrance', 'uWashColor', 'uWashAmount', 'uWashes'] as const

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
  // Gives the context back at once: Chromium holds only a few per page, and a montage of graded clips cut on the
  // timeline would otherwise pile them up until garbage collection.
  const release = () => (g.getExtension('WEBGL_lose_context') as WEBGL_lose_context | null)?.loseContext()
  const shaders: WebGLShader[] = []
  const shader = (type: number, src: string): WebGLShader | null => {
    const s = g.createShader(type)
    if (!s) return null
    shaders.push(s)
    g.shaderSource(s, src)
    g.compileShader(s)
    if (g.getShaderParameter(s, g.COMPILE_STATUS)) return s
    console.warn('grade shader did not compile:', g.getShaderInfoLog(s))
    return null
  }
  const prog = g.createProgram()
  const vs = shader(g.VERTEX_SHADER, VERT)
  const fs = vs && shader(g.FRAGMENT_SHADER, gradeFrag)
  const fail = () => {
    for (const s of shaders) g.deleteShader(s)
    if (prog) g.deleteProgram(prog)
    release()
    return null
  }
  if (!vs || !fs || !prog) return fail()
  g.attachShader(prog, vs)
  g.attachShader(prog, fs)
  g.linkProgram(prog)
  if (!g.getProgramParameter(prog, g.LINK_STATUS)) {
    console.warn('grade shader did not link:', g.getProgramInfoLog(prog))
    return fail()
  }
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
  const loc = Object.fromEntries(UNIFORMS.map((n) => [n, g.getUniformLocation(prog, n)])) as Record<(typeof UNIFORMS)[number], WebGLUniformLocation | null>
  g.uniform1i(loc.uImage, 0)
  let hasPicture = false
  return {
    draw(media, u, upload, chroma) {
      if (upload || !hasPicture) {
        const video = media instanceof HTMLVideoElement
        const w = video ? media.videoWidth : media.naturalWidth
        const h = video ? media.videoHeight : media.naturalHeight
        if ((video ? media.readyState >= 2 : media.complete) && w > 0 && h > 0) {
          if (canvas.width !== w) canvas.width = w
          if (canvas.height !== h) canvas.height = h
          g.texImage2D(g.TEXTURE_2D, 0, g.RGBA, g.RGBA, g.UNSIGNED_BYTE, (chroma && cutOut(media, chroma)) || media)
          hasPicture = true
        }
      }
      g.uniform1f(loc.uExposure, u.uExposure)
      g.uniform1f(loc.uContrast, u.uContrast)
      g.uniform1f(loc.uSaturation, u.uSaturation)
      g.uniform1f(loc.uTemperature, u.uTemperature)
      g.uniform1f(loc.uVibrance, u.uVibrance)
      g.uniform3fv(loc.uWashColor, u.uWashColor)
      g.uniform1fv(loc.uWashAmount, u.uWashAmount)
      g.uniform1i(loc.uWashes, u.uWashes)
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
      release()
    },
  }
}

/** The canvas covers the media's box and fits the picture in it as the media element does (contain). */
const CANVAS: CSSProperties = { position: 'absolute', left: 0, top: 0, width: '100%', height: '100%', objectFit: 'contain', pointerEvents: 'none' }

/**
 * The box of a layer's media element (`<video>` or `<img>`, its only child element), which draws it graded with
 * `values` while `enabled`, and with its `chroma` key's colour taken out when it has one. The box is always there, so turning grading on or off keeps the same media element (no
 * reload). `source` names the media (its URL): a new one gets a fresh canvas. A lost context gets a fresh canvas and
 * context too; only when one cannot be built does the plain element show.
 */
export function GradedMedia({
  values,
  enabled = true,
  chroma,
  source,
  id,
  style,
  children,
}: {
  values: FrameValues
  enabled?: boolean
  chroma?: Chroma
  source?: string
  /** The item, for tests. */
  id?: string
  /** The box's own style (it is the layer's inner box). */
  style?: CSSProperties
  children: ReactNode
}) {
  const wrap = useRef<HTMLDivElement>(null)
  const canvas = useRef<HTMLCanvasElement>(null)
  const grader = useRef<{ g: Grader; media: Media } | null>(null)
  // Bumped when a context is lost: a new canvas, a new context.
  const [gen, setGen] = useState(0)
  const [failed, setFailed] = useState(false)
  const on = (enabled || !!chroma) && !failed
  const cut = useRef(chroma)
  cut.current = chroma
  const cutKey = chroma ? JSON.stringify(chroma) : ''
  // Off (most clips): no uniforms or key are worked out per frame.
  const u = on ? gradeUniforms(values) : null
  const latest = useRef(u)
  latest.current = u
  // Uniforms that changed draw again; the same values (most frames of a clip) do not.
  const key = u ? JSON.stringify([u.uExposure, u.uContrast, u.uSaturation, u.uTemperature, u.uVibrance, [...u.uWashColor], [...u.uWashAmount], u.uWashes]) : ''

  useEffect(() => {
    const c = canvas.current
    const media = wrap.current?.querySelector('video, img') as Media | null
    if (!on || !c || !media) return
    const g = createGrader(c)
    if (!g) {
      setFailed(true)
      return
    }
    grader.current = { g, media }
    media.style.opacity = '0'
    let live = true
    const frame = () => {
      if (live && latest.current) g.draw(media, latest.current, true, cut.current)
    }
    const v = media instanceof HTMLVideoElement ? media : null
    let frameCb = 0
    const onFrame = () => {
      frame()
      if (live && v) frameCb = v.requestVideoFrameCallback(onFrame)
    }
    if (v && typeof v.requestVideoFrameCallback === 'function') frameCb = v.requestVideoFrameCallback(onFrame)
    const events = v ? ['seeked', 'loadeddata'] : ['load']
    for (const e of events) media.addEventListener(e, frame)
    const onLost = (e: Event) => {
      e.preventDefault()
      setGen((n) => n + 1)
    }
    c.addEventListener('webglcontextlost', onLost)
    frame()
    return () => {
      live = false
      if (v && frameCb && typeof v.cancelVideoFrameCallback === 'function') v.cancelVideoFrameCallback(frameCb)
      for (const e of events) media.removeEventListener(e, frame)
      c.removeEventListener('webglcontextlost', onLost)
      media.style.opacity = ''
      grader.current = null
      g.dispose()
    }
  }, [on, source, gen])

  useEffect(() => {
    const cur = grader.current
    if (cur && latest.current) cur.g.draw(cur.media, latest.current, false)
  }, [key])
  // Another key: the picture is cut out again. (Coming on the screen it was just drawn with this one.)
  const cutDrawn = useRef(cutKey)
  useEffect(() => {
    if (cutDrawn.current === cutKey) return
    cutDrawn.current = cutKey
    const cur = grader.current
    if (cur && latest.current) cur.g.draw(cur.media, latest.current, true, cut.current)
  }, [cutKey])

  return (
    <div ref={wrap} style={{ position: 'relative', width: '100%', height: '100%', ...style }}>
      {children}
      {on && <canvas key={`${source ?? ''}#${gen}`} ref={canvas} data-testid={id ? `graded-${id}` : undefined} style={CANVAS} />}
    </div>
  )
}

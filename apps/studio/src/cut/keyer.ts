// A clip's chroma key in the preview: key.frag on one canvas that every keyed clip shares. `cutOut` draws a picture
// through it and gives the canvas back; whoever asked takes the picture off it at once (the grade shader's upload, or
// a bitmap for an effect page).
import type { Chroma } from '@ovs/project'
import { keyNumbers } from '@ovs/project/chroma'
import keyFrag from '../preview/key.frag?raw'

type Media = HTMLVideoElement | HTMLImageElement
type Keyer = { canvas: HTMLCanvasElement; draw(media: Media, w: number, h: number, c: Chroma): void }

const VERT =
  'attribute vec2 aPos; varying vec2 vUv; void main() { vUv = vec2(aPos.x * 0.5 + 0.5, 0.5 - aPos.y * 0.5); gl_Position = vec4(aPos, 0.0, 1.0); }'

function createKeyer(): Keyer | null {
  const canvas = document.createElement('canvas')
  const opts: WebGLContextAttributes = { preserveDrawingBuffer: true, premultipliedAlpha: false, antialias: false }
  let g: WebGLRenderingContext | null = null
  try {
    g = (canvas.getContext('webgl2', opts) ?? canvas.getContext('webgl', opts)) as WebGLRenderingContext | null
  } catch {
    return null
  }
  const prog = g?.createProgram()
  if (!g || !prog) return null
  for (const [type, src] of [[g.VERTEX_SHADER, VERT], [g.FRAGMENT_SHADER, keyFrag]] as const) {
    const s = g.createShader(type)
    if (!s) return null
    g.shaderSource(s, src)
    g.compileShader(s)
    g.attachShader(prog, s)
  }
  g.linkProgram(prog)
  if (!g.getProgramParameter(prog, g.LINK_STATUS)) {
    console.warn('key shader did not build:', g.getProgramInfoLog(prog))
    return null
  }
  g.useProgram(prog)
  g.bindBuffer(g.ARRAY_BUFFER, g.createBuffer())
  g.bufferData(g.ARRAY_BUFFER, new Float32Array([-1, -1, 1, -1, -1, 1, 1, 1]), g.STATIC_DRAW)
  const aPos = g.getAttribLocation(prog, 'aPos')
  g.enableVertexAttribArray(aPos)
  g.vertexAttribPointer(aPos, 2, g.FLOAT, false, 0, 0)
  g.bindTexture(g.TEXTURE_2D, g.createTexture())
  for (const [k, v] of [
    [g.TEXTURE_MIN_FILTER, g.NEAREST],
    [g.TEXTURE_MAG_FILTER, g.NEAREST],
    [g.TEXTURE_WRAP_S, g.CLAMP_TO_EDGE],
    [g.TEXTURE_WRAP_T, g.CLAMP_TO_EDGE],
  ] as const)
    g.texParameteri(g.TEXTURE_2D, k, v)
  // The picture's own levels, as the grade shader takes them.
  g.pixelStorei(g.UNPACK_COLORSPACE_CONVERSION_WEBGL, g.NONE)
  const at = (n: string) => g.getUniformLocation(prog, n)
  const loc = { texel: at('uTexel'), key: at('uKey'), similarity: at('uSimilarity'), blend: at('uBlend'), spillOf: at('uSpillOf'), spill: at('uSpill') }
  g.uniform1i(at('uImage'), 0)
  return {
    canvas,
    draw(media, w, h, c) {
      if (canvas.width !== w) canvas.width = w
      if (canvas.height !== h) canvas.height = h
      g.viewport(0, 0, w, h)
      g.texImage2D(g.TEXTURE_2D, 0, g.RGBA, g.RGBA, g.UNSIGNED_BYTE, media)
      const k = keyNumbers(c)
      g.uniform2f(loc.texel, 1 / w, 1 / h)
      g.uniform2f(loc.key, k.u, k.v)
      g.uniform1f(loc.similarity, k.similarity)
      g.uniform1f(loc.blend, k.blend)
      g.uniform1i(loc.spillOf, k.spillOf === 'green' ? 1 : k.spillOf === 'blue' ? 2 : 0)
      g.uniform1f(loc.spill, k.spill)
      g.drawArrays(g.TRIANGLE_STRIP, 0, 4)
    },
  }
}

let keyer: Keyer | null | undefined

/** `media`'s picture with the key's colour taken out, on a canvas to be read before anything else is drawn; null when
 *  it has no picture yet or there is no WebGL (the clip then shows uncut). */
export function cutOut(media: Media, c: Chroma): HTMLCanvasElement | null {
  const video = media instanceof HTMLVideoElement
  const w = video ? media.videoWidth : media.naturalWidth
  const h = video ? media.videoHeight : media.naturalHeight
  if (!(w > 0 && h > 0) || !(video ? media.readyState >= 2 : media.complete)) return null
  if (keyer === undefined) {
    keyer = createKeyer()
    // A lost context: the next picture gets a new one.
    keyer?.canvas.addEventListener('webglcontextlost', () => (keyer = undefined))
  }
  keyer?.draw(media, w, h, c)
  return keyer?.canvas ?? null
}

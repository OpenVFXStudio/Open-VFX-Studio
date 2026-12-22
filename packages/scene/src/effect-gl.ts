// The effect host's WebGL side (stage 3): one WebGL2 context per clip chain, driven by the host (effect-host.ts)
// through `Painter`. Plan: Open-VFX-Studio-dev plans/2026-12-18-effect-pages (Task 6).
//
// Pictures in the context keep one orientation: a texture's row 0 is the picture's top row (as texImage2D puts it for
// bytes, video and bitmaps alike), so passes between framebuffers need no flips, `ovs_uv` (0,0) is the top left, and
// `readPixels` of the last framebuffer gives rows top-down as the pump wants them. Only a draw onto the canvas (to show
// it, or to make a bitmap of it) flips, since a canvas shows its row 0 at the bottom.
//
// Alpha is straight throughout. Bitmaps are made with `premultiplyAlpha: 'none'` on both sides (the host's of the GL
// canvas, which is not premultiplied; the effect runtime's of `ovs.output`; the studio's posted pictures), since
// WebGL uploads an ImageBitmap as it was made, whatever UNPACK_PREMULTIPLY_ALPHA_WEBGL says.
import { gradeTables, type GradeTables, type LutPixels } from './grade-gl'
import { shaderPrelude, type HostGrade, type PictureRect, type SettingSpec, type UniformValue } from './effect-protocol'

// eslint-disable-next-line @typescript-eslint/no-explicit-any
type Win = any

export interface Picture {
  w: number
  h: number
}

/** A compile log with its line numbers (`0:<line>`) counted from the page's own GLSL, not the prelude before it. */
export function pageLog(log: string, preludeLines: number): string {
  return log.replace(/\b0:(\d+)/g, (m, n: string) => (Number(n) > preludeLines ? `0:${Number(n) - preludeLines}` : m))
}

/** A picture for the chain: the pump's bytes (rows top-down), the clip's video, or a bitmap the studio posted. */
export type Source =
  | { kind: 'bytes'; data: Uint8Array; w: number; h: number; picture?: PictureRect }
  | { kind: 'video'; el: HTMLVideoElement; w: number; h: number }
  | { kind: 'bitmap'; bitmap: ImageBitmap; w: number; h: number }

/** The host's WebGL side (one context); the host drives it. Tests give a fake, since jsdom has no WebGL. */
export interface Painter {
  /** Builds effect `index`'s program from the page's GLSL with `shaderPrelude(specs)` first: the log (page lines) or null. */
  addShader(index: number, glsl: string, specs: readonly SettingSpec[]): string | null
  /** Builds the grade pass from grade.frag: the log or null. */
  setGrade(frag: string): string | null
  /** Makes `source` the current picture, at `picture` in the frame (the host's `pictureRect`, or the pump's). The
   *  shader pages get it as `ovs_picture`. */
  load(source: Source, picture: PictureRect): void
  /** Runs effect `index`'s program on the current picture. */
  shader(index: number, uniforms: UniformValue[], at: { frame: number; time: number }): void
  /** The current picture as a bitmap (for a free-form page). */
  toBitmap(): Promise<ImageBitmap>
  /** Makes a page's output the current picture (stretched to the frame if it is another size). */
  fromBitmap(bitmap: ImageBitmap): void
  /** The grade pass on the current picture; `lut` holds the points of the LUT it names. */
  grade(u: HostGrade, lut?: LutPixels): void
  /** Shows the current picture on the host's canvas (studio). */
  present(): Promise<void>
  /** The current picture's bytes, rows top-down (socket). */
  read(out: Uint8Array): void
  /** True once the context is lost. */
  lost(): boolean
  /** Frees the GL objects and gives the context back. */
  dispose(): void
}

const ATTRS: WebGLContextAttributes = { premultipliedAlpha: false, preserveDrawingBuffer: true, antialias: false }

/** The quad's vertex shader for effect programs: `ovs_uv` is the frame's (0,0) top left (row 0 = top, see above). */
const VERT = `#version 300 es
in vec2 aPos;
out vec2 ovs_uv;
void main() {
  ovs_uv = aPos * 0.5 + 0.5;
  gl_Position = vec4(aPos, 0.0, 1.0);
}
`

/** Draws `uSrc` into the box `uRect` (pixels, from the top left) of a `uSize` frame, transparent around; `uFlip` for
 * a draw onto the canvas. One program fits the source, shows the result and stretches an odd-sized page output. */
const COPY_FRAG = `#version 300 es
precision highp float;
uniform sampler2D uSrc;
uniform vec4 uRect;
uniform vec2 uSize;
uniform bool uFlip;
in vec2 ovs_uv;
out vec4 color;
void main() {
  vec2 uv = vec2(ovs_uv.x, uFlip ? 1.0 - ovs_uv.y : ovs_uv.y);
  vec2 s = (uv * uSize - uRect.xy) / uRect.zw;
  color = (s.x < 0.0 || s.y < 0.0 || s.x > 1.0 || s.y > 1.0) ? vec4(0.0) : texture(uSrc, s);
}
`

/** grade.frag is GLSL ES 1.00 (it runs on WebGL 1 too): its vertex shader, `vUv` (0,0) the top left. */
const GRADE_VERT =
  'attribute vec2 aPos; varying vec2 vUv; void main() { vUv = aPos * 0.5 + 0.5; gl_Position = vec4(aPos, 0.0, 1.0); }'

const GRADE_UNIFORMS = ['uImage', 'uExposure', 'uContrast', 'uSaturation', 'uTemperature', 'uVibrance', 'uWashColor', 'uWashAmount', 'uWashes'] as const

/**
 * The real painter: a WebGL2 context on an OffscreenCanvas (`w×h`), two ping-pong RGBA8 textures with framebuffers,
 * the source in a texture of its own size. `visible` (studio) shows each result through a `bitmaprenderer` context,
 * so a frame half through its chain (a free-form page's input is drawn onto the GL canvas) is never shown. Null when
 * there is no WebGL2.
 */
export function createGlPainter(win: Win, w: number, h: number, visible: HTMLCanvasElement | null, scale = 1): Painter | null {
  const offscreen = typeof win.OffscreenCanvas === 'function'
  const canvas: OffscreenCanvas | HTMLCanvasElement = offscreen ? new win.OffscreenCanvas(w, h) : win.document.createElement('canvas')
  canvas.width = w
  canvas.height = h
  let gl: WebGL2RenderingContext | null = null
  try {
    gl = canvas.getContext('webgl2', ATTRS) as WebGL2RenderingContext | null
  } catch {
    gl = null
  }
  if (!gl) return null
  const g = gl
  let lostEvent = false
  ;(canvas as EventTarget).addEventListener('webglcontextlost', () => {
    lostEvent = true
  })
  const shown = (visible?.getContext('bitmaprenderer') ?? null) as ImageBitmapRenderingContext | null

  // The pictures' own levels and alpha: no colour conversion, no flips; bytes and video are uploaded straight (an
  // ImageBitmap is uploaded as it was made, whatever these say: see the top of this file).
  g.pixelStorei(g.UNPACK_FLIP_Y_WEBGL, false)
  g.pixelStorei(g.UNPACK_PREMULTIPLY_ALPHA_WEBGL, false)
  g.pixelStorei(g.UNPACK_COLORSPACE_CONVERSION_WEBGL, g.NONE)
  g.pixelStorei(g.UNPACK_ALIGNMENT, 1)
  g.pixelStorei(g.PACK_ALIGNMENT, 1)

  const shaders: WebGLShader[] = []
  const programs: WebGLProgram[] = []
  /** A program of two shaders, `aPos` at location 0; the fragment shader's (or link) log when it does not build. */
  const program = (vs: string, fs: string): { prog: WebGLProgram } | { error: string } => {
    const make = (type: number, src: string): WebGLShader | string => {
      const s = g.createShader(type)
      if (!s) return 'the shader could not be made (the context may be lost)'
      shaders.push(s)
      g.shaderSource(s, src)
      g.compileShader(s)
      return g.getShaderParameter(s, g.COMPILE_STATUS) ? s : g.getShaderInfoLog(s) || 'the shader did not compile'
    }
    const v = make(g.VERTEX_SHADER, vs)
    if (typeof v === 'string') return { error: v }
    const f = make(g.FRAGMENT_SHADER, fs)
    if (typeof f === 'string') return { error: f }
    const prog = g.createProgram()
    if (!prog) return { error: 'the program could not be made (the context may be lost)' }
    programs.push(prog)
    g.attachShader(prog, v)
    g.attachShader(prog, f)
    g.bindAttribLocation(prog, 0, 'aPos')
    g.linkProgram(prog)
    if (!g.getProgramParameter(prog, g.LINK_STATUS)) return { error: g.getProgramInfoLog(prog) || 'the program did not link' }
    return { prog }
  }
  const locations = (prog: WebGLProgram, names: readonly string[]) =>
    new Map(names.map((n) => [n, g.getUniformLocation(prog, n)] as const))

  const vao = g.createVertexArray()
  g.bindVertexArray(vao)
  const quad = g.createBuffer()
  g.bindBuffer(g.ARRAY_BUFFER, quad)
  g.bufferData(g.ARRAY_BUFFER, new Float32Array([-1, -1, 1, -1, -1, 1, 1, 1]), g.STATIC_DRAW)
  g.enableVertexAttribArray(0)
  g.vertexAttribPointer(0, 2, g.FLOAT, false, 0, 0)

  const texture = (): WebGLTexture => {
    const t = g.createTexture()!
    g.bindTexture(g.TEXTURE_2D, t)
    g.texParameteri(g.TEXTURE_2D, g.TEXTURE_MIN_FILTER, g.LINEAR)
    g.texParameteri(g.TEXTURE_2D, g.TEXTURE_MAG_FILTER, g.LINEAR)
    g.texParameteri(g.TEXTURE_2D, g.TEXTURE_WRAP_S, g.CLAMP_TO_EDGE)
    g.texParameteri(g.TEXTURE_2D, g.TEXTURE_WRAP_T, g.CLAMP_TO_EDGE)
    return t
  }
  const filter = (t: WebGLTexture, exact: boolean) => {
    g.bindTexture(g.TEXTURE_2D, t)
    const f = exact ? g.NEAREST : g.LINEAR
    g.texParameteri(g.TEXTURE_2D, g.TEXTURE_MIN_FILTER, f)
    g.texParameteri(g.TEXTURE_2D, g.TEXTURE_MAG_FILTER, f)
  }
  /** The source picture at its own size, and a page output of another size. */
  const src = texture()
  const scratch = texture()
  let srcSize: Picture = { w: 0, h: 0 }
  const ping = [texture(), texture()] as const
  const fbo = ping.map((t) => {
    g.bindTexture(g.TEXTURE_2D, t)
    g.texStorage2D(g.TEXTURE_2D, 1, g.RGBA8, w, h)
    const f = g.createFramebuffer()!
    g.bindFramebuffer(g.FRAMEBUFFER, f)
    g.framebufferTexture2D(g.FRAMEBUFFER, g.COLOR_ATTACHMENT0, g.TEXTURE_2D, t, 0)
    return f
  })
  /** Which ping texture holds the current picture. */
  let cur = 0

  const copyBuilt = program(VERT, COPY_FRAG)
  if ('error' in copyBuilt) {
    console.warn('effect host: the copy pass did not build:', copyBuilt.error)
    return null
  }
  const copyProg = copyBuilt.prog
  const copyLoc = locations(copyProg, ['uSrc', 'uRect', 'uSize', 'uFlip'])

  /** Draws with `prog` (its uniforms already set) reading `input` into `target` (null: the canvas). */
  const pass = (prog: WebGLProgram, input: WebGLTexture, target: WebGLFramebuffer | null) => {
    g.bindFramebuffer(g.FRAMEBUFFER, target)
    g.viewport(0, 0, w, h)
    g.useProgram(prog)
    g.activeTexture(g.TEXTURE0)
    g.bindTexture(g.TEXTURE_2D, input)
    g.bindVertexArray(vao)
    g.drawArrays(g.TRIANGLE_STRIP, 0, 4)
  }
  const copy = (input: WebGLTexture, rect: { x: number; y: number; w: number; h: number }, flip: boolean, target: WebGLFramebuffer | null) => {
    g.useProgram(copyProg)
    g.uniform1i(copyLoc.get('uSrc')!, 0)
    g.uniform4f(copyLoc.get('uRect')!, rect.x, rect.y, rect.w, rect.h)
    g.uniform2f(copyLoc.get('uSize')!, w, h)
    g.uniform1i(copyLoc.get('uFlip')!, flip ? 1 : 0)
    pass(copyProg, input, target)
  }
  const full = { x: 0, y: 0, w, h }
  /** Where the current picture's clip picture lies in the frame (`load`'s `picture`). */
  let picture: PictureRect = full
  /** Into the other ping texture: `draw` writes it, and it becomes the current picture. */
  const step = (draw: (target: WebGLFramebuffer) => void) => {
    const next = 1 - cur
    draw(fbo[next]!)
    cur = next
  }

  const steps = new Map<number, { prog: WebGLProgram; loc: Map<string, WebGLUniformLocation | null> }>()
  let grade: { prog: WebGLProgram; loc: Map<string, WebGLUniformLocation | null>; tables: GradeTables } | null = null

  const toBitmap = async (): Promise<ImageBitmap> => {
    copy(ping[cur]!, full, true, null)
    return offscreen ? (canvas as OffscreenCanvas).transferToImageBitmap() : win.createImageBitmap(canvas, { premultiplyAlpha: 'none' })
  }

  return {
    addShader(index, glsl, specs) {
      const prelude = shaderPrelude(specs)
      const built = program(VERT, prelude + glsl)
      if ('error' in built) return pageLog(built.error, prelude.split('\n').length - 1)
      const names = ['ovs_input', 'ovs_size', 'ovs_scale', 'ovs_picture', 'ovs_time', 'ovs_frame', ...specs.map((s) => s.name)]
      steps.set(index, { prog: built.prog, loc: locations(built.prog, names) })
      return null
    },
    setGrade(frag) {
      const built = program(GRADE_VERT, frag)
      if ('error' in built) return built.error
      grade?.tables.dispose()
      grade = { prog: built.prog, loc: locations(built.prog, GRADE_UNIFORMS), tables: gradeTables(g, built.prog) }
      return null
    },
    load(source, rect) {
      picture = rect
      g.bindTexture(g.TEXTURE_2D, src)
      if (source.kind === 'bytes') {
        if (srcSize.w === source.w && srcSize.h === source.h) {
          g.texSubImage2D(g.TEXTURE_2D, 0, 0, 0, source.w, source.h, g.RGBA, g.UNSIGNED_BYTE, source.data)
        } else {
          g.texImage2D(g.TEXTURE_2D, 0, g.RGBA8, source.w, source.h, 0, g.RGBA, g.UNSIGNED_BYTE, source.data)
        }
      } else {
        g.texImage2D(g.TEXTURE_2D, 0, g.RGBA8, g.RGBA, g.UNSIGNED_BYTE, source.kind === 'video' ? source.el : source.bitmap)
      }
      srcSize = { w: source.w, h: source.h }
      // A picture of the frame's size is copied texel for texel; the pump's bytes are the frame already (the picture
      // fitted inside), and so is copied whole.
      filter(src, source.w === w && source.h === h)
      step((t) => copy(src, source.kind === 'bytes' ? full : rect, false, t))
    },
    shader(index, uniforms, at) {
      const s = steps.get(index)
      if (!s) return
      g.useProgram(s.prog)
      const set = (name: string, f: (l: WebGLUniformLocation) => void) => {
        const l = s.loc.get(name)
        if (l) f(l)
      }
      set('ovs_input', (l) => g.uniform1i(l, 0))
      set('ovs_size', (l) => g.uniform2f(l, w, h))
      set('ovs_scale', (l) => g.uniform1f(l, scale))
      set('ovs_picture', (l) => g.uniform4f(l, picture.x / w, picture.y / h, picture.w / w, picture.h / h))
      set('ovs_time', (l) => g.uniform1f(l, at.time))
      set('ovs_frame', (l) => g.uniform1f(l, at.frame))
      for (const u of uniforms) {
        set(u.name, (l) => {
          if (u.type === 'float') g.uniform1f(l, u.value as number)
          else if (u.type === 'bool') g.uniform1i(l, u.value ? 1 : 0)
          else if (u.type === 'int') g.uniform1i(l, u.value as number)
          else g.uniform3f(l, ...(u.value as [number, number, number]))
        })
      }
      step((t) => pass(s.prog, ping[cur]!, t))
    },
    toBitmap,
    fromBitmap(bitmap) {
      if (bitmap.width === w && bitmap.height === h) {
        const next = 1 - cur
        g.bindTexture(g.TEXTURE_2D, ping[next]!)
        g.texSubImage2D(g.TEXTURE_2D, 0, 0, 0, g.RGBA, g.UNSIGNED_BYTE, bitmap)
        cur = next
      } else {
        g.bindTexture(g.TEXTURE_2D, scratch)
        g.texImage2D(g.TEXTURE_2D, 0, g.RGBA8, g.RGBA, g.UNSIGNED_BYTE, bitmap)
        step((t) => copy(scratch, full, false, t))
      }
    },
    grade(u, lut) {
      if (!grade) return
      const { prog, loc, tables } = grade
      g.useProgram(prog)
      g.uniform1i(loc.get('uImage') ?? null, 0)
      g.uniform1f(loc.get('uExposure') ?? null, u.uExposure)
      g.uniform1f(loc.get('uContrast') ?? null, u.uContrast)
      g.uniform1f(loc.get('uSaturation') ?? null, u.uSaturation)
      g.uniform1f(loc.get('uTemperature') ?? null, u.uTemperature)
      g.uniform1f(loc.get('uVibrance') ?? null, u.uVibrance)
      g.uniform3fv(loc.get('uWashColor') ?? null, u.uWashColor)
      g.uniform1fv(loc.get('uWashAmount') ?? null, u.uWashAmount)
      g.uniform1i(loc.get('uWashes') ?? null, u.uWashes)
      tables.set(u, lut)
      step((t) => pass(prog, ping[cur]!, t))
    },
    async present() {
      if (!shown) return
      shown.transferFromImageBitmap(await toBitmap())
    },
    read(out) {
      g.bindFramebuffer(g.FRAMEBUFFER, fbo[cur]!)
      g.readPixels(0, 0, w, h, g.RGBA, g.UNSIGNED_BYTE, out)
    },
    lost: () => lostEvent || g.isContextLost(),
    dispose() {
      for (const t of [src, scratch, ...ping]) g.deleteTexture(t)
      for (const f of fbo) g.deleteFramebuffer(f)
      grade?.tables.dispose()
      for (const p of programs) g.deleteProgram(p)
      for (const s of shaders) g.deleteShader(s)
      g.deleteBuffer(quad)
      g.deleteVertexArray(vao)
      // Given back at once: Chromium holds only a few contexts per page (GradedMedia's lesson).
      ;(g.getExtension('WEBGL_lose_context') as WEBGL_lose_context | null)?.loseContext()
    },
  }
}

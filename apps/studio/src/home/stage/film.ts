// One small WebGL2 engine for the home screen: ribbons of glossy film whose cells are pictures, and words of solid
// letters in any script. Units are pixels of the page, the middle is 0, y goes up, z comes nearer.
import type { Placed } from '../glyphs'
import * as S from './shaders'

export const { PIC, PITCH, GAP } = S
/** Slices across the film. */
const M = 8
/** Slices of a letter, from its back to its face. */
const SLICES = 72
export const clamp = (x: number, a = 0, b = 1) => Math.max(a, Math.min(b, x))
export const smooth = (x: number) => ((x = clamp(x)), x * x * (3 - 2 * x))
export const mix = (a: number, b: number, k: number) => a + (b - a) * k

/**
 * A map of distances from what is drawn on a canvas, 0.5 at the edge. Every pixel takes its nearest edge pixel
 * (Felzenszwalb and Huttenlocher), then measures to the line that runs through that pixel: which way it runs is in the
 * covers around it, how far from the middle in its own (after Gustavson). So a stroke that is almost level has no steps.
 */
function distances(ctx: CanvasRenderingContext2D, w: number, h: number, reach: number): Uint8Array<ArrayBuffer> {
  const px = ctx.getImageData(0, 0, w, h).data, n = w * h, out = new Uint8Array(n), INF = 1e20
  const c = new Float32Array(n), G = new Float64Array(n), near = new Int32Array(n), NX = new Float32Array(n), NY = new Float32Array(n), OFF = new Float32Array(n)
  for (let i = 0; i < n; i++) { c[i] = px[i * 4 + 3]! / 255; G[i] = INF; near[i] = -1 }
  for (let y = 1; y < h - 1; y++) for (let x = 1; x < w - 1; x++) {
    const i = y * w + x, v = c[i]!
    if (v <= 0 || (v >= 1 && c[i - 1]! > 0 && c[i + 1]! > 0 && c[i - w]! > 0 && c[i + w]! > 0)) continue
    // Out of the letter: from much cover to little.
    let nx = c[i - w - 1]! + c[i + w - 1]! + 2 * c[i - 1]! - c[i - w + 1]! - c[i + w + 1]! - 2 * c[i + 1]!, ny = c[i - w - 1]! + c[i - w + 1]! + 2 * c[i - w]! - c[i + w - 1]! - c[i + w + 1]! - 2 * c[i + w]!
    const l = Math.hypot(nx, ny)
    if (l < 1e-4) continue
    nx /= l; ny /= l
    const p = Math.max(Math.abs(nx), Math.abs(ny)), q = Math.min(Math.abs(nx), Math.abs(ny)), a1 = 0.5 * q / p
    // How far the pixel's middle is outside the line.
    OFF[i] = v < a1 ? 0.5 * (p + q) - Math.sqrt(2 * p * q * v) : v < 1 - a1 ? (0.5 - v) * p : -0.5 * (p + q) + Math.sqrt(2 * p * q * (1 - v))
    NX[i] = nx; NY[i] = ny; G[i] = 0
  }
  const m = Math.max(w, h), f = new Float64Array(m), v = new Uint16Array(m), z = new Float64Array(m + 1), was = new Int32Array(m)
  const line = (at: number, step: number, len: number, first: boolean) => {
    let k = 0
    v[0] = 0; z[0] = -INF; z[1] = INF
    for (let q = 0; q < len; q++) { f[q] = G[at + q * step]!; was[q] = first ? at + q * step : near[at + q * step]! }
    for (let q = 1; q < len; q++) {
      let s
      do { const r = v[k]!; s = (f[q]! - f[r]! + q * q - r * r) / (q - r) / 2 } while (s <= z[k]! && --k > -1)
      k++; v[k] = q; z[k] = s; z[k + 1] = INF
    }
    for (let q = 0, j = 0; q < len; q++) { while (z[j + 1]! < q) j++; const r = v[j]!; G[at + q * step] = f[r]! + (q - r) * (q - r); near[at + q * step] = was[r]! }
  }
  for (let x = 0; x < w; x++) line(x, w, h, true)
  for (let y = 0; y < h; y++) line(y * w, 1, w, false)
  for (let i = 0; i < n; i++) {
    let d = reach
    if (G[i] === 0) d = OFF[i]!
    else if (G[i]! < (reach + 2) * (reach + 2)) {
      const e = near[i]!, dx = i % w - e % w, dy = ((i / w) | 0) - ((e / w) | 0)
      const along = Math.abs(dx * NX[e]! + dy * NY[e]! + OFF[e]!), beside = Math.max(0, Math.abs(dy * NX[e]! - dx * NY[e]!) - 0.75)
      d = Math.hypot(along, beside) * (c[i]! > 0.5 ? -1 : 1)
    } else if (c[i]! > 0.5) d = -reach
    out[i] = clamp(Math.round(255 * (0.5 - d / (2 * reach))), 0, 255)
  }
  return out
}

type Three = [number, number, number]
type Four = [number, number, number, number]
/** A picture on the film (or a clear piece of it): where it is along the film and how long, in film widths. */
export type Cell = {
  aspect: number
  /** Its place in the sheet of pictures; -2: blank, -3: clear film. */
  layer: number
  id: number
  /** Upside down on the strip, so that it is the right way up where it rests. */
  flip?: boolean
  x: number
  w: number
}
export type Ribbon = {
  /** Slices along. */
  N: number
  W: number
  feed: number
  on: number
  hover: number
  cells: Cell[]
  period: number
  fit: number
  closed: boolean
  curl: number
  stiff: number
  /** Where it goes (X) and which way is across (A), where it really is (C), how far it is from there (D) and how fast (V). */
  X: Float32Array
  A: Float32Array
  C: Float32Array
  D: Float32Array
  V: Float32Array
  /** How long it is up to each slice. */
  S: Float32Array
  pos: Float32Array<ArrayBuffer>
  nor: Float32Array<ArrayBuffer>
  st: Float32Array<ArrayBuffer>
  vao: WebGLVertexArrayObject
  buf: WebGLBuffer[]
  count: number
  info: WebGLTexture
}
/** A line of a word: in our own block capitals (`block`) or in the letters of a font. `y`: its middle. */
export type Line = { size: number; y: number; mid: number; font: string; units: string[]; block?: Placed[] }
export type Letter = { char: string; row: number; wide: number; x: number; y: number; w: number; h: number; uv: Four; q: Four; on: number }
export type Word = { lines: Line[]; at: Three; deep: number; fat: number; alpha: number; map: WebGLTexture; vao: WebGLVertexArrayObject; inst: WebGLBuffer; texel: [number, number]; letters: Letter[] }
/** The wall: how the picture now and the one before hang (there, bright, soft, bright above), how they fill it, how far
 *  the one has gone over the other and from where. */
export type Ground = { go: number; shadow: number; foot: number; words: number; from: [number, number]; now: Four; was: Four; fitNow: Four; fitWas: Four; green: Three }
/** What the shaders are told. (One that a shader does not ask for is not there, and telling it does nothing.) */
type Told = 'd' | 't' | 'tCells' | 'tMap' | 'tNow' | 'tPics' | 'tPrint' | 'tShade' | 'tShadow' | 'tWas' | 'uAlpha' | 'uAmb' | 'uAsp' | 'uAt' | 'uBase' | 'uBlank' | 'uCount' | 'uDeep' | 'uDepthPass' | 'uEye' | 'uFace' | 'uFaint' | 'uFat' | 'uFeed' | 'uFitNow' | 'uFitWas' | 'uFloor' | 'uFoot' | 'uFrom' | 'uGloss' | 'uGlow' | 'uGo' | 'uGreen' | 'uHalf' | 'uHover' | 'uKey' | 'uL' | 'uLight' | 'uLow' | 'uNow' | 'uPeriod' | 'uQuiet' | 'uShadow' | 'uSide' | 'uSky' | 'uSlices' | 'uSoft' | 'uTex' | 'uWall' | 'uWas' | 'uWords'
export type Film = NonNullable<ReturnType<typeof start>>

export function start(canvas: HTMLCanvasElement, opts: { light: Three; eye: (w: number, h: number) => number; weak: boolean }) {
  const got = canvas.getContext('webgl2', { antialias: true, alpha: true, premultipliedAlpha: true, failIfMajorPerformanceCaveat: !opts.weak, powerPreference: 'low-power' })
  if (!got) return null
  const g = got
  const shader = (t: number, s: string) => { const x = g.createShader(t)!; g.shaderSource(x, s); g.compileShader(x); return x }
  const program = (vs: string, fs: string) => {
    const p = g.createProgram(), a = shader(g.VERTEX_SHADER, vs), b = shader(g.FRAGMENT_SHADER, fs)
    g.attachShader(p, a); g.attachShader(p, b); g.linkProgram(p)
    if (!g.getProgramParameter(p, g.LINK_STATUS)) throw new Error([g.getShaderInfoLog(a), g.getShaderInfoLog(b), g.getProgramInfoLog(p)].join('\n'))
    const u = {} as Record<Told, WebGLUniformLocation | null>, n = g.getProgramParameter(p, g.ACTIVE_UNIFORMS) as number
    for (let i = 0; i < n; i++) { const { name } = g.getActiveUniform(p, i)!; u[name as Told] = g.getUniformLocation(p, name) }
    return { p, u }
  }
  const P = { film: program(S.FILM_V, S.FILM_F), filmD: program(S.DEPTH_FILM_V, S.DEPTH_FILM_F), word: program(S.WORD_V, S.WORD_F), wordD: program(S.WORD_V, S.WORD_DF), flat: program(S.FLAT_V, S.FLAT_F), flatW: program(S.FLATW_V, S.FLATW_F), blur: program(S.FULL_V, S.BLUR_F), ground: program(S.FULL_V, S.GROUND_F) }
  const T2 = g.TEXTURE_2D, TA = g.TEXTURE_2D_ARRAY
  const textures: WebGLTexture[] = []
  const tex = (target: number, unit: number, set: Record<string, number> = {}) => {
    const t = g.createTexture(); textures.push(t); g.activeTexture(g.TEXTURE0 + unit); g.bindTexture(target, t)
    for (const [k, v] of Object.entries({ TEXTURE_WRAP_S: g.CLAMP_TO_EDGE, TEXTURE_WRAP_T: g.CLAMP_TO_EDGE, TEXTURE_MIN_FILTER: g.LINEAR, TEXTURE_MAG_FILTER: g.LINEAR, ...set })) g.texParameteri(target, g[k as 'TEXTURE_WRAP_S'], v)
    return t
  }
  const use = (target: number, unit: number, t: WebGLTexture | null) => { g.activeTexture(g.TEXTURE0 + unit); g.bindTexture(target, t) }
  const aniso = g.getExtension('EXT_texture_filter_anisotropic'), sharp = (t: number) => aniso && g.texParameterf(t, aniso.TEXTURE_MAX_ANISOTROPY_EXT, 8)
  const MIP = { TEXTURE_MIN_FILTER: g.LINEAR_MIPMAP_LINEAR }

  // The shadow map, and the soft shadow on what is behind.
  const SM = 2048, shadowTex = tex(T2, 0, { TEXTURE_COMPARE_MODE: g.COMPARE_REF_TO_TEXTURE, TEXTURE_COMPARE_FUNC: g.LEQUAL })
  g.texImage2D(T2, 0, g.DEPTH_COMPONENT24, SM, SM, 0, g.DEPTH_COMPONENT, g.UNSIGNED_INT, null)
  const shadowFb = g.createFramebuffer()
  g.bindFramebuffer(g.FRAMEBUFFER, shadowFb); g.framebufferTexture2D(g.FRAMEBUFFER, g.DEPTH_ATTACHMENT, T2, shadowTex, 0); g.drawBuffers([g.NONE])
  const wall = [0, 1].map(() => ({ t: tex(T2, 1), f: g.createFramebuffer(), w: 0, h: 0 }))

  const LAYERS = 24, L = 768, pics = tex(TA, 2, MIP)
  g.texStorage3D(TA, 9, g.RGBA8, L, L, LAYERS); sharp(TA)
  let [live, was] = [0, 1].map(() => { const t = tex(T2, 3, MIP); g.texImage2D(T2, 0, g.RGBA, 1, 1, 0, g.RGBA, g.UNSIGNED_BYTE, new Uint8Array([20, 20, 20, 255])); sharp(T2); return t }) as [WebGLTexture, WebGLTexture]
  const print = tex(T2, 5, { ...MIP, TEXTURE_WRAP_S: g.REPEAT })
  {
    const c = Object.assign(document.createElement('canvas'), { width: 2048, height: 32 }), x = c.getContext('2d')!
    x.fillRect(0, 0, 2048, 32); x.fillStyle = '#fff'; x.font = '700 21px "Segoe UI", sans-serif'; x.textBaseline = 'middle'
    for (let i = 0; i < 6; i++) { x.fillText(i % 2 ? 'SAFETY FILM' : 'OVS 5020', i * 341 + 10, 17); x.fillText('▸ ' + (12 + i), i * 341 + 170, 17); x.fillText(12 + i + 'A', i * 341 + 270, 17) }
    g.texImage2D(T2, 0, g.RGBA, g.RGBA, g.UNSIGNED_BYTE, c); g.generateMipmap(T2)
  }

  // The light, and the page as it sees it.
  const LD = (() => { const v = opts.light, l = Math.hypot(...v); return v.map((x) => x / l) as Three })()
  const size = { w: 1, h: 1, r: 1 }
  /** Pixels of the canvas for one of the page: finer on a small page, plain where it is slow (`calmer`). */
  let fine = 1.5
  let eye = 2600, mat = new Float32Array(16)
  function resize() {
    const w = Math.max(1, canvas.clientWidth), h = Math.max(1, canvas.clientHeight), dpr = Math.min((devicePixelRatio || 1) * (w * h < 2.4e6 ? fine : Math.min(1, fine)), 2, Math.sqrt(8.3e6 / (w * h)))
    canvas.width = Math.round(w * dpr); canvas.height = Math.round(h * dpr)
    eye = opts.eye(w, h)
    const r = Math.hypot(w, h) * 0.62, z = LD, lx = Math.hypot(z[2], z[0]), x: Three = [z[2] / lx, 0, -z[0] / lx], far = r * 2
    const y: Three = [z[1] * x[2] - z[2] * x[1], z[2] * x[0] - z[0] * x[2], z[0] * x[1] - z[1] * x[0]]
    mat = new Float32Array([x[0] / r, y[0] / r, -z[0] / far, 0, x[1] / r, y[1] / r, -z[1] / far, 0, x[2] / r, y[2] / r, -z[2] / far, 0, 0, 0, 0, 1])
    Object.assign(size, { w, h, r })
    for (const b of wall) {
      b.w = Math.round(w / 3); b.h = Math.round(h / 3)
      use(T2, 1, b.t); g.texImage2D(T2, 0, g.R8, b.w, b.h, 0, g.RED, g.UNSIGNED_BYTE, null)
      g.bindFramebuffer(g.FRAMEBUFFER, b.f); g.framebufferTexture2D(g.FRAMEBUFFER, g.COLOR_ATTACHMENT0, T2, b.t, 0)
    }
  }

  const ribbons: Ribbon[] = [], words: Word[] = []
  const look = {
    key: [2.3, 2.25, 2.15] as Three, amb: [0.62, 0.62, 0.62] as Three, low: [0.34, 0.33, 0.32] as Three, sky: [0.5, 0.5, 0.5] as Three, floor: [0.1, 0.1, 0.1] as Three,
    base: [0.012, 0.012, 0.013] as Three, face: [0.92, 0.89, 0.8] as Three, blank: [0.043, 0.81, 0.49] as Three, side: [1, 1, 1] as Three, faint: 1,
    gloss: 1, glow: 0.84, soft: 9,
    /** How far behind the words the wall is; how far behind them the film begins to go out of focus (0: never). */
    wall: -260, quiet: 0,
    ground: null as Ground | null,
  }

  /** A picture into place `i` of the sheet, drawn out to a square (its cell gives it its shape back). */
  let fresh = false
  function picture(i: number, img: CanvasImageSource) {
    const c = Object.assign(document.createElement('canvas'), { width: L, height: L }), x = c.getContext('2d')!
    x.imageSmoothingQuality = 'high'; x.drawImage(img, 0, 0, L, L)
    use(TA, 2, pics); g.texSubImage3D(TA, 0, 0, 0, i, L, L, 1, g.RGBA, g.UNSIGNED_BYTE, c); fresh = true
  }
  function setLive(v: TexImageSource) { use(T2, 3, live); g.texImage2D(T2, 0, g.RGBA, g.RGBA, g.UNSIGNED_BYTE, v); g.generateMipmap(T2) }

  /** The wall's picture becomes the one before; the next one is set with live(). */
  const swap = () => { [live, was] = [was, live] }


  function ribbon(o: { slices: number; stiff: number; closed: boolean; curl: number }): Ribbon {
    const N = o.slices, a3 = () => new Float32Array((N + 1) * 3), all = (N + 1) * (M + 1)
    const r = { N, W: 100, feed: 0, on: 1, hover: -1, cells: [] as Cell[], period: 1, fit: 1, closed: o.closed, curl: o.curl, stiff: o.stiff, C: a3(), D: a3(), V: a3(), X: a3(), A: a3(), S: new Float32Array(N + 1), pos: new Float32Array(all * 3), nor: new Float32Array(all * 3), st: new Float32Array(all * 2) } as Ribbon
    const idx = new Uint32Array(N * M * 6)
    let k = 0
    for (let i = 0; i < N; i++) for (let j = 0; j < M; j++) { const a = i * (M + 1) + j, b = a + M + 1; idx.set([a, b, a + 1, b, b + 1, a + 1], k); k += 6 }
    r.vao = g.createVertexArray(); g.bindVertexArray(r.vao)
    r.buf = [3, 3, 2].map((n, i) => { const b = g.createBuffer(); g.bindBuffer(g.ARRAY_BUFFER, b); g.enableVertexAttribArray(i); g.vertexAttribPointer(i, n, g.FLOAT, false, 0, 0); return b })
    g.bindBuffer(g.ELEMENT_ARRAY_BUFFER, g.createBuffer()); g.bufferData(g.ELEMENT_ARRAY_BUFFER, idx, g.STATIC_DRAW); g.bindVertexArray(null)
    r.count = idx.length; r.info = tex(T2, 4, { TEXTURE_MIN_FILTER: g.NEAREST, TEXTURE_MAG_FILTER: g.NEAREST })
    ribbons.push(r)
    return r
  }
  /** What is on it, over and over. */
  function fill(r: Ribbon, cells: Omit<Cell, 'x' | 'w'>[]) {
    let x = GAP / 2
    r.cells = cells.map((c) => { const w = PIC * c.aspect, k = { ...c, x, w }; x += w + GAP; return k })
    const raw = x - GAP / 2
    r.period = Math.max(PITCH, Math.round(raw / PITCH) * PITCH)
    r.cells.forEach((c) => { c.x *= r.period / raw; c.w *= r.period / raw })
  }

  function setWord(w: Word) {
    const most = Math.max(1, ...w.lines.map((l) => (l.block ?? l.units).length))
    const U = clamp(Math.floor(7600 / (most * 1.36)), 90, 256), pad = Math.round(U * 0.18), R = Math.round(U * 0.15), c = document.createElement('canvas'), x = c.getContext('2d', { willReadFrequently: true })!
    let W = 0, y = pad
    const rows = w.lines.map((l) => {
      x.font = `800 ${U}px ${l.font}`
      const units: { ch: string; x: number; w: number; b?: Placed }[] = l.block ? l.block.map((b) => ({ ch: b.char, x: b.x * U, w: b.glyph.width * U, b })) : l.units.map((ch, i) => ({ ch, x: x.measureText(l.units.slice(0, i).join('')).width * 0.95, w: x.measureText(ch).width }))
      const wide = units.length ? Math.max(...units.map((u) => u.x + u.w)) : 1
      // Marks stand over the capitals: this row is that much higher.
      const up = Math.max(0, ...(l.block ?? []).flatMap((b) => b.glyph.parts.flatMap((p) => p.outer.map((q) => q[1] - 1)))) * U, r = { l, units, wide, y, up }
      W = Math.max(W, units.reduce((s, u) => s + u.w + pad * 2, 0)); y += U * 1.3 + up + pad
      return r
    })
    c.width = Math.min(8192, Math.ceil(W + pad * 2)); c.height = Math.ceil(y)
    x.fillStyle = '#fff'; x.textBaseline = 'alphabetic'
    const all: Letter[] = []
    for (const [row, r] of rows.entries()) {
      x.font = `800 ${U}px ${r.l.font}`
      let px = pad
      const k = r.l.size / U
      for (const u of r.units) {
        if (u.ch.trim()) {
          if (u.b) {
            x.save(); x.translate(px, r.y + r.up + U); x.scale(U, -U); x.beginPath()
            for (const p of u.b.glyph.parts) for (const o of [p.outer, ...p.holes]) { o.forEach((q, i) => (i ? x.lineTo(q[0], q[1]) : x.moveTo(q[0], q[1]))); x.closePath() }
            x.fill(); x.restore()
          } else x.fillText(u.ch, px, r.y + U)
          // The letter's box: its baseline is `U + 6` below the box's top.
          const top = r.y - 6, tall = U * 1.3 + r.up + 12
          // A mark may be wider than its letter (Ï).
          const out = u.b ? Math.max(0, ...u.b.glyph.parts.flatMap((p) => p.outer.map((q) => -q[0]))) * U : 0, left = px - pad * 0.8 - out, bw = u.w + pad * 1.6 + out * 2
          all.push({ char: u.ch, row, wide: u.w * k, x: (u.x + u.w / 2 - r.wide / 2) * k, y: r.l.y + (U + r.up + 6 - U * r.l.mid - tall / 2) * k, w: bw * k, h: tall * k, uv: [left / c.width, top / c.height, (left + bw) / c.width, (top + tall) / c.height], q: [0, 0, 0, 0], on: 1 })
        }
        px += u.w + pad * 2
      }
    }
    w.map ??= tex(T2, 6, MIP); use(T2, 6, w.map); g.pixelStorei(g.UNPACK_ALIGNMENT, 1)
    g.texImage2D(T2, 0, g.R8, c.width, c.height, 0, g.RED, g.UNSIGNED_BYTE, distances(x, c.width, c.height, R)); g.pixelStorei(g.UNPACK_ALIGNMENT, 4); g.generateMipmap(T2)
    w.texel = [1.5 / c.width, 1.5 / c.height]; w.letters = all
    if (!w.vao) {
      w.vao = g.createVertexArray(); g.bindVertexArray(w.vao)
      g.bindBuffer(g.ARRAY_BUFFER, g.createBuffer()); g.bufferData(g.ARRAY_BUFFER, new Float32Array([-0.5, -0.5, 0.5, -0.5, -0.5, 0.5, 0.5, 0.5]), g.STATIC_DRAW)
      g.enableVertexAttribArray(0); g.vertexAttribPointer(0, 2, g.FLOAT, false, 0, 0)
      w.inst = g.createBuffer(); g.bindBuffer(g.ARRAY_BUFFER, w.inst)
      for (const [i, n, o] of [[1, 4, 0], [2, 4, 16], [3, 4, 32], [4, 1, 48]] as Three[]) { g.enableVertexAttribArray(i); g.vertexAttribPointer(i, n, g.FLOAT, false, 52, o); g.vertexAttribDivisor(i, SLICES) }
      g.bindVertexArray(null)
    }
  }
  function word(o: { lines: Line[]; deep: number; fat: number }): Word { const w = { at: [0, 0, 0], alpha: 0, ...o } as unknown as Word; words.push(w); setWord(w); return w }
  function drop(w: Word) { words.splice(words.indexOf(w), 1); g.deleteTexture(w.map); g.deleteBuffer(w.inst); g.deleteVertexArray(w.vao) }

  /** The film's waves. Answers whether anything still moves. */
  function step(dt: number, hand: { x: number; y: number; vx: number; vy: number } | null) {
    let e = 0
    const n = Math.min(5, Math.ceil(dt / 0.006)), h = dt / n
    for (const r of ribbons) {
      const { D, V, C, N } = r
      for (let s = 0; s < n; s++) {
        for (let i = 0; i <= N; i++) {
          let q = 0
          if (hand) { const dx = C[i * 3]! - hand.x, dy = C[i * 3 + 1]! - hand.y; q = Math.exp(-(dx * dx + dy * dy) / 16000) }
          const l = (i ? i - 1 : r.closed ? N - 1 : 0) * 3, m = (i < N ? i + 1 : r.closed ? 1 : N) * 3
          for (let k = 0; k < 3; k++) {
            const a = i * 3 + k
            let f = -r.stiff * D[a]! + 1300 * (D[l + k]! + D[m + k]! - 2 * D[a]!) - 3.4 * V[a]!
            if (hand && q > 0.01) f += k === 0 ? q * hand.vx * 5 : k === 1 ? q * hand.vy * 5 : -q * Math.hypot(hand.vx, hand.vy) * 1.6
            V[a] = clamp(V[a]! + f * h, -4000, 4000)
          }
        }
        for (let a = 0; a < D.length; a++) D[a] = clamp(D[a]! + V[a]! * h, -200, 200)
      }
      for (let a = 0; a < V.length; a += 5) e = Math.max(e, Math.abs(V[a]!) * 0.1, Math.abs(D[a]!))
    }
    return e > 0.12
  }

  /** Lays a ribbon out from its path: r.X (where) and r.A (across), one for every slice. */
  function lay(r: Ribbon) {
    const { N, X, A, C, D, S: len, pos, nor, st, W } = r
    len[0] = 0
    for (let i = 0; i <= N; i++) {
      for (let k = 0; k < 3; k++) C[i * 3 + k] = X[i * 3 + k]! + D[i * 3 + k]!
      if (i) len[i] = len[i - 1]! + Math.hypot(X[i * 3]! - X[i * 3 - 3]!, X[i * 3 + 1]! - X[i * 3 - 2]!, X[i * 3 + 2]! - X[i * 3 - 1]!)
    }
    r.fit = r.closed ? (Math.max(1, Math.round(len[N]! / W / r.period)) * r.period) / (len[N]! / W) : 1
    for (let i = 0; i <= N; i++) {
      let a = Math.max(0, i - 1) * 3, b = Math.min(N, i + 1) * 3
      if (r.closed) { a = (i ? i - 1 : N - 1) * 3; b = (i < N ? i + 1 : 1) * 3 }
      let tx = C[b]! - C[a]!, ty = C[b + 1]! - C[a + 1]!, tz = C[b + 2]! - C[a + 2]!, l = Math.hypot(tx, ty, tz) || 1
      tx /= l; ty /= l; tz /= l
      let wx = A[i * 3]!, wy = A[i * 3 + 1]!, wz = A[i * 3 + 2]!
      const d = wx * tx + wy * ty + wz * tz
      wx -= d * tx; wy -= d * ty; wz -= d * tz; l = Math.hypot(wx, wy, wz) || 1; wx /= l; wy /= l; wz /= l
      const nx = ty * wz - tz * wy, ny = tz * wx - tx * wz, nz = tx * wy - ty * wx, bend = r.curl / 0.13
      // How far behind the name it is here goes along as the length of the normal.
      const far = look.quiet ? 1 + 1.02 * smooth((-C[i * 3 + 2]! / look.quiet - 0.78) / 0.27) : 1
      for (let j = 0; j <= M; j++) {
        const v = j / M - 0.5, o = (i * (M + 1) + j) * 3, curl = r.curl * (0.25 - v * v) * W, q = v * 0.26 * bend
        pos[o] = C[i * 3]! + wx * v * W + nx * curl; pos[o + 1] = C[i * 3 + 1]! + wy * v * W + ny * curl; pos[o + 2] = C[i * 3 + 2]! + wz * v * W + nz * curl
        nor[o] = (nx + wx * q) * far; nor[o + 1] = (ny + wy * q) * far; nor[o + 2] = (nz + wz * q) * far
        st[(o / 3) * 2] = (len[i]! / W) * r.fit; st[(o / 3) * 2 + 1] = j / M
      }
    }
    ;[pos, nor, st].forEach((a, i) => { g.bindBuffer(g.ARRAY_BUFFER, r.buf[i]!); g.bufferData(g.ARRAY_BUFFER, a, g.DYNAMIC_DRAW) })
    const inf = new Float32Array(64 * 2 * 4)
    r.cells.slice(0, 64).forEach((c, i) => { inf.set([c.x, c.w, c.layer, 0], i * 4); inf.set([0, 0, c.id, c.flip ? 1 : 0], (64 + i) * 4) })
    use(T2, 4, r.info); g.texImage2D(T2, 0, g.RGBA32F, 64, 2, 0, g.RGBA, g.FLOAT, inf)
  }

  type Program = ReturnType<typeof program>
  type U = Program['u']
  const common = ({ p, u }: Program): U => {
    g.useProgram(p); g.uniform2f(u.uHalf, size.w / 2, size.h / 2); g.uniform1f(u.uEye, eye); g.uniformMatrix4fv(u.uLight, false, mat); g.uniform3fv(u.uL, LD)
    g.uniform1i(u.tShadow, 0); g.uniform1f(u.uSoft, look.soft / size.r / 2)
    return u
  }
  const drawRibbon = (u: U, r: Ribbon) => {
    if (u.tCells) { use(T2, 4, r.info); g.uniform1i(u.tCells, 4); g.uniform1i(u.uCount, Math.min(64, r.cells.length)); g.uniform1f(u.uPeriod, r.period) }
    g.uniform1f(u.uFeed, r.feed); if (u.uQuiet) g.uniform1f(u.uQuiet, look.quiet); if (u.uFaint) g.uniform1f(u.uFaint, look.faint)
    g.bindVertexArray(r.vao); g.drawElements(g.TRIANGLES, r.count, g.UNSIGNED_INT, 0)
  }
  const eachRibbon = (u: U) => ribbons.forEach((r) => r.on > 0 && drawRibbon(u, r))
  const eachWord = (u: U, pass: number) => {
    for (const w of words) {
      if (w.alpha <= 0.01 || !w.letters.length) continue
      const a = new Float32Array(w.letters.length * 13)
      w.letters.forEach((l, i) => a.set([l.x, l.y, l.w, l.h, ...l.uv, ...l.q, l.on], i * 13))
      g.bindVertexArray(w.vao); g.bindBuffer(g.ARRAY_BUFFER, w.inst); g.bufferData(g.ARRAY_BUFFER, a, g.DYNAMIC_DRAW)
      use(T2, 6, w.map); g.uniform1i(u.tMap, 6); g.uniform1i(u.uSlices, SLICES); g.uniform1f(u.uDeep, w.deep); g.uniform3fv(u.uSide, look.side); g.uniform3f(u.uAt, ...w.at); g.uniform1i(u.uDepthPass, pass)
      g.uniform1f(u.uFat, w.fat); g.uniform1f(u.uAlpha, w.alpha); g.uniform2f(u.uTex, ...w.texel); g.uniform3fv(u.uFace, look.face)
      g.drawArraysInstanced(g.TRIANGLE_STRIP, 0, 4, w.letters.length * SLICES)
    }
  }
  function draw() {
    if (fresh) { use(TA, 2, pics); g.generateMipmap(TA); fresh = false }
    ribbons.forEach(lay)
    g.disable(g.BLEND); g.enable(g.DEPTH_TEST)
    g.activeTexture(g.TEXTURE0); g.bindTexture(T2, null)
    g.bindFramebuffer(g.FRAMEBUFFER, shadowFb); g.viewport(0, 0, SM, SM); g.clear(g.DEPTH_BUFFER_BIT)
    g.enable(g.POLYGON_OFFSET_FILL); g.polygonOffset(2, 4); eachRibbon(common(P.filmD)); eachWord(common(P.wordD), 1); g.disable(g.POLYGON_OFFSET_FILL)
    const [a, b] = wall as [(typeof wall)[number], (typeof wall)[number]], G = look.ground
    g.clearColor(0, 0, 0, 0)
    if (G) {
      g.disable(g.DEPTH_TEST); use(T2, 1, null); g.bindFramebuffer(g.FRAMEBUFFER, a.f); g.viewport(0, 0, a.w, a.h); g.clear(g.COLOR_BUFFER_BIT)
      let u = common(P.flat); g.uniform1f(u.uWall, look.wall); eachRibbon(u)
      u = common(P.flatW); g.uniform1f(u.uWall, look.wall); eachWord(u, 0)
      u = P.blur.u; g.useProgram(P.blur.p); g.bindVertexArray(null); g.uniform1i(u.t, 1)
      for (const k of [0.6, 0.3]) for (const [from, to, x, y] of [[a, b, k, 0], [b, a, 0, k]] as const) { g.bindFramebuffer(g.FRAMEBUFFER, to.f); use(T2, 1, from.t); g.uniform2f(u.d, x / a.w, y / a.h); g.drawArrays(g.TRIANGLES, 0, 3) }
    }
    g.bindFramebuffer(g.FRAMEBUFFER, null); g.viewport(0, 0, canvas.width, canvas.height); g.clear(g.COLOR_BUFFER_BIT | g.DEPTH_BUFFER_BIT)
    if (G) {
      const u = P.ground.u; g.disable(g.DEPTH_TEST); g.useProgram(P.ground.p); g.bindVertexArray(null); use(T2, 1, a.t); use(T2, 3, live); use(T2, 7, was)
      g.uniform1i(u.tShade, 1); g.uniform1i(u.tNow, 3); g.uniform1i(u.tWas, 7); g.uniform1f(u.uAsp, size.w / size.h); g.uniform1f(u.uGo, G.go); g.uniform1f(u.uShadow, G.shadow); g.uniform1f(u.uFoot, G.foot); g.uniform1f(u.uWords, G.words); g.uniform2fv(u.uFrom, G.from)
      g.uniform4fv(u.uNow, G.now); g.uniform4fv(u.uWas, G.was); g.uniform4fv(u.uFitNow, G.fitNow); g.uniform4fv(u.uFitWas, G.fitWas); g.uniform3fv(u.uGreen, G.green); g.drawArrays(g.TRIANGLES, 0, 3)
    }
    use(T2, 0, shadowTex); g.enable(g.DEPTH_TEST); g.enable(g.SAMPLE_ALPHA_TO_COVERAGE); g.enable(g.BLEND); g.blendFunc(g.ONE, g.ONE_MINUS_SRC_ALPHA)
    let u = common(P.word); g.uniform3fv(u.uKey, look.key); g.uniform3fv(u.uAmb, look.amb); g.uniform3fv(u.uLow, look.low); eachWord(u, 0)
    if (look.quiet) g.disable(g.SAMPLE_ALPHA_TO_COVERAGE)
    u = common(P.film); use(TA, 2, pics); use(T2, 5, print)
    g.uniform1i(u.tPics, 2); g.uniform1i(u.tCells, 4); g.uniform1i(u.tPrint, 5)
    g.uniform3fv(u.uKey, look.key); g.uniform3fv(u.uSky, look.sky); g.uniform3fv(u.uFloor, look.floor); g.uniform3fv(u.uBase, look.base); g.uniform1f(u.uGloss, look.gloss); g.uniform3fv(u.uBlank, look.blank)
    for (const r of ribbons) if (r.on > 0) { use(T2, 4, r.info); g.uniform1i(u.uCount, r.cells.length); g.uniform1f(u.uPeriod, r.period); g.uniform1f(u.uGlow, look.glow); g.uniform1f(u.uHover, r.hover); drawRibbon(u, r) }
    g.disable(g.SAMPLE_ALPHA_TO_COVERAGE)
  }
  /** Where on the page a point is, and how large there. */
  const project = (x: number, y: number, z: number): Three => { const e = eye / (eye - z); return [size.w / 2 + x * e, size.h / 2 - y * e, e] }
  resize()
  return {
    look, ribbons, size, picture, live: setLive, swap, lay, ribbon, fill, word, drop, project, step, draw, resize,
    /** Plainer pixels, where it draws too slowly. */
    calmer() { fine = 0.8; resize() },
    get lost() { return g.isContextLost() },
    /** Gives everything back at once: the card's memory is the editor's now. */
    dispose() { textures.forEach((t) => g.deleteTexture(t)); g.getExtension('WEBGL_lose_context')?.loseContext(); canvas.width = canvas.height = 1 },
  }
}

/** The cell of a ribbon under a point of the page, the nearest one to the eye. */
export function hit(f: Film, r: Ribbon, px: number, py: number): { i: number; z: number; cell: Cell | null } | null {
  let best: { i: number; d: number; z: number } | null = null
  for (let i = 0; i <= r.N; i++) {
    const z = r.C[i * 3 + 2]!, [x, y, e] = f.project(r.C[i * 3]!, r.C[i * 3 + 1]!, z), d = Math.hypot(px - x, py - y)
    if (d < r.W * e * 0.46 && (!best || z > best.z + 30 || (Math.abs(z - best.z) <= 30 && d < best.d))) best = { i, d, z }
  }
  if (!best) return null
  const s = (((r.S[best.i]! / r.W) * r.fit + r.feed) % r.period + r.period) % r.period
  return { i: best.i, z: best.z, cell: r.cells.find((k) => s >= k.x - GAP / 2 && s < k.x + k.w + GAP / 2) ?? null }
}

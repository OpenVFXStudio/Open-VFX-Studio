// "The film winds the window": the whole opening as one function of time. The middle of the window is 0, y goes up, z comes nearer;
// the window's own plane is z = 0, so what lies there lies exactly on its pixels. A unit is such that the window is about 1104 x 690.
import * as S from './wind-shaders.js'
const clamp = (x, a = 0, b = 1) => Math.max(a, Math.min(b, x)), mix = (a, b, k) => a + (b - a) * k, smooth = (x) => ((x = clamp(x)), x * x * (3 - 2 * x))
const cross = (a, b) => [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]], norm = (a) => { const l = Math.hypot(...a) || 1; return a.map((v) => v / l) }
const hit = (x, w) => Math.exp(-((x / w) ** 2)), rnd = (i) => { const x = Math.sin(i * 127.1 + 11.7) * 43758.5453; return x - Math.floor(x) }

/** Seconds. The film winds the block in RUSH; at the hand over JERK pulls it tight, then the rows turn over, STEP after one another, the wave RUN long and a point of it TURN. */
/** The lamp's colours; the user chose blue on 2026-12-23 and wants silver kept. key: what it lights, light and fall: through the film, near and sinking, room: its breath in the dark. */
export const LIGHTS = {
  blue: { key: [0.80, 1.30, 2.20], light: [0.50, 0.80, 1.18], fall: [2.0, 1.45, 1.0], room: [0.006, 0.014, 0.030] },
  silver: { key: [1.75, 1.80, 1.90], light: [0.86, 0.92, 1.00], fall: [1.25, 1.15, 1.0], room: [0.014, 0.016, 0.020] },
}
export const LIGHT = 'blue'

export const RUSH = 0.51, REST = 0.03, JERK = 0.10, STEP = 0.040, RUN = 0.15, TURN = 0.19, HAND = JERK + 0.005 + STEP * 4 + RUN + TURN + 0.004
/** How long the room takes to get light again after the window stands. */
export const BACK = 0.35
/** Loose turns: how wide, how near, how far back their middle is; how long a turn stays loose; where the first one comes in. */
const RAD = [900, 330, 130], LAG = 0.7, ENTER = [0.42, 0.78], IN = [-60, -150, 0]
/** The block the film is wound on, half as wide. */
const BLOCK = 335, NEAR = 165
/** The eye: near and wide, and low, so that the film stands over the person; it goes to the middle as the window comes to stand. */
const EYE = 880, HIGH = 300, LOW = -150

/** canvas: as large as the display, in its own pixels. place: the window in it, { x, y, w, h } from the top left. radius: its round corners. */
export function wind(canvas, place, radius = 8) {
  const U = Math.min(place.w / 1104, place.h / 690), win = { w: place.w / U, h: place.h / U }
  const g = canvas.getContext('webgl2', { antialias: false, alpha: true, premultipliedAlpha: true, preserveDrawingBuffer: true, powerPreference: 'high-performance' })
  if (!g || !g.getExtension('EXT_color_buffer_float') && !g.getExtension('EXT_color_buffer_half_float')) return null
  // All are given to the driver first and asked for afterwards: it makes them side by side.
  const shader = (t, s) => { const x = g.createShader(t); g.shaderSource(x, s); g.compileShader(x); return x }
  const give = ([vs, fs]) => { const p = g.createProgram(), a = shader(g.VERTEX_SHADER, vs), b = shader(g.FRAGMENT_SHADER, fs); g.attachShader(p, a); g.attachShader(p, b); g.linkProgram(p); return { p, a, b } }
  const ask = ({ p, a, b }) => {
    if (!g.getProgramParameter(p, g.LINK_STATUS)) throw new Error([g.getShaderInfoLog(a), g.getShaderInfoLog(b), g.getProgramInfoLog(p)].join('\n'))
    const u = {}, n = g.getProgramParameter(p, g.ACTIVE_UNIFORMS); for (let i = 0; i < n; i++) { const { name } = g.getActiveUniform(p, i); u[name.replace('[0]', '')] = g.getUniformLocation(p, name) }
    return { p, u }
  }
  const each = (o, f) => Object.fromEntries(Object.entries(o).map(([k, v]) => [k, f(v)]))
  const P = each(each({ band: [S.BAND_V('eye'), S.BAND_F], bandSun: [S.BAND_V('sun'), S.BAND_D], bandWall: [S.BAND_V('wall'), S.BAND_D], reel: [S.REEL_V('eye'), S.REEL_F], reelSun: [S.REEL_V('sun'), S.REEL_D], reelWall: [S.REEL_V('wall'), S.REEL_D], add: [S.FULL_V, S.ADD_F], blur: [S.FULL_V, S.BLUR_F], last: [S.FULL_V, S.LAST_F] }, give), ask)
  const T2 = g.TEXTURE_2D
  const tex = (target, unit, o = {}) => { const t = g.createTexture(); g.activeTexture(g.TEXTURE0 + unit); g.bindTexture(target, t); for (const [k, v] of Object.entries({ TEXTURE_WRAP_S: g.CLAMP_TO_EDGE, TEXTURE_WRAP_T: g.CLAMP_TO_EDGE, TEXTURE_MIN_FILTER: g.LINEAR, TEXTURE_MAG_FILTER: g.LINEAR, ...o })) g.texParameteri(target, g[k], v); return t }
  const use = (target, unit, t) => { g.activeTexture(g.TEXTURE0 + unit); g.bindTexture(target, t) }
  const fb = (t, at = g.COLOR_ATTACHMENT0) => { const f = g.createFramebuffer(); g.bindFramebuffer(g.FRAMEBUFFER, f); if (t) g.framebufferTexture2D(g.FRAMEBUFFER, at, T2, t, 0); return f }

  const SM = 2048, sunT = tex(T2, 0, { TEXTURE_COMPARE_MODE: g.COMPARE_REF_TO_TEXTURE, TEXTURE_COMPARE_FUNC: g.LEQUAL })
  g.texStorage2D(T2, 1, g.DEPTH_COMPONENT24, SM, SM); const sunF = fb(sunT, g.DEPTH_ATTACHMENT); g.drawBuffers([g.NONE])
  const homeT = tex(T2, 3); g.texStorage2D(T2, 1, g.RGBA8, place.w, place.h)
  // ---- shapes: one band's grid (along, across), the reel's rings
  const grid = (cols, rows, data, sizes, idx) => {
    const vao = g.createVertexArray(); g.bindVertexArray(vao); const stride = sizes.reduce((a, b) => a + b) * 4
    g.bindBuffer(g.ARRAY_BUFFER, g.createBuffer()); g.bufferData(g.ARRAY_BUFFER, new Float32Array(data), g.STATIC_DRAW)
    let o = 0; sizes.forEach((n, i) => { g.enableVertexAttribArray(i); g.vertexAttribPointer(i, n, g.FLOAT, false, stride, o); o += n * 4 })
    const e = idx ?? []; if (!idx) for (let i = 0; i < cols; i++) for (let j = 0; j < rows; j++) { const a = i * (rows + 1) + j, b = a + rows + 1; e.push(a, b, a + 1, b, b + 1, a + 1) }
    g.bindBuffer(g.ELEMENT_ARRAY_BUFFER, g.createBuffer()); g.bufferData(g.ELEMENT_ARRAY_BUFFER, new Uint32Array(e), g.STATIC_DRAW); g.bindVertexArray(null); return { vao, n: e.length }
  }
  const N = 300, M = 8, bd = []; for (let i = 0; i <= N; i++) for (let j = 0; j <= M; j++) bd.push((i / N) * 2 - 1, j / M - 0.5)
  const band = grid(N, M, bd, [2])
  const RN = 120, rd = [], ri = []
  // where, k, height, —, kind, normal out, normal up
  for (const [k0, h0, k1, h1, kind, nr, nh] of [[1, -0.5, 1, 0.5, -1, 1, 0], [1, 0.5, 0, 0.5, 0, 0, 1], [1, -0.5, 0, -0.5, 0, 0, -1], [1, 0.5, 0, 0.5, 1, 0, 1], [1, -0.5, 0, -0.5, 1, 0, -1], [0, 0.5, 0, -0.5, 2, -1, 0]]) {
    const b0 = rd.length / 7
    for (let i = 0; i <= RN; i++) for (const [k, h] of [[k0, h0], [k1, h1]]) rd.push((i / RN) * Math.PI * 2, k, h * (kind === 1 ? 1.06 : 1), 0, kind, nr, nh)
    for (let i = 0; i < RN; i++) { const a = b0 + i * 2; ri.push(a, a + 2, a + 1, a + 2, a + 3, a + 1) }
  }
  const roll = grid(0, 0, rd, [4, 3], ri)

  // ---- the turns, laid as a winding machine lays them: five down, two wide ones up over them, crossing at one angle
  const hw = win.w / 2, hh = win.h / 2, cy = 0, rows = 5, tall = win.h / rows, W = 152, turns = 7
  const lin = (h) => [1, 3, 5].map((i) => (parseInt(h.slice(i, i + 2), 16) / 255) ** 2.2)
  const LAYER = [{ row: [0, 1, 2, 3, 4], slant: 0.10, front: 0, round: 105 }, { row: [3, 1], slant: -0.15, front: 84, round: 150 }]
  const SAG = [[3, 26], [9, -34], [5, 18], [10, 30], [4, -22]], SLAT = [0, 6, 2, 5, 4], bands = []
  LAYER.forEach((l, k) => l.row.forEach((row, j) => { const i = bands.length, end = hh - tall * (row + 0.5); bands.push({ i, row, at: end * [0.86, 0.80][k], end, slant: l.slant, tip: 0.15, run: [0.22, -0.3][k], turn: i, slat: SLAT[row] === i, front: l.front + j * 2, round: l.round, loose: [-l.slant * 2.2, [-70, -90][k], 0.36, 1.0 + 0.06 * k] }) }))
  bands[0].loose = [0.20, -40, 0.36, 0.62]
  const behind = (b) => b.at + b.tip * (b.front - 2 * b.round), far = (b) => b.at * 0.55 + b.loose[1]
  bands.forEach((b, i) => { const a = bands[i - 1] ?? b, c = bands[i + 1] ?? b; b.join = [(behind(a) - behind(b)) / 2, (behind(c) - behind(b)) / 2, (far(a) - far(b)) / 2, (far(c) - far(b)) / 2]; b.bend = [(a.loose[0] - b.loose[0]) / 2, (c.loose[0] - b.loose[0]) / 2] })

  const long = (b) => (2 * BLOCK + Math.PI * b.round) / W
  bands.forEach((b, i) => (b.from = i ? bands[i - 1].from + long(bands[i - 1]) + long(b) : 0))

  const u0 = 0.43, END = turns + LAG + 0.05
  const head = (t) => { const x = t / RUSH; return u0 + (END - u0) * (x <= 0 ? 0.13 * x : 0.13 * x + 0.87 * x ** 2.1) }
  const when = (u) => { let a = 0, c = RUSH * 1.2; for (let k = 0; k < 40; k++) { const m = (a + c) / 2; head(m) > u ? (c = m) : (a = m) } return a }
  for (const b of bands) b.laid = when(b.turn + 0.5 + LAG * 0.8)
  /** Where the loose film is at turn u: the shader's own path, for the reel at its head. */
  function loose(u) {
    const b = bands[clamp(Math.floor(u), 0, turns - 1)], f = u - b.turn, th = (f - 0.5) * 2 * Math.PI, al = RAD[0] * Math.sin(th)
    const p = [-al, b.at * 0.55 + b.loose[1] - (b.loose[0] + (1 - smooth(f / 0.34)) * b.bend[0] + smooth((f - 0.66) / 0.34) * b.bend[1]) * al + (1 - smooth(f / 0.34)) * b.join[2] + smooth((f - 0.66) / 0.34) * b.join[3], RAD[2] + RAD[1] * Math.cos(th) * mix(1, b.loose[3], 0.5 + 0.5 * Math.cos(th))]
    if (b.i === 0) { const e = clamp((ENTER[1] - u) / (ENTER[1] - ENTER[0])) ** 2, k = Math.max(0, ENTER[0] - u); IN.forEach((v, i) => (p[i] += e * v + k * [1900, 2300, 500][i])) }
    return { p, b }
  }
  const R0 = 185, CORE = 60, last = turns - 0.44, out = when(last)
  function reelAt(t) {
    const u = head(t), gone = t > out, v = gone ? last : u, { p, b } = loose(v), n = loose(v + 0.01).p, tan = norm(n.map((x, k) => x - p[k])), ax0 = norm([b.loose[0], 1, b.loose[2]])
    const d = ax0[0] * tan[0] + ax0[1] * tan[1] + ax0[2] * tan[2], ax = norm(ax0.map((x, k) => x - d * tan[k])); let o = cross(ax, tan)
    if (o[0] * p[0] + o[2] * p[2] < 0) o = o.map((x) => -x)
    // The roll lies outside the film that comes off it, and is spent as the turns are laid.
    const left = clamp(1 - v / last), r = Math.sqrt(CORE * CORE + left * (R0 * R0 - CORE * CORE)), c = p.map((x, k) => x + o[k] * r * 0.98)
    if (gone) { const k = t - out; [-5200, 1100, 2400].forEach((s, i) => (c[i] += s * k)) }
    return { c: [c[0], c[1] + cy, c[2]], ax, x: o, r, on: t - out < 0.35, spin: v * 26 + (gone ? (t - out) * 60 : 0), at: p }
  }

  // ---- the light and the page
  const L = norm([-0.80, 0.34, -0.52]), DOWN = norm([-0.2, 0.28, 1]), size = {}
  const look = { ...LIGHTS[LIGHT], fill: [0.62, 0.80, 1.05], base: lin('#1d1e21'), haze: lin('#07090d'), green: lin('#19f09a'), glow: 1.0, dim: 0.90, shade: 0.5, wall: -170 }
  let eye = EYE, mat, ms, msF, one, oneF, sum, sumF, sh = []
  {
    const w = canvas.width / U, h = canvas.height / U, r = 936, z = L, lx = Math.hypot(z[2], z[0]), x = [z[2] / lx, 0, -z[0] / lx], far = r * 2, y = cross(z, x)
    mat = new Float32Array([x[0] / r, y[0] / r, -z[0] / far, 0, x[1] / r, y[1] / r, -z[1] / far, 0, x[2] / r, y[2] / r, -z[2] / far, 0, 0, 0, 0, 1])
    // The film is drawn at up to 2560 x 1440 and laid over a larger display smoothly; the window's picture is always point for point.
    const k = Math.min(1, Math.sqrt(3.7e6 / (canvas.width * canvas.height))), W_ = Math.round(canvas.width * k), H_ = Math.round(canvas.height * k)
    // mid: where the window's middle is on the display, from -1 to 1.
    Object.assign(size, { w, h, r, W: W_, H: H_, mid: [((place.x + place.w / 2) / canvas.width) * 2 - 1, 1 - ((place.y + place.h / 2) / canvas.height) * 2] })
    ms = [g.RGBA16F, g.DEPTH_COMPONENT24].map((f) => { const b = g.createRenderbuffer(); g.bindRenderbuffer(g.RENDERBUFFER, b); g.renderbufferStorageMultisample(g.RENDERBUFFER, 4, f, size.W, size.H); return b })
    msF = fb(); g.framebufferRenderbuffer(g.FRAMEBUFFER, g.COLOR_ATTACHMENT0, g.RENDERBUFFER, ms[0]); g.framebufferRenderbuffer(g.FRAMEBUFFER, g.DEPTH_ATTACHMENT, g.RENDERBUFFER, ms[1])
    one = tex(T2, 5); g.texStorage2D(T2, 1, g.RGBA16F, size.W, size.H); oneF = fb(one)
    sum = tex(T2, 6); g.texStorage2D(T2, 1, g.RGBA16F, size.W, size.H); sumF = fb(sum)
    sh = [0, 1, 2].map(() => { const t = tex(T2, 7); const a = { w: Math.round(w / 3), h: Math.round(h / 3), t }; g.texStorage2D(T2, 1, g.RGBA16F, a.w, a.h); a.f = fb(t); return a })
  }

  /** The camera comes down from above the roll to under the film. */
  const camY = (t) => mix(HIGH, LOW, smooth(t / (RUSH * 0.62)))
  /** Everything that is one number for the whole picture at time t; go: seconds since the hand over began. */
  function state(t, go) {
    const u = head(t), reel = reelAt(t)
    // The jerk: a breath of slack, then every layer is pulled tight at once.
    let k = 0; if (go > 0) { const a = clamp((go - 0.012) / (JERK - 0.012)); k = -0.10 * Math.sin(clamp(go / 0.03) * Math.PI) + a ** 2.4; if (go > JERK) k = 1 + (go < 0.42 ? 0.022 * Math.exp(-(go - JERK) * 20) * Math.sin((go - JERK) * 70) : 0) }
    const free = 1 - clamp(k), pull = 0.075 * smooth(t / 0.12) * (1 - smooth((t - RUSH * 0.8) / 0.2)) * Math.min(1, 7 / ((head(t + 0.005) - head(t - 0.005)) * 100)) ** 1.6, over = Math.max(0, t - RUSH), sway = smooth(over / 1.2), snap = over ? Math.exp(-over * 6) * Math.sin(over * 17) : 0
    // Wound, the block turns slowly and heavily, and swings back; it leans away at its top, so that one looks up at it.
    const ry = free * ((pull * reel.at[0]) / 700 * (0.35 + 0.65 * reel.at[2] / 700) + 0.10 - (0.22 - 0.12 * sway) * smooth(t / RUSH) + 0.17 * sway * Math.sin(over * 0.7) + 0.075 * snap)
    const rx = free * (-0.17 + 0.03 * sway * Math.sin(over * 0.7) - 0.05 * snap), c = Math.cos(ry), s = Math.sin(ry), a = Math.cos(rx), b = Math.sin(rx)
    return { t, go, u, reel, tight: k, closed: smooth((t - RUSH) / 0.18), G: new Float32Array([c, b * s, -a * s, 0, a, b, s, -b * c, a * c]), near: NEAR + (60 - 185 * sway) * smooth(t / RUSH) + 12 * Math.sin(over * 0.5) * sway - 34 * snap, cam: [40 * free * (1 - sway), camY(t) * free],
      // The lamp stands behind, to the left; while we wait it passes slowly behind the block and comes back.
      lamp: [mix(-430 + 640 * sway * (0.5 - 0.5 * Math.cos(over * 1.25)), 700, go > 0 ? smooth((go - 0.01) / 0.50) : 0), 60 + 50 * Math.sin(over * 0.8) * sway - 40 * smooth(go / 0.4), -210], glow: look.glow * (0.8 + 0.3 * smooth(t / 0.2)) * (1 - 0.22 * smooth(go / JERK)) * (1 - 0.8 * smooth((go - 0.36) / 0.22)) * (1 + 1.3 * hit(go - JERK - 0.012, 0.02)), // at the hand over it runs ahead of the turning rows and is gone
      // The weight: as it goes tight the whole picture is knocked, for one picture down, for the next a little up; the lamp flares.
      knock: go > 0 ? [5 * hit(go - JERK - 0.006, 0.009) - 2 * hit(go - JERK - 0.025, 0.010), -11 * hit(go - JERK - 0.006, 0.009) + 4 * hit(go - JERK - 0.025, 0.010)] : [0, 0],
      // The green line runs at the film's head; while we wait it runs along the strip again and again.
      run: [!over ? u : over < 0.35 ? turns + over * 6 : (((over - 0.35) / 1.9) % 1) * (turns + 1.8), 1 - smooth(go / 0.12)] }
  }
  /** How far a turn has run round by time t: thrown on by the winding, then at its own full speed. */
  const feedOf = (b, t) => { const k = Math.max(0, t - b.laid - 0.03); return b.run * (k - 0.16 * (1 - Math.exp(-k / 0.16))) }
  const eyeOn = ({ p, u }, o, q) => {
    g.useProgram(p); g.uniform2f(u.uHalf, size.w / 2, size.h / 2); g.uniform1f(u.uEye, eye); g.uniform2fv(u.uCam, q.cam); g.uniform1f(u.uFocus, q.near * (1 - clamp(q.tight))); g.uniformMatrix4fv(u.uLight, false, mat); g.uniform3fv(u.uL, L); g.uniform3fv(u.uDown, DOWN); g.uniform2fv(u.uLens, o.lens); g.uniform2f(u.uJit, o.jit[0] + size.mid[0] + q.knock[0] * 2 / size.w, o.jit[1] + size.mid[1] + q.knock[1] * 2 / size.h); g.uniform1f(u.uWall, look.wall)
    if (u.tShadow) { g.uniform1i(u.tShadow, 0); g.uniform1f(u.uSoft, 9 / size.r / 2); g.uniform1f(u.uSpin, o.spin); g.uniform1i(u.uTaps, o.taps); g.uniform3fv(u.uKey, look.key); g.uniform3fv(u.uFill, look.fill); g.uniform3fv(u.uLight3, look.light); g.uniform3fv(u.uFall, look.fall); g.uniform3fv(u.uBase, look.base); g.uniform3fv(u.uHaze, look.haze); g.uniform3fv(u.uGreen, look.green); g.uniform3fv(u.uLamp3, q.lamp); g.uniform1f(u.uGlow, q.glow); g.uniform1f(u.uPool, mix(370, 235, clamp(q.tight))); g.uniform2fv(u.uRun, q.run); g.uniform1i(u.tHome, 3); if (u.uCorner) g.uniform1f(u.uCorner, radius / U) }
    return u }
  function drawAll(pb, pr, q, o) {
    let u = eyeOn(pb, o, q)
    g.uniform2f(u.uWin, hw, hh); g.uniform2f(u.uFlip, RUN, TURN); g.uniform1f(u.uCy, cy); g.uniform1f(u.uHead, q.u); g.uniform1f(u.uLag, LAG); g.uniform1f(u.uT, q.t); g.uniform1f(u.uGo, q.go); g.uniform1f(u.uTight, q.tight); g.uniform1f(u.uBlock, BLOCK); g.uniform1f(u.uTall, tall); g.uniform1f(u.uW, W); g.uniform1f(u.uNear, q.near)
    g.uniformMatrix3fv(u.uG, false, q.G); g.uniform3fv(u.uRad, RAD); g.uniform2fv(u.uEnter, ENTER); g.uniform3fv(u.uIn, IN); g.bindVertexArray(band.vao)
    for (const b of bands) {
      if (q.u < b.turn - 0.01 && b.i) continue
      if (q.go > JERK + 0.012 && !b.slat) continue // under the slats now, seen by nobody
      const rowGo = JERK + 0.005 + STEP * b.row
      g.uniform1f(u.uTurn, b.turn); g.uniform1f(u.uFirst, b.i ? 0 : 1); g.uniform1f(u.uGoAt, rowGo); g.uniform1f(u.uRound, b.round); g.uniform1f(u.uFront, b.front); g.uniform1f(u.uRow, b.slat ? 0 : -16 + b.i); g.uniform1f(u.uLift, 0); g.uniform2fv(u.uSag, SAG[b.row]); if (u.uNeg) g.uniform1f(u.uNeg, b.slat && carried ? clamp((q.go - 0.05) / 0.05) : 0); g.uniform1f(u.uAge, q.t - b.laid)
      g.uniform4f(u.uLie, mix(b.at, b.end, clamp(q.tight)), b.slant, b.tip, q.closed); g.uniform4fv(u.uLoose, b.loose); g.uniform4fv(u.uJoin, b.join); g.uniform2fv(u.uBend, b.bend)
      const f = feedOf(b, q.t); g.uniform1f(u.uFeed, f - b.from)
      // A row is cut from its back as the wave comes to its ends.
      if (u.uCutAt) q.go > JERK ? g.uniform2f(u.uCutAt, 0.05 - 0.05 * smooth((q.go - rowGo) / 0.05), 0.05 - 0.05 * smooth((q.go - rowGo - RUN * 0.77) / 0.05)) : g.uniform2f(u.uCutAt, 9, 9)
      if (u.uSmear) { const v = Math.abs(feedOf(b, q.t + 0.001) - f) * 1000; g.uniform1f(u.uSmear, v * o.gap) }
      g.drawElements(g.TRIANGLES, band.n, g.UNSIGNED_INT, 0)
    }
    const r = q.reel; if (!r.on) return
    u = eyeOn(pr, o, q); g.bindVertexArray(roll.vao); g.uniform3fv(u.uC, r.c); g.uniform3fv(u.uAx, r.ax); g.uniform3fv(u.uX, r.x); g.uniform4f(u.uRe, r.r, CORE, W, r.spin)
    if (u.uSmear) g.uniform1f(u.uSmear, 0.1); if (u.uFast) g.uniform1f(u.uFast, o.quick)
    g.drawElements(g.TRIANGLES, roll.n, g.UNSIGNED_INT, 0)
  }
  let carried = false
  const still = { lens: [0, 0], jit: [0, 0], spin: 0, taps: 1, gap: 0 }

  /** Draws the moment t (seconds from the click). hand: when the window was ready. n: moments put together into one picture, for blur and depth. */
  function draw(t, hand = 1e9, { n = 0, open = mix(0.0065, 0.0085, smooth((t - 0.1) / 0.3)) + 0.004 * smooth((t - RUSH - 0.1) / 0.3), taps, most = 40, slow = 1, back = false } = {}) {
    open *= slow
    const go = t - hand, stands = go >= HAND, moving = t < RUSH + 0.08 || (go > 0 && go < HAND)
    let quick = 0, way = [0, 0], roll = [0, 0, 0.001, 1]
    {
      const on = (t) => { const { c } = reelAt(Math.max(0, t)), e = eye / Math.max(200, eye - c[2]); return [(c[0] - 40 * c[2] / eye) * e, (c[1] - camY(t) * c[2] / eye) * e] }, [a, b] = [on(t - open / 2), on(t + open / 2)], fast = t < out + 0.12 ? Math.hypot(b[0] - a[0], b[1] - a[1]) : 0
      n ||= Math.round(clamp(fast / (most > 60 ? 3 : 13), Math.min(most, moving ? (most > 60 ? 48 : 14) : most > 60 ? 16 : 6), most))
      quick = smooth((fast - 45) / 110)
      // Only the roll is drawn out, never far, and not as it leaves: the block beside it stays sharp.
      if (fast && t + open / 2 < out) { const cap = Math.min(1, 24 / ((fast / n) * 2.2)); const r = reelAt(t), e = eye / Math.max(200, eye - r.c[2]), m = on(t); way = [((b[0] - a[0]) / n / size.w) * 2.2 * cap, ((b[1] - a[1]) / n / size.h) * 2.2 * cap]; roll = [0.5 + size.mid[0] / 2 + m[0] / size.w, 0.5 + size.mid[1] / 2 + m[1] / size.h, (r.r * e * 1.25 + fast / 2) / size.h, size.w / size.h] }
    }
    taps ??= n > 8 ? 5 : 12
    g.disable(g.BLEND); g.disable(g.DEPTH_TEST); g.clearColor(0, 0, 0, 0)
    g.bindFramebuffer(g.FRAMEBUFFER, sumF); g.viewport(0, 0, size.W, size.H); g.clear(g.COLOR_BUFFER_BIT)
    use(T2, 3, homeT);
    const every = Math.max(1, Math.floor(n / 4)); let shades = 0
    g.bindFramebuffer(g.FRAMEBUFFER, sh[1].f); g.viewport(0, 0, sh[1].w, sh[1].h); g.clear(g.COLOR_BUFFER_BIT)
    // Once the window stands there is no film to draw: only the last line of light, and the room getting light again.
    if (!stands) for (let i = 0; i < n; i++) {
      const ti = t + open * ((i + 0.5) / n - 0.5), gi = go > 0 ? Math.max(1e-4, ti - hand) : go, q = state(Math.max(0, ti), gi)
      const a = i * 2.399963 + 0.7, r = Math.sqrt((i + 0.5) / n), aim = go > 0 && go > HAND - 0.02 ? 0 : 1, o = { lens: [Math.cos(a) * r * 0.011, Math.sin(a) * r * 0.011], jit: [((((i + 0.5) * 0.7549) % 1) - 0.5) * (1.4 / size.W) * aim, ((((i + 0.5) * 0.5698) % 1) - 0.5) * (1.4 / size.H) * aim], spin: i * 1.7, taps, quick, gap: open / n }
      use(T2, 0, null); g.bindFramebuffer(g.FRAMEBUFFER, sunF); g.viewport(0, 0, SM, SM); g.enable(g.DEPTH_TEST); g.clear(g.DEPTH_BUFFER_BIT); g.enable(g.POLYGON_OFFSET_FILL); g.polygonOffset(2, 4); drawAll(P.bandSun, P.reelSun, q, still); g.disable(g.POLYGON_OFFSET_FILL)
      if (i % every === 0) {
        shades++; use(T2, 7, null); g.disable(g.DEPTH_TEST); g.bindFramebuffer(g.FRAMEBUFFER, sh[0].f); g.viewport(0, 0, sh[0].w, sh[0].h); g.clear(g.COLOR_BUFFER_BIT); drawAll(P.bandWall, P.reelWall, q, still)
        g.enable(g.BLEND); g.blendFunc(g.ONE, g.ONE); g.useProgram(P.add.p); g.bindVertexArray(null); g.uniform1i(P.add.u.t, 7); g.uniform1f(P.add.u.k, 1); use(T2, 7, sh[0].t); g.bindFramebuffer(g.FRAMEBUFFER, sh[1].f); g.drawArrays(g.TRIANGLES, 0, 3); g.disable(g.BLEND); g.enable(g.DEPTH_TEST)
      }
      use(T2, 0, sunT); g.bindFramebuffer(g.FRAMEBUFFER, msF); g.viewport(0, 0, size.W, size.H); g.clear(g.COLOR_BUFFER_BIT | g.DEPTH_BUFFER_BIT); g.enable(g.SAMPLE_ALPHA_TO_COVERAGE); drawAll(P.band, P.reel, q, o); g.disable(g.SAMPLE_ALPHA_TO_COVERAGE)
      g.bindFramebuffer(g.READ_FRAMEBUFFER, msF); g.bindFramebuffer(g.DRAW_FRAMEBUFFER, oneF); g.blitFramebuffer(0, 0, size.W, size.H, 0, 0, size.W, size.H, g.COLOR_BUFFER_BIT, g.NEAREST)
      g.disable(g.DEPTH_TEST); g.enable(g.BLEND); g.blendFunc(g.ONE, g.ONE); g.bindFramebuffer(g.FRAMEBUFFER, sumF); g.useProgram(P.add.p); g.bindVertexArray(null); use(T2, 5, one); g.uniform1i(P.add.u.t, 5); g.uniform1f(P.add.u.k, 1 / n); g.drawArrays(g.TRIANGLES, 0, 3); g.disable(g.BLEND)
    }
    const [, A, B] = sh, at = state(Math.max(0, t), go), F = P.last.u; g.useProgram(P.blur.p); g.bindVertexArray(null); g.uniform1i(P.blur.u.t, 7); g.viewport(0, 0, A.w, A.h)
    for (const k of [1.6, 0.8]) for (const [f, to, x, y] of [[A, B, k, 0], [B, A, 0, k]]) { g.bindFramebuffer(g.FRAMEBUFFER, to.f); use(T2, 7, f.t); g.uniform2f(P.blur.u.d, x / A.w, y / A.h); g.drawArrays(g.TRIANGLES, 0, 3) }
    g.bindFramebuffer(g.FRAMEBUFFER, null); g.viewport(0, 0, canvas.width, canvas.height); g.clear(g.COLOR_BUFFER_BIT); g.useProgram(P.last.p); use(T2, 6, sum); use(T2, 7, A.t); g.uniform1i(P.last.u.tSum, 6); g.uniform2fv(P.last.u.uWay, way); g.uniform4fv(P.last.u.uRoll, roll); g.uniform1i(P.last.u.tShade, 7); g.uniform1f(P.last.u.uShade, (look.shade / Math.max(1, shades)) * (go > 0 ? 1 - smooth((go - HAND + 0.2) / 0.2) : 1))
    g.uniform1f(F.uDim, look.dim * smooth(t / 0.26) * (go > 0 ? 1 - smooth((go - HAND) / BACK) : 1)); g.uniform1f(F.uGo, go > 0 ? go : 0); g.uniform1f(F.uOut, go > HAND ? 1 - smooth((go - HAND) / BACK) : 1); g.uniform1f(F.uOpen, stands ? 1 : 0); g.uniform1f(F.uTall, tall); g.uniform2f(F.uSize, size.w, size.h)
    const mx = size.w * (0.5 + size.mid[0] / 2), my = size.h * (0.5 + size.mid[1] / 2); g.uniform3fv(F.uRoom, look.room); g.uniform4f(F.uBox, mx - hw, my - hh, mx + hw, my + hh); g.uniform1f(F.uCorner, radius / U); g.uniform1f(F.uBack, back && stands ? 1 : 0); g.uniform1i(F.tHome, 3); g.uniform4f(F.uFlip, JERK + 0.005, STEP, RUN, TURN); g.uniform3f(F.uGreen, 0.10, 0.94, 0.60); g.uniform3f(F.uLampAt, mx + at.lamp[0] * 0.7, my + at.lamp[1], at.glow)
    g.drawArrays(g.TRIANGLES, 0, 3)
  }
  /** What the rows' backs carry, as large as the window. real: it is a picture whose negative the film may show. */
  const home = (c, real = true) => { carried = real; use(T2, 3, homeT); g.pixelStorei(g.UNPACK_FLIP_Y_WEBGL, false); g.texSubImage2D(T2, 0, 0, 0, place.w, place.h, g.RGBA, g.UNSIGNED_BYTE, c) }
  const finish = () => { const p = new Uint8Array(4); g.readPixels(0, 0, 1, 1, g.RGBA, g.UNSIGNED_BYTE, p) }
  const clear = () => { g.bindFramebuffer(g.FRAMEBUFFER, null); g.clearColor(0, 0, 0, 0); g.clear(g.COLOR_BUFFER_BIT) }
  /** Everything that costs something the first time, unseen: the roll, the wait, the jerk, the turning rows with the negative, the window's picture, the last light. */
  function warm() {
    const was = carried, H = RUSH + REST; carried = true
    for (const [t, hand, back] of [[0.02], [RUSH * 0.7], [RUSH + 1], [H + 0.08, H], [H + 0.35, H], [H + HAND + 0.05, H, true], [H + HAND + 0.05, H]]) draw(t, hand, { most: 7, back })
    carried = was; finish(); clear()
  }
  return { g, draw, home, warm, clear, finish, look, state, bands, head, dispose: () => g.getExtension('WEBGL_lose_context')?.loseContext() }
}

// The film that winds the window. Every point of every turn is found on the card from the time alone, so any moment can be drawn.
const HEAD = `#version 300 es
precision highp float; precision highp int; precision highp sampler2DArray; precision highp sampler2DShadow;
uniform vec2 uHalf, uLens, uJit; uniform float uEye; uniform mat4 uLight; uniform vec3 uL;
`
const PROJECT = `
vec4 project(vec3 p){ p.xy += uLens * p.z; float e = uEye - p.z, n = uEye * 0.05, f = uEye * 6.0; return vec4(p.xy / uHalf * uEye + uJit * e, (f + n) / (f - n) * e - 2.0 * f * n / (f - n), e); }
`
const WHERE = { eye: 'gl_Position = project(P);', sun: 'gl_Position = uLight * vec4(P, 1.0);', wall: 'gl_Position = project(P - uL * ((P.z - uWall) / uL.z));' }

/** Where a turn runs: round the unseen block, front and back; loose between the block and the reel; pulled tight and turned over at the end. */
const PATH = `
uniform vec2 uWin, uEnter, uBend, uFlip; uniform float uCy, uW, uHead, uLag, uT, uAge, uGo, uTall, uTurn, uFirst, uGoAt, uTight, uBlock, uRound, uFront, uRow, uLift;
uniform vec4 uLie, uLoose, uJoin; uniform mat3 uG; uniform vec3 uRad, uIn; // uLie: height, slant, tip towards the eye, closed to a ring of its own
const float PI = 3.14159265;
float H_(){ return mix(uBlock, uWin.x, uTight); }
float R_(){ return max(6.0, mix(uRound, 17.0, uTight)); }
float turnAt(float x){ // how far a row has turned over at x: 0 film, 1 the home screen
  if (uGo <= uGoAt) return 0.0; float k = clamp((uGo - uGoAt - (x / uWin.x * 0.5 + 0.5) * uFlip.x) / uFlip.y, 0.0, 1.0); return k * k * (3.0 - 2.0 * k) - 0.3 * sin(k * PI * 2.0) * k * (1.0 - k); }
float slope(float s){ float f = 0.5 + 0.5 * s / (2.0 * H_() + PI * R_()); return uLoose.x + (1.0 - smoothstep(0.0, 0.34, f)) * uBend.x + smoothstep(0.66, 1.0, f) * uBend.y; }
vec3 across(float s, float L){ float f = turnAt(-s) * PI, free = 1.0 - clamp(uTight, 0.0, 1.0);
  vec3 a = normalize(vec3(-uLie.y * free, cos(f), sin(f) - uLie.z * 0.7 * free)); return normalize(mix(uG * a, normalize(vec3(slope(s) * cos(s / (2.0 * H_() + PI * R_()) * PI), 1.0, uLoose.z)), L)); }
vec3 centre(float s, out float L){
  float H = H_(), R = R_(), S = 2.0 * H + PI * R, t = abs(s), g = sign(s), a, z, f = 0.5 + 0.5 * s / S, u = uTurn + f, free = 1.0 - uTight;
  if (t < H) { a = s; z = 0.0; } else if (t < H + PI * R) { float b = (t - H) / R; a = g * (H + R * sin(b)); z = -R + R * cos(b); } else { a = g * (H - (t - H - PI * R)); z = -2.0 * R; }
  z += mix(uFront, uRow, uTight);
  float js = 1.0 - smoothstep(0.0, 0.34, f), je = smoothstep(0.66, 1.0, f), q = uLie.x + free * (uLie.y * -a + uLie.z * z + (js * uJoin.x + je * uJoin.y) * (1.0 - uLie.w));
  if (z > -R * 0.5 + mix(uFront, uRow, uTight)) z += uLift * free * pow(max(0.0, cos(a / (H + R) * PI * 0.5)), 1.5);
  if (uAge > 0.0) z += 16.0 * exp(-uAge * 20.0) * cos(uAge * 48.0) * free;
  vec3 p = uG * vec3(-a, q, z);
  // Loose: a wide turn round everything, past the person's eyes in front and away behind.
  float th = s / S * PI, al = uRad.x * sin(th); vec3 l = vec3(-al, uLie.x * 0.55 + uLoose.y - slope(s) * al + js * uJoin.z + je * uJoin.w, uRad.z + uRad.y * cos(th) * uLoose.w);
  L = 1.0 - smoothstep(0.0, 1.0, (uHead - u) / uLag);
  if (uFirst > 0.5) { float e = clamp((uEnter.y - u) / (uEnter.y - uEnter.x), 0.0, 1.0), b = max(0.0, uEnter.x - u); e *= e; l += e * uIn + b * vec3(1900.0, 2300.0, 500.0); L = max(L, step(u, uEnter.y) * (1.0 - smoothstep(0.0, 1.0, (uHead - uEnter.y) / 0.42 - (uEnter.y - u) * 0.35))); }
  return mix(p, l, L); }
vec3 full(float s, float v, float w, out float L){ vec3 c = centre(s, L); return c + across(s, L) * v * w; }
`
const HOLE = `float holeAt(vec2 s){ float side = min(s.y, 1.0 - s.y); vec2 q = abs(vec2((fract(s.x / 0.4) - 0.5) * 0.4, side - 0.088)) - vec2(0.066, 0.026); return 0.022 - (length(max(q, 0.0)) + min(max(q.x, q.y), 0.0)); }
`
export const BAND_V = (to) => `${HEAD}${PROJECT}${PATH}
layout(location=0) in vec2 aS; uniform float uWall; out vec3 vP, vN; out vec4 vS; out vec2 vH; out float vFl;
void main(){ float H = H_(), R = R_(), k = abs(aS.x), s = k < 0.56 ? k / 0.56 * H : k < 0.8 ? H + (k - 0.56) / 0.24 * PI * R : H + PI * R + (k - 0.8) / 0.2 * H; s *= sign(aS.x);
  float v = aS.y, L, L2; vFl = clamp(turnAt(-s), 0.0, 1.0); float w = mix(uW, uTall, max(smoothstep(0.35, 0.95, vFl), 0.8 * clamp(uTight, 0.0, 1.0)));
  vec3 p = full(s, v, w, L), t = full(s + 2.0, v, w, L2) - full(s - 2.0, v, w, L2), a = across(s, L), n = normalize(cross(a, t));
  float curl = 0.09 * (1.0 - vFl); p += n * curl * (0.25 - v * v) * uW; n = normalize(n + a * v * curl * 2.0);
  vec3 P = p + vec3(0.0, uCy, 0.0); vP = P; vN = n; vS = vec4(s / uW, v + 0.5, s / H, uTurn + 0.5 + 0.5 * s / (2.0 * H + PI * R)); vH = vec2((H - s) / (2.0 * H), (uWin.y - (uLie.x - v * uTall)) / (2.0 * uWin.y));
  ${WHERE[to]} }`
const THERE = `uniform float uHead, uFeed, uGo; uniform vec2 uCutAt;
bool there(vec4 s){ return s.w <= uHead && (uCutAt.x > 5.0 || (s.z < 1.0 + uCutAt.x && s.z > -1.0 - uCutAt.y)); }
`
const LIT = `uniform sampler2DShadow tShadow; uniform float uSoft, uSpin, uLamp; uniform int uTaps;
float shadow(vec3 p){ vec4 q = uLight * vec4(p, 1.0); vec3 c = q.xyz * 0.5 + 0.5; if (any(lessThan(c, vec3(0.0))) || any(greaterThan(c, vec3(1.0)))) return 1.0;
  float s = 0.0, m = float(uTaps); for (int i = 0; i < uTaps; i++) { float k = float(i), r = sqrt((k + 0.5) / m) * uSoft, a = k * 2.399963 + uSpin; s += texture(tShadow, vec3(c.xy + r * vec2(cos(a), sin(a)), c.z - 0.0022)); } return s / m; }
vec3 tone(vec3 c){ float x = min(c.r, min(c.g, c.b)), o = x < 0.08 ? x - 6.25 * x * x : 0.04; c -= o; float pk = max(c.r, max(c.g, c.b)); if (pk < 0.76) return c; float d = 0.24, np = 1.0 - d * d / (pk + d - 0.76); c *= np / pk; float g = 1.0 - 1.0 / (0.15 * (pk - np) + 1.0); return mix(c, vec3(np), g); }
vec3 lin(vec3 c){ return pow(c, vec3(2.2)); }
uniform vec3 uKey, uSky, uFloor, uBase;
// The room the film mirrors: a long lamp above, and an upright one that slides by.
vec4 room(vec3 N, vec3 V, float sh){ vec3 R = reflect(-V, N); vec3 r = mix(uFloor, uSky, smoothstep(-0.5, 0.9, R.y));
  float lamp = 0.8 * smoothstep(0.14, 0.0, abs(R.y - 0.42)) * smoothstep(0.95, 0.3, abs(R.x + 0.15)) + smoothstep(0.13, 0.0, abs(R.x - uLamp + R.y * 0.35)) * smoothstep(0.9, 0.2, abs(R.y));
  float fr = 0.035 + 0.75 * pow(1.0 - max(0.0, dot(N, V)), 5.0); return vec4(r * fr * 2.0 + lamp * uKey * (0.07 + fr * 2.0) * mix(0.25, 1.0, sh), fr); }
`
const CELL = `uniform sampler2DArray tPics; uniform vec4 uShot; uniform float uSmear, uGlow; uniform vec3 uTone, uGreen, uMint; uniform vec2 uWave;
const vec2 K = vec2(1.53, 0.655); const float LONG = 1.6;
// What the film carries at s: plain colour, every other cell a little deeper, and here and there one picture. Smeared as far as it runs meanwhile.
vec4 cellAt(vec2 s, vec2 dx, vec2 dy){ float n = floor(s.x / LONG); vec2 g = vec2((s.x - n * LONG - 0.035) / K.x, (s.y - 0.5) / K.y + 0.5);
  vec2 q = (abs(g - 0.5) - 0.5) * K + 0.045; float b = length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - 0.045, bw = max(length(vec2(dx.y, dy.y)), 1e-4) * 0.9, in_ = 1.0 - smoothstep(-bw, bw, b);
  if (uSmear > 0.004) in_ = (1.0 - smoothstep(-bw, bw, q.y - 0.045)) * mix(clamp(0.5 - (q.x - 0.045) / max(uSmear, bw), 0.0, 1.0), K.x / LONG, smoothstep(0.8, 1.6, uSmear));
  vec3 c = uTone * (mod(n, 2.0) < 0.5 ? 1.0 : 0.87);
  if (uShot.x >= 0.0 && mod(n - uShot.z, uShot.y) < 0.5) { vec2 ex = -dx / K, ey = -dy / K; ex.x = sign(ex.x + 1e-6) * max(abs(ex.x), uSmear * 0.65); c = lin(textureGrad(tPics, vec3(clamp(vec2(1.0 - g.x, 1.0 - g.y), 0.004, 0.996), uShot.x), ex, ey).rgb) * 1.15; }
  return vec4(c, in_); }
// Matt film: soft light from above, a satin sheen, and one broad wave of mint light that runs over all of it.
vec3 satin(vec3 c, vec3 P, vec3 N, vec3 V, float sh){ float li = max(0.0, dot(N, uL)), half_ = pow(max(0.0, dot(N, normalize(uL + V))), 14.0), w = (P.x + P.y * 0.42 - uWave.x) / 210.0; w = exp(-w * w) * uWave.y * mix(0.45, 1.0, sh) * (0.35 + 0.65 * max(0.0, N.z));
  c = c * mix(vec3(0.62, 1.0, 0.80), vec3(1.0), sh) * (0.27 + 0.10 * N.y + li * mix(0.22, 0.86, sh)) + half_ * 0.09 * sh * (c + 0.04); return c + uMint * w * (c * 1.7 + 0.24); }
vec3 soft(vec3 c){ float pk = max(c.r, max(c.g, c.b)); if (pk < 0.84) return c; float np = 1.0 - 0.0256 / (pk - 0.68); return mix(c * np / pk, vec3(np), 1.0 - 1.0 / (0.10 * (pk - np) + 1.0)); }
`
export const BAND_F = `${HEAD}${HOLE}${THERE}${LIT}${CELL}
in vec3 vP, vN; in vec4 vS; in vec2 vH; in float vFl; out vec4 o; uniform sampler2D tHome; uniform float uGoAt, uDeep; uniform vec2 uWin;
void main(){ if (!there(vS)) discard; vec2 s = vec2(vS.x - uFeed, vS.y), dx = dFdx(vS.xy), dy = dFdy(vS.xy);
  vec3 N = normalize(vN), V = normalize(vec3(0.0, 0.0, uEye) - vP); float back = 0.0; if (dot(N, V) < 0.0) { N = -N; back = 1.0; }
  bool home = back > 0.5 && uGo > uGoAt && abs(vS.z) <= 1.0;
  float hw = length(vec2(dx.y, dy.y)) * 0.9, h = holeAt(s), a = 1.0 - smoothstep(-hw, hw, h);
  if (uSmear > 0.006) { float e = abs(min(vS.y, 1.0 - vS.y) - 0.088) - 0.048, x = abs(fract(s.x / 0.4) - 0.5) * 0.4 - 0.084; a = 1.0 - (1.0 - smoothstep(-hw - 0.006, hw + 0.006, e)) * mix(clamp(0.5 - x / uSmear, 0.0, 1.0), 0.42, smoothstep(0.2, 0.4, uSmear)); }
  if (home) a = mix(a, 1.0, smoothstep(0.55, 0.8, vFl)); if (a < 0.01) discard;
  float li = max(0.0, dot(N, uL)), sh = shadow(vP + N * 2.5); vec4 rm = room(N, V, sh); vec3 c;
  if (home) { vec3 im = lin(texture(tHome, vH).rgb); float k = smoothstep(0.80, 0.985, vFl); c = tone(im * (0.45 + li * sh) + rm.rgb * 1.5); c = mix(c, im, k);
    vec2 e = abs(vH - 0.5) * 2.0 * uWin - uWin + 8.0; a *= 1.0 - smoothstep(-0.5, 0.5, length(max(e, 0.0)) - 8.0) * step(0.0, max(e.x, e.y)); o = vec4(c * a, a); return; }
  vec4 pc = cellAt(s, dx, dy); float deep = mix(1.0, smoothstep(-460.0, -10.0, vP.z) * 0.80 + 0.20, uDeep);
  o = vec4(soft(satin(mix(uBase, pc.rgb, pc.a) * mix(1.0, 0.62, back), vP, N, V, sh) * deep) * a, a); }`
export const BAND_D = `${HEAD}${HOLE}${THERE} in vec4 vS; in float vFl; out vec4 o; void main(){ if (!there(vS) || (vFl < 0.6 && holeAt(vec2(vS.x - uFeed, vS.y)) > 0.0)) discard; o = vec4(1.0); }`

/** The roll of film on its core: no spokes, no flanges, only wound film. */
export const REEL_V = (to) => `${HEAD}${PROJECT}
layout(location=0) in vec4 aA; layout(location=1) in vec3 aB; uniform vec3 uC, uAx, uX; uniform vec4 uRe; uniform float uWall; out vec3 vP, vN; out vec4 vQ;
void main(){ vec3 Y = cross(uAx, uX), r = cos(aA.x) * uX + sin(aA.x) * Y; float rad = aB.x > 1.5 ? uRe.y * 0.55 : mix(uRe.y, uRe.x, aA.y);
  if (aB.x > 0.5 && aB.x < 1.5) rad = mix(uRe.y * 0.55, uRe.y, aA.y); vec3 P = uC + r * rad + uAx * aA.z * uRe.z; vP = P; vN = r * aB.y + uAx * aB.z; vQ = vec4(aA.x, rad, aA.z, aB.x); ${WHERE[to]} }`
export const REEL_F = `${HEAD}${HOLE}${LIT}${CELL} in vec3 vP, vN; in vec4 vQ; out vec4 o; uniform vec4 uRe; uniform vec3 uCream;
void main(){ vec3 N = normalize(vN), V = normalize(vec3(0.0, 0.0, uEye) - vP); if (dot(N, V) < 0.0) N = -N; float sh = shadow(vP + N * 3.0); vec3 c;
  if (vQ.w < -0.5) { float s = (vQ.x + uRe.w) * uRe.x / uRe.z; vec2 q = vec2(s, vQ.z + 0.5), dx = vec2(dFdx(vQ.x) * uRe.x / uRe.z, dFdx(vQ.z)), dy = vec2(dFdy(vQ.x) * uRe.x / uRe.z, dFdy(vQ.z)); vec4 pc = cellAt(q, dx, dy); c = mix(mix(uBase, uTone * 0.3, smoothstep(-0.004, 0.004, holeAt(q))), pc.rgb, pc.a); }
  else if (vQ.w < 0.5) { float k = vQ.y / 5.0, w = clamp(fwidth(k) * 1.5, 0.0, 1.0); c = mix(uBase * 1.5, uTone * 0.42, mix(smoothstep(0.3, 0.5, abs(fract(k) - 0.5)), 0.3, w)); }
  else c = uCream;
  o = vec4(soft(satin(c, vP, N, V, sh)), 1.0); }`
export const REEL_D = `${HEAD} out vec4 o; void main(){ o = vec4(1.0); }`

export const FULL_V = `#version 300 es
out vec2 v; void main(){ vec2 p = vec2(gl_VertexID % 2 * 4 - 1, gl_VertexID / 2 * 4 - 1); v = p * 0.5 + 0.5; gl_Position = vec4(p, 0.0, 1.0); }`
export const ADD_F = `#version 300 es
precision highp float; in vec2 v; out vec4 o; uniform sampler2D t; uniform float k; void main(){ o = texture(t, v) * k; }`
export const BLUR_F = `#version 300 es
precision highp float; in vec2 v; out vec4 o; uniform sampler2D t; uniform vec2 d; void main(){ float s = 0.0, k = 0.0; for (int i = -9; i <= 9; i++) { float w = exp(-float(i * i) / 30.0); s += w * texture(t, v + d * float(i)).r; k += w; } o = vec4(s / k); }`
/** Everything over the desktop: the soft shadow on it, then the film. The roll flies so fast that the moments put together stand apart; they are drawn into each other along its way (uWay, at uRoll). */
export const LAST_F = `#version 300 es
precision highp float; in vec2 v; out vec4 o; uniform sampler2D tSum, tShade; uniform float uShade; uniform vec2 uWay; uniform vec4 uRoll; void main(){ vec4 c = texture(tSum, v); vec2 q = (v - uRoll.xy) * vec2(uRoll.w, 1.0); float m = 1.0 - smoothstep(uRoll.z, uRoll.z * 1.5, length(q));
  if (m > 0.0 && dot(uWay, uWay) > 0.0) { vec4 s = vec4(0.0); for (int i = 0; i < 12; i++) s += texture(tSum, v + uWay * m * ((float(i) + 0.5) / 12.0 - 0.5)); c = s / 12.0; }
  float a = clamp(c.a, 0.0, 1.0), s = min(texture(tShade, v).r, 1.0) * uShade * (1.0 - a); vec3 l = a > 0.0 ? pow(max(c.rgb / max(c.a, 1e-4), 0.0), vec3(1.0 / 2.2)) : vec3(0.0); o = vec4(l * a, a + s); }`

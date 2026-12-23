// What the wall, the film and the letters of the home screen are drawn with (WebGL2, home/stage/film.ts).
export const PIC = 0.68, PITCH = 0.2, GAP = 0.075
const HEAD = `#version 300 es
precision highp float; precision highp sampler2DArray; precision highp sampler2DShadow;
uniform vec2 uHalf; uniform float uEye; uniform mat4 uLight; uniform vec3 uL;
`
const PROJECT = `vec4 project(vec3 p){ float e = uEye - p.z, n = uEye * 0.05, f = uEye * 6.0; return vec4(p.xy / uHalf * uEye, (f + n) / (f - n) * e - 2.0 * f * n / (f - n), e); }
`
const LIT = `uniform sampler2DShadow tShadow; uniform float uSoft;
float shadow(vec3 p){ vec4 q = uLight * vec4(p, 1.0); vec3 c = q.xyz * 0.5 + 0.5; if (any(lessThan(c, vec3(0.0))) || any(greaterThan(c, vec3(1.0)))) return 1.0;
  float s = 0.0; for (int i = 0; i < 28; i++) { float k = float(i), r = sqrt((k + 0.5) / 28.0) * uSoft, a = k * 2.399963; s += texture(tShadow, vec3(c.xy + r * vec2(cos(a), sin(a)), c.z - 0.0035)); } return s / 28.0; }
vec3 tone(vec3 c){ float x = min(c.r, min(c.g, c.b)), o = x < 0.08 ? x - 6.25 * x * x : 0.04; c -= o; float pk = max(c.r, max(c.g, c.b)); if (pk < 0.76) return c; float d = 0.24, np = 1.0 - d * d / (pk + d - 0.76); c *= np / pk; float g = 1.0 - 1.0 / (0.15 * (pk - np) + 1.0); return mix(c, vec3(np), g); }
vec3 show(vec3 c){ c = max(c, 0.0); return mix(12.92 * c, 1.055 * pow(c, vec3(1.0 / 2.4)) - 0.055, step(0.0031308, c)); }
`
const HOLE = `float holeAt(vec2 s){ float side = min(s.y, 1.0 - s.y); vec2 q = abs(vec2((fract(s.x / 0.2) - 0.5) * 0.2, side - 0.083)) - vec2(0.042, 0.027); return 0.016 - (length(max(q, 0.0)) + min(max(q.x, q.y), 0.0)); }
`
const CLEAR = `uniform sampler2D tCells; uniform int uCount; uniform float uPeriod;
bool clearAt(vec2 s){ if (abs(s.y - 0.5) > ${PIC / 2}) return false; float x = mod(s.x, uPeriod); for (int i = 0; i < uCount; i++) { vec4 c = texelFetch(tCells, ivec2(i, 0), 0); if (x >= c.x && x < c.x + c.y) return c.z < -2.5; } return false; }
`
export const FILM_V = `${HEAD}${PROJECT}
layout(location=0) in vec3 aP; layout(location=1) in vec3 aN; layout(location=2) in vec2 aS; out vec3 vP; out vec3 vN; out vec2 vS;
void main(){ vP = aP; vN = aN; vS = aS; gl_Position = project(aP); }`
export const FILM_F = `${HEAD}${LIT}${HOLE}
in vec3 vP; in vec3 vN; in vec2 vS; out vec4 o;
uniform sampler2DArray tPics; uniform sampler2D tCells, tPrint; uniform float uFaint, uFeed, uPeriod, uGlow, uHover, uGloss; uniform int uCount; uniform vec3 uBlank, uKey, uSky, uFloor, uBase;
vec3 lin(vec3 c){ return pow(c, vec3(2.2)); }
void main(){
  float qu = clamp(length(vN) - 1.02, 0.0, 1.0);
  vec2 s = vec2(vS.x + uFeed, vS.y); float h = holeAt(s), hw = fwidth(vS.y) * 0.9 + qu * 0.022;
  float a = (1.0 - smoothstep(-hw, hw, h)); if (qu > 0.0) { float side = min(vS.y, 1.0 - vS.y); a *= mix(1.0, 1.0 - smoothstep(0.09, 0.135, side), smoothstep(0.0, 0.25, qu)) * mix(1.0, uFaint * smoothstep(0.0, 0.05, side), qu); }
  if (a < 0.01) discard;
  float x = mod(s.x, uPeriod); vec2 dx = vec2(dFdx(vS.x), dFdx(vS.y)), dy = vec2(dFdy(vS.x), dFdy(vS.y));
  vec3 pic = vec3(0.0); float in_ = 0.0, cell = -1.0;
  for (int i = 0; i < uCount; i++) {
    vec4 c = texelFetch(tCells, ivec2(i, 0), 0); if (x < c.x || x >= c.x + c.y + ${GAP}) continue;
    vec4 d = texelFetch(tCells, ivec2(i, 1), 0); cell = d.z;
    vec2 k = vec2(c.y, ${PIC}), g = vec2((x - c.x) / k.x, (s.y - 0.5) / k.y + 0.5);
    float cr = 0.03; vec2 q = (abs(g - 0.5) - 0.5) * k + cr; float b = length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - cr, bw = max(fwidth(vS.y), 1e-4) * 0.9;
    in_ = 1.0 - smoothstep(-bw, bw, b);
    vec2 t = clamp(vec2(g.x, 1.0 - g.y), 0.002, 0.998), ex = vec2(dx.x, -dx.y) / k, ey = vec2(dy.x, -dy.y) / k;
    if (d.w > 0.5) { t = 1.0 - t; ex = -ex; ey = -ey; }
    vec3 im = c.z < 0.0 ? uBlank : textureGrad(tPics, vec3(t, c.z), ex, ey).rgb;
    if (c.z < -2.5) { a *= 1.0 - in_; if (a < 0.01) discard; }
    im = lin(im);
    pic = im; break; }
  vec3 N = normalize(vN), V = normalize(vec3(0.0, 0.0, uEye) - vP); float back = 1.0; if (dot(N, V) < 0.0) { N = -N; back = 0.0; }
  float li = max(0.0, dot(N, uL)), sh = shadow(vP + N * 2.0);
  vec3 R = reflect(-V, N); // the room: two long lamps over a floor
  vec3 room = mix(uFloor, uSky, smoothstep(-0.5, 0.9, R.y));
  float lamp = smoothstep(0.12, 0.0, abs(R.y - 0.60)) * smoothstep(0.95, 0.3, abs(R.x + 0.15)) + 0.55 * smoothstep(0.06, 0.0, abs(R.x - 0.70)) * smoothstep(0.8, 0.1, abs(R.y));
  float fr = 0.035 + 0.75 * pow(1.0 - max(0.0, dot(N, V)), 5.0);
  float pr = texture(tPrint, vec2(s.x / 6.0, (0.989 - vS.y) / 0.034)).r * step(0.955, vS.y) * step(vS.y, 0.989) * back;
  vec3 base = uBase + vec3(0.85, 0.42, 0.06) * pr * 0.5;
  vec3 c = mix(base * (0.35 + li * sh * 2.2), pic * (uGlow + (1.0 - uGlow) * li * mix(0.35, 1.0, sh)), in_);
  c += (room * fr * 2.0 + lamp * uKey * (0.035 + fr * 2.0) * mix(0.3, 1.0, sh)) * uGloss * mix(1.0, 0.55, in_);
  if (uHover >= 0.0 && abs(cell - uHover) < 0.5) c += (1.0 - in_) * vec3(0.10) + in_ * pic * 0.22;
  c *= 1.0 - 0.8 * qu;
  o = vec4(show(tone(c)) * a, a); }`
export const DEPTH_FILM_V = `${HEAD} layout(location=0) in vec3 aP; layout(location=2) in vec2 aS; out vec2 vS; void main(){ vS = aS; gl_Position = uLight * vec4(aP, 1.0); }`
export const DEPTH_FILM_F = `${HEAD}${HOLE}${CLEAR} in vec2 vS; uniform float uFeed; void main(){ if (clearAt(vec2(vS.x + uFeed, vS.y)) || holeAt(vec2(vS.x + uFeed, vS.y)) > 0.0) discard; }`
// Letters: every one is a stack of slices cut from a map of distances.
export const WORD_V = `${HEAD}${PROJECT}
layout(location=0) in vec2 aC; layout(location=1) in vec4 aBox; layout(location=2) in vec4 aUv; layout(location=3) in vec4 aQ; layout(location=4) in float aO;
uniform int uSlices; uniform float uDeep; uniform vec3 uAt; uniform int uDepthPass; out vec2 vUv; out float vZ; out vec3 vP; out mat3 vM; out float vOn;
void main(){ float z = float(gl_InstanceID % uSlices) / float(uSlices - 1); vec3 p = vec3(aC * aBox.zw, (z - 0.5) * uDeep);
  float a = aQ.x, b = aQ.y, c = aQ.z; mat3 X = mat3(1,0,0, 0,cos(a),sin(a), 0,-sin(a),cos(a)), Y = mat3(cos(b),0,-sin(b), 0,1,0, sin(b),0,cos(b)), Z = mat3(cos(c),sin(c),0, -sin(c),cos(c),0, 0,0,1);
  vM = Y * X * Z; p = vM * p; p += vec3(aBox.xy, aQ.w - 0.5 * uDeep) + uAt; vOn = aO; vP = p; vZ = z; vUv = mix(aUv.xy, aUv.zw, vec2(aC.x + 0.5, 0.5 - aC.y));
  gl_Position = uDepthPass == 1 ? uLight * vec4(p, 1.0) : project(p); }`
export const WORD_F = `${HEAD}${LIT} in vec2 vUv; in float vZ; in vec3 vP; in mat3 vM; in float vOn; out vec4 o; uniform sampler2D tMap; uniform float uFat, uAlpha; uniform vec3 uFace, uKey, uAmb, uLow, uSide; uniform vec2 uTex;
float at(vec2 u){ return texture(tMap, u).r; }
void main(){ float d = at(vUv) - 0.5 + uFat, w = max(fwidth(d), 1e-4), a = clamp(0.5 + d / w, 0.0, 1.0) * uAlpha; if (a < 0.02 || vOn < 0.01) discard;
  vec2 g = vec2(at(vUv + vec2(uTex.x, 0)) - at(vUv - vec2(uTex.x, 0)), at(vUv - vec2(0, uTex.y)) - at(vUv + vec2(0, uTex.y))), n2 = -g / max(length(g), 1e-4);
  bool face = vZ > 0.999; float rim = face ? smoothstep(0.035, 0.0, d) : 1.0; vec3 N = normalize(vM * normalize(vec3(n2 * (face ? rim * 0.55 : 1.0), face ? 1.0 : 0.02)));
  vec3 V = normalize(vec3(0.0, 0.0, uEye) - vP), H = normalize(uL + V); float li = max(0.0, dot(N, uL)), sh = shadow(vP + N * 3.0);
  float fall = clamp(0.80 + dot(vP.xy / uHalf, vec2(0.10, 0.55)), 0.35, 1.25); vec3 c = uFace * (mix(uLow, uAmb, 0.5 + 0.5 * N.y) + uKey * li * sh * fall) * (face ? vec3(1.0) : uSide * mix(0.38, 0.70, vZ)) + uKey * pow(max(0.0, dot(N, H)), 60.0) * 0.08 * sh;
  o = vec4(show(tone(c)) * a, a); }`
export const WORD_DF = `${HEAD} in vec2 vUv; in float vOn; uniform sampler2D tMap; uniform float uFat; void main(){ if (texture(tMap, vUv).r - 0.5 + uFat < 0.0 || vOn < 0.5) discard; }`
// The soft shadow on what is behind: everything laid flat on it along the light, small, then blurred.
export const FLAT_V = `${HEAD}${PROJECT} layout(location=0) in vec3 aP; layout(location=1) in vec3 aN; layout(location=2) in vec2 aS; out vec2 vS; out float vZ; uniform float uWall; void main(){ vS = aS; vZ = clamp(length(aN) - 1.02, 0.0, 1.0); gl_Position = project(aP - uL * ((aP.z - uWall) / uL.z)); }`
export const FLAT_F = `${HEAD}${HOLE}${CLEAR} in vec2 vS; in float vZ; out vec4 o; uniform float uQuiet, uFeed; void main(){ if (clearAt(vec2(vS.x + uFeed, vS.y)) || holeAt(vec2(vS.x + uFeed, vS.y)) > 0.0) discard; o = vec4(uQuiet > 0.0 ? 1.0 - 0.75 * vZ : 1.0); }`
export const FLATW_V = WORD_V.replace('gl_Position = uDepthPass == 1 ? uLight * vec4(p, 1.0) : project(p);', 'p -= uL * ((p.z - uWall) / uL.z); gl_Position = project(p);').replace('uniform int uSlices;', 'uniform int uSlices; uniform float uWall;')
export const FLATW_F = `${HEAD} in vec2 vUv; in float vOn; out vec4 o; uniform sampler2D tMap; uniform float uFat; void main(){ if (texture(tMap, vUv).r - 0.5 + uFat < 0.0 || vOn < 0.5) discard; o = vec4(1.0); }`
export const FULL_V = `#version 300 es
out vec2 v; void main(){ vec2 p = vec2(gl_VertexID % 2 * 4 - 1, gl_VertexID / 2 * 4 - 1); v = p * 0.5 + 0.5; gl_Position = vec4(p, 0.0, 1.0); }`
export const BLUR_F = `#version 300 es
precision highp float; in vec2 v; out vec4 o; uniform sampler2D t; uniform vec2 d; void main(){ float s = 0.0, k = 0.0; for (int i = -9; i <= 9; i++) { float w = exp(-float(i * i) / 30.0); s += w * texture(t, v + d * float(i)).r; k += w; } o = vec4(s / k); }`

// The wall: chroma green, and the project's picture keyed onto it from where it was called (the site's own ragged edge).
export const GROUND_F = `#version 300 es
precision highp float; in vec2 v; out vec4 o; uniform sampler2D tShade, tNow, tWas; uniform float uAsp, uGo, uShadow, uFoot, uWords; uniform vec2 uFrom; uniform vec4 uNow, uWas; uniform vec4 uFitNow, uFitWas; uniform vec3 uGreen;
float h(vec2 p){ return fract(sin(dot(p, vec2(41.3, 289.1))) * 43758.5453); }
float n(vec2 p){ vec2 i = floor(p), f = fract(p); f = f*f*(3.0-2.0*f); return mix(mix(h(i), h(i+vec2(1,0)), f.x), mix(h(i+vec2(0,1)), h(i+vec2(1,1)), f.x), f.y); }
// how: there or green, how bright, how soft
vec3 pic(sampler2D t, vec4 how, vec4 fit){ if (how.x < 0.5) return uGreen; vec2 u = (v - 0.5) * fit.xy + fit.zw; u.y = 1.0 - u.y; vec3 c = vec3(0.0);
  if (how.z < 0.0005) c = texture(t, u).rgb; else { float s = 0.0; for (int i = 0; i < 24; i++) { float r = sqrt((float(i) + 0.5) / 24.0), a = float(i) * 2.399963; c += textureLod(t, u + r * how.z * vec2(cos(a) * fit.x / uAsp, sin(a) * fit.y), 2.0).rgb; s += 1.0; } c /= s; }
  c *= mix(how.y, how.w, smoothstep(0.42, 0.95, v.y)); return c * (1.0 - uFoot * smoothstep(0.50, 0.12, v.y)) * (1.0 - 0.5 * smoothstep(0.86, 1.0, v.y)); }
void main(){ vec3 c = pic(tNow, uNow, uFitNow);
  if (uGo < 1.0) { vec2 q = (v - uFrom) * vec2(uAsp, 1.0), w = v * vec2(uAsp, 1.0); float e = length(q) + 0.16 * (n(w * 7.0) - 0.5) + 0.05 * (n(w * 40.0) - 0.5), r = uGo * (length(vec2(uAsp, 1.0)) + 0.35);
    c = mix(pic(tWas, uWas, uFitWas), c, smoothstep(r, r - 0.012, e)) + vec3(0.75, 1.0, 0.85) * smoothstep(0.03, 0.0, abs(e - r + 0.01)) * step(0.001, uGo) * 0.85 * mix(0.14, 1.0, smoothstep(uWords - 0.02, uWords + 0.10, v.y)) * mix(1.0, 0.14, smoothstep(0.90, 0.95, v.y)); }
  c *= 1.0 - texture(tShade, v).r * uShadow; o = vec4(c, 1.0); }`

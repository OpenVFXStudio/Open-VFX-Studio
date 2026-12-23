// @ts-nocheck From our website's first screen (lib/film/worlds.ts, checked and tested there with three's types, which OVS does not carry).
// The places in the film and behind the name, drawn by the graphics card, in code: no picture is loaded. Each is a
// function of where on the frame (v: y -0.5..0.5, x to the sides), the time, and p: how much of what was said has
// happened (0: before, 1: after). They answer in display colour (sRGB). #define LITE before this text draws them with
// fewer octaves and steps, for phones.
export const WORLDS = /* glsl */ `
#define TAU 6.2831853
#ifdef LITE
#define OCT 3
#else
#define OCT 5
#endif
float TALL = 0.0; // set to 1 before world() on upright screens: what matters comes into the middle
vec3 SHIFT = vec3(0.0, 0.0, 1.0); // the moon and the planet: how far from their place on the film, and how large (lib/film/skies.ts)
float PX = 0.002; // how much of v one pixel is: every hard edge is softened by it
float h1(float n){ return fract(sin(n * 127.1) * 43758.5453); }
float h2(vec2 p){ p = fract(p * vec2(123.34, 456.21)); p += dot(p, p + 45.32); return fract(p.x * p.y); }
float vn(vec2 p){ vec2 i = floor(p), f = p - i; f = f * f * (3.0 - 2.0 * f);
  return mix(mix(h2(i), h2(i + vec2(1, 0)), f.x), mix(h2(i + vec2(0, 1)), h2(i + vec2(1, 1)), f.x), f.y); }
float fbm(vec2 p){ float s = 0.0, a = 0.5; for (int i = 0; i < OCT; i++) { s += a * vn(p); p = mat2(1.6, 1.2, -1.2, 1.6) * p + 3.17; a *= 0.5; } return s; }
float fbm3(vec2 p){ return 0.54 * vn(p) + 0.28 * vn(mat2(1.6, 1.2, -1.2, 1.6) * p + 3.17) + 0.14 * vn(mat2(1.12, 3.84, -3.84, 1.12) * p + 9.31); }
// smoothstep that may run downwards, an edge one pixel soft (inside where x < 0), and boxes.
float ss(float a, float b, float x){ x = clamp((x - a) / (b - a), 0.0, 1.0); return x * x * (3.0 - 2.0 * x); }
float inside(float x, float w){ return clamp(0.5 - x / w, 0.0, 1.0); }
float box(vec2 q, vec2 b){ q = abs(q) - b; return max(q.x, q.y); }
float seg(vec2 q, vec2 a, vec2 b){ q -= a; b -= a; return length(q - b * clamp(dot(q, b) / dot(b, b), 0.0, 1.0)); }
mat2 rot(float a){ float c = cos(a), s = sin(a); return mat2(c, s, -s, c); }
// Stars: many faint, few bright, never smaller than a pixel (then only fainter).
vec3 stars(vec2 v, float dens, float t){ vec2 g = v * dens, c = floor(g); float r = h2(c + 0.5); if (r < 0.90) return vec3(0.0);
  float b = (r - 0.90) * 10.0, w = (0.035 + 0.10 * b * b * b * b) , e = max(w, 0.75 * PX * dens); vec2 o = g - c - 0.5 - 0.7 * (vec2(h2(c + 3.1), h2(c + 9.7)) - 0.5);
  return mix(vec3(1.0, 0.86, 0.72), vec3(0.75, 0.87, 1.0), h2(c + 5.3)) * (0.18 + 1.1 * b * b * b * b) * (w * w) / (e * e) * exp(-dot(o, o) / (e * e)) * (0.75 + 0.25 * sin(t * (1.0 + 3.0 * h2(c + 5.0)) + r * 900.0)); }

// ---------------------------------------------------------------- the sea: late golden sun -> red dusk -> moonlit night
const float SEA_HOR = -0.045;
vec3 seaBase(vec2 v, float dusk, float night, vec2 sun, vec2 moon){
  float y = clamp(v.y, 0.0, 0.6);
  vec3 day = mix(mix(mix(vec3(1.0, 0.70, 0.36), vec3(1.0, 0.83, 0.60), ss(0.0, 0.13, y)), vec3(0.72, 0.80, 0.79), ss(0.08, 0.27, y)), vec3(0.13, 0.36, 0.63), ss(0.16, 0.56, y));
  vec3 red = mix(mix(vec3(1.0, 0.44, 0.17), vec3(0.74, 0.19, 0.24), ss(0.0, 0.17, y)), vec3(0.13, 0.07, 0.24), ss(0.09, 0.50, y));
  vec3 nig = mix(mix(vec3(0.115, 0.235, 0.36), vec3(0.040, 0.095, 0.20), ss(0.0, 0.18, y)), vec3(0.008, 0.016, 0.052), ss(0.08, 0.52, y));
  vec3 c = mix(mix(day, red, dusk), nig, night); float ds = length((v - sun) * vec2(0.8, 1.0)), dm = length(v - moon);
  c = mix(c, mix(vec3(1.0, 0.87, 0.60), vec3(1.0, 0.50, 0.17), dusk), (0.62 * exp(-ds * 4.4) + 0.30 * exp(-ds * 15.0)) * (1.0 - night)); c = mix(c, mix(vec3(1.0, 0.98, 0.86), vec3(1.0, 0.74, 0.36), dusk), 0.95 * exp(-max(0.0, ds - 0.03) * 26.0) * (1.0 - night) * (1.0 - 0.35 * dusk));
  return c + vec3(0.34, 0.52, 0.86) * (0.26 * exp(-dm * 4.6) + 0.30 * exp(-max(0.0, dm - 0.09 * SHIFT.z) * 21.0)) * night;
}
// The face of the full moon, from a rough map of its seas (x, y, size) and its rayed craters.
float moonSeas(vec2 q){ vec2 w = q + 0.17 * (vec2(fbm(q * 3.1 + 1.7), fbm(q * 3.1 + 7.9)) - 0.48), o; float s = 0.0;
  #define SEA(x, y, r, e) o = (w - vec2(x, y)) * vec2(1.0, e) / (r); s += exp(-1.1 * dot(o, o) * dot(o, o))
  SEA(-0.27, 0.47, 0.31, 1.05); SEA(0.27, 0.42, 0.20, 1.0); SEA(0.42, 0.14, 0.24, 1.15); SEA(0.74, 0.26, 0.105, 0.75); SEA(0.64, -0.08, 0.15, 0.75); SEA(0.47, -0.27, 0.10, 0.9);
  SEA(-0.63, 0.18, 0.25, 0.62); SEA(-0.42, 0.02, 0.24, 1.1); SEA(-0.58, -0.38, 0.12, 0.9); SEA(-0.20, -0.32, 0.22, 1.1); SEA(0.02, 0.07, 0.15, 1.5); SEA(-0.05, 0.80, 0.42, 5.2);
  return s; }
float moonRock(vec2 q){ return fbm(q * 9.0 + 2.37) + 0.35 * vn(q * 5.1 + 8.8); }
vec3 moonFace(vec2 q){
  float r2 = dot(q, q), n = moonRock(q), s = ss(0.10, 1.15, moonSeas(q) + 0.95 * (n - 0.62)) * (0.60 + 0.6 * n);
  float c = 0.90 + 0.30 * (n - 0.62) * (1.0 - 0.6 * s) - 0.36 * s;
  vec2 ty = q - vec2(-0.13, -0.66); float a = atan(ty.y, ty.x), l = length(ty); c += (0.13 * ss(0.40, 1.0, vn(vec2(a * 4.0 + 2.0 * n, 3.3 + 1.5 * l)) + 0.5 * (n - 0.6)) * ss(1.0, 0.0, l) + 0.12 * ss(0.16, 0.02, l)) * (1.0 - 0.5 * s) - 0.10 * ss(0.035, 0.02, l);
  c += 0.7 * n * (0.26 * ss(0.17, 0.0, length(q - vec2(-0.31, 0.15))) + 0.20 * ss(0.12, 0.0, length(q - vec2(-0.60, 0.12))) + 0.22 * ss(0.06, 0.01, length(q - vec2(-0.68, 0.37))));
  #ifndef LITE
  c += 0.55 * (moonRock(q - vec2(0.022, 0.012)) - n) * (0.25 + 0.75 * ss(0.4, -0.7, q.x)) * (1.0 - 0.5 * s); // the ground stands up where the light is low
  #endif
  float z = sqrt(max(0.0, 1.0 - r2)), li = ss(-0.30, 0.55, dot(vec3(q, z), vec3(0.42, 0.20, 0.88)));
  return mix(vec3(0.93, 0.95, 1.0), vec3(1.0, 0.975, 0.91), c) * c * (0.12 + 0.93 * li);
}
// Clouds as a broken sheet seen from under it: q is where on the sheet, the light goes through them from the disc.
vec2 seaSheet(vec2 v, float t){ float z = 1.0 / (max(v.y, 0.0) + 0.17); return vec2(v.x * z * 1.7 + t * 0.012 + 0.6, z * 2.5 + 0.21); }
float seaCloud(vec2 q){ float w = vn(q * 0.55 + 4.1), d = fbm(q + vec2(0.9, 0.4) * w), e = 1.0 - abs(2.0 * vn(q * 6.3 + 2.0 * w) - 1.0); return d + 0.13 * (e - 0.5) + 0.34 * (w - 0.5); }
float seaCloudLow(vec2 q){ float w = vn(q * 0.55 + 4.1); return fbm3(q + vec2(0.9, 0.4) * w) + 0.34 * (w - 0.5); }
vec3 seaSky(vec2 v, float t, float dusk, float night, vec2 sun, vec2 moon){
  vec3 c = seaBase(v, dusk, night, sun, moon); float ds = length(v - sun), dm = length(v - moon);
  if (night > 0.0 && dm > 0.09) {
    float band = dot(v - vec2(-0.12, 0.30), vec2(0.62, -0.785)), along = dot(v, vec2(0.785, 0.62)); float mw = exp(-band * band * 38.0), hz = ss(0.02, 0.24, v.y);
    float dust = fbm(vec2(along * 5.0, band * 9.0) + 3.3); float core = exp(-pow(band + 0.05 * (dust - 0.5), 2.0) * 260.0);
    c += night * hz * (mw * vec3(0.115, 0.125, 0.20) * (0.35 + 1.3 * dust) + vec3(0.20, 0.15, 0.17) * core * ss(0.35, 0.75, dust)) * (1.0 - 0.75 * exp(-pow(band - 0.035 + 0.09 * (dust - 0.5), 2.0) * 900.0)) * ss(0.12, 0.45, dm);
    c += night * hz * ss(0.10, 0.30, dm) * (stars(v, 42.0, t) + (0.55 + 0.9 * mw) * stars(v + 5.0, 90.0, t));
  }
  float sr = 0.052; c = mix(c, mix(vec3(1.0, 0.98, 0.88), mix(vec3(1.0, 0.42, 0.14), vec3(1.0, 0.80, 0.42), ss(-0.05, 0.05, v.y - sun.y)), dusk), inside(ds - sr, 1.5 * PX) * (1.0 - night));
  float MR = 0.098 * SHIFT.z; if (dm < MR * 1.03 && night > 0.0) c = mix(c, moonFace((v - moon) / MR), inside(dm - MR, 1.6 * PX) * night);
  vec2 li = mix(sun, moon, step(0.5, night)); vec2 to = li - v; float dl = length(to); to /= dl + 0.02;
  float d = seaCloud(seaSheet(v, t)) - 0.03 * night; float cover = ss(0.49, 0.60, d) * ss(0.0, 0.035, v.y) * (1.0 - night * ss(0.26, 0.10, dm));
  if (cover > 0.0) {
    float st = 0.010 + 0.035 * v.y, d1 = seaCloudLow(seaSheet(v + to * st, t));
    #ifdef LITE
    float d2 = d1;
    #else
    float d2 = seaCloudLow(seaSheet(v + to * st * 3.0, t));
    #endif
    float thick = max(0.0, d - 0.49), tr = 0.62 * exp(-3.6 * max(0.0, d1 - 0.42)) * exp(-2.6 * max(0.0, d2 - 0.44)) * clamp(1.0 + 6.5 * (d - d1), 0.15, 1.9), edge = exp(-thick * 15.0), near = exp(-dl * 3.2), wide = 0.50 + 0.50 * exp(-dl * 1.2);
    vec3 shade = mix(mix(mix(vec3(0.70, 0.47, 0.42), vec3(0.47, 0.50, 0.62), ss(0.03, 0.36, v.y)), mix(vec3(0.46, 0.11, 0.17), vec3(0.17, 0.07, 0.19), ss(0.03, 0.4, v.y)), dusk), vec3(0.022, 0.042, 0.092), night);
    vec3 sunl = mix(mix(mix(vec3(1.0, 0.76, 0.46), vec3(1.0, 0.90, 0.78), ss(0.05, 0.4, v.y)), mix(vec3(1.0, 0.47, 0.16), vec3(1.0, 0.33, 0.27), ss(0.05, 0.4, v.y)), dusk), vec3(0.34, 0.45, 0.66), night);
    vec3 cc = mix(shade, sunl, clamp(tr * wide * mix(1.35, 0.85, night), 0.0, 1.0)); cc = mix(cc, mix(mix(vec3(1.0, 0.95, 0.80), vec3(1.0, 0.76, 0.38), dusk), vec3(0.72, 0.80, 0.94), night), clamp(edge * near * 1.7, 0.0, 1.0));
    c = mix(c, cc, cover * mix(0.94, 0.84, night) * (1.0 - 0.72 * night * ss(MR * 1.25, MR * 0.9, dm)) * ss(0.02, 0.09, mix(ds, 1.0, night) - 0.012));
  }
  return c;
}
// Waves: sharp crests that carry the smaller ones along. Gives (height 0..1, slope x, slope z); far waves smaller than
// a pixel (foot) go flat and into rough, how much of the slope was lost that way.
const float SEA_A = 0.30;
vec3 swell(vec2 p, float t, int n, vec2 foot, out float rough){
  float a = 1.0, f = 0.92, w = 0.0; vec3 s = vec3(0.0); rough = 0.0;
  for (int i = 0; i < 22; i++) { if (i >= n) break; float k = float(i), an = 0.35 + (0.55 + 0.045 * k) * sin(k * 2.399 + 0.6); vec2 d = vec2(sin(an), cos(an));
    float x = dot(d, p) * f + t * (0.75 * sqrt(f) + 0.02 * k) + k * 1.7, e = exp(sin(x) - 1.0), g = e * cos(x), keep = ss(1.7, 0.4, f * mix(foot.x, foot.y, abs(d.y)));
    s += keep * a * vec3(e, d * g * f); rough += (1.0 - keep) * a * a * f * f * 0.18; w += a; p -= d * g * a * 0.30; f *= 1.235; a *= 0.80; }
  rough /= w * w; return s / w; }
// One boat, b in its own size (the water line at 0). Colour and how much of it covers.
vec4 seaBoat(vec2 b, float w, float dusk, float night, float lamp){
  if (box(b - vec2(0.05, 1.1), vec2(1.35, 1.55)) > 0.0) return vec4(0.0);
  vec3 c = vec3(0.0); float al = 0.0, m; vec2 lp = b - vec2(-0.60, 0.66); float glow = lamp * exp(-dot(lp, lp) * 1.5);
  vec3 amb = mix(mix(vec3(0.72, 0.62, 0.58), vec3(0.40, 0.17, 0.20), dusk), vec3(0.060, 0.095, 0.17), night), key = mix(mix(vec3(1.0, 0.86, 0.62), vec3(1.0, 0.45, 0.22), dusk), vec3(0.27, 0.37, 0.56), night), warm = vec3(1.0, 0.56, 0.20) * glow;
  // sails, full of wind: the light comes through them
  float h = (b.y - 0.52) / 1.80, k = clamp(1.0 - h, 0.0, 1.0); float back = -0.98 * pow(k, 0.78) - 0.05 * sin(3.1416 * clamp(h, 0.0, 1.0)); float u = clamp(b.x / min(back, -0.02), 0.0, 1.0);
  m = inside(max(max(b.x - 0.02, back - b.x), max(-h * 1.80 - 0.05 * sin(u * 3.1416), h - 1.0)), w); float seam = ss(0.018 + w, 0.0, abs(fract(h * 5.0 + 0.25 * u) - 0.5) * 0.36);
  vec3 cl = (amb * 0.72 + key * (0.18 + 0.44 * ss(1.0, 0.0, u) + 0.12 * k) - 0.05 * seam) * vec3(1.0, 0.97, 0.92) + warm * 0.62; c = mix(c, cl, m); al = max(al, m);
  float st = (b.y - 0.34) / 1.82; float luff = mix(1.10, 0.10, st), foot = 0.16 + 0.10 * sin(3.1416 * clamp(st, 0.0, 1.0)); m = inside(max(max(b.x - luff, foot - b.x), max(0.34 + 0.12 * (1.1 - b.x) - b.y, st - 1.0)), w); float ju = clamp((b.x - foot) / max(luff - foot, 0.02), 0.0, 1.0);
  cl = (amb * 0.66 + key * (0.26 + 0.50 * ju)) * vec3(1.0, 0.97, 0.93) + warm * 0.22; c = mix(c, cl, m); al = max(al, m);
  vec3 dark = amb * 0.30 + key * 0.04; m = inside(seg(b, vec2(0.07, 0.2), vec2(0.07, 2.44)) - 0.020, w); c = mix(c, dark + key * 0.22, m); al = max(al, m);
  m = max(inside(seg(b, vec2(0.07, 0.49), vec2(-0.98, 0.52)) - 0.022, w), 0.7 * inside(seg(b, vec2(0.07, 2.42), vec2(1.13, 0.32)) - 0.004, max(w, 0.012))); m = max(m, 0.7 * inside(seg(b, vec2(0.07, 2.42), vec2(-1.02, 0.30)) - 0.004, max(w, 0.012))); c = mix(c, dark, m); al = max(al, m);
  float fl = (0.07 - b.x) / 0.34; m = inside(max(max(-fl, fl - 1.0) * 0.34, abs(b.y - 2.39 - 0.03 * sin(fl * 5.0)) - 0.055 * (1.0 - 0.5 * fl)), w); c = mix(c, mix(vec3(0.80, 0.14, 0.10), vec3(0.24, 0.09, 0.12), night), m); al = max(al, m);
  // cabin with its windows, then the hull with its white side and red foot
  m = inside(max(max(abs(b.x - 0.10) - 0.36 - 0.12 * (0.42 - b.y), 0.1 - b.y), b.y - 0.40 + 0.05 * b.x), w); cl = (amb * 0.75 + key * 0.24) * vec3(0.86, 0.62, 0.42) + warm * 0.35; cl = mix(cl, mix(vec3(0.14, 0.12, 0.13), vec3(1.0, 0.68, 0.30), lamp), inside(box(vec2(abs(b.x - 0.10) - 0.17, b.y - 0.315), vec2(0.105, 0.028)) - 0.012, w)); c = mix(c, cl, m); al = max(al, m);
  float deck = 0.205 + 0.035 * b.x + 0.075 * b.x * b.x; m = inside(max(max(b.y - deck, -0.30 - b.y), max(b.x - 0.93 - 0.72 * b.y, -b.x - 0.92 - 0.16 * b.y)), w);
  cl = (amb * 0.80 + key * (0.10 + 0.30 * ss(-0.9, 1.0, b.x) + 0.10 * ss(0.0, 0.2, b.y))) + warm * 0.16; cl = mix(cl, cl * vec3(0.92, 0.26, 0.20), inside(b.y - 0.045, w)); cl = mix(cl, cl * vec3(0.52, 0.30, 0.18), inside(deck - 0.032 - b.y, w)); c = mix(c, cl, m); al = max(al, m);
  // someone at the helm, and the lamp beside them
  m = inside(min(seg(b, vec2(-0.40, 0.24), vec2(-0.38, 0.40)) - 0.055, length(b - vec2(-0.37, 0.52)) - 0.048), w); c = mix(c, amb * vec3(0.30, 0.26, 0.30) + warm * 0.75 * ss(-0.37, -0.45, b.x), m); al = max(al, m);
  m = inside(seg(b, vec2(-0.66, 0.2), vec2(-0.66, 0.74)) - 0.010, max(w, 0.02)); c = mix(c, dark, m); al = max(al, m);
  m = inside(length(lp) - 0.050, w); c = mix(c, mix(vec3(0.55, 0.50, 0.42), vec3(1.0, 0.93, 0.70), lamp), m); al = max(al, m);
  return vec4(c, al);
}
vec3 sea(vec2 v, float t, float p){
  float dusk = ss(0.0, 0.40, p) * ss(1.0, 0.50, p), night = ss(0.46, 0.98, p), lamp = ss(0.22, 0.6, p); vec3 c, foam = mix(mix(vec3(0.62, 0.53, 0.40), vec3(0.48, 0.16, 0.14), dusk), vec3(0.028, 0.055, 0.095), night); vec2 n2 = vec2(0.0);
  vec2 u = vec2(v.x, v.y - SEA_HOR), sun = vec2(0.60 + SHIFT.x, 0.120 - 0.275 * ss(0.0, 0.92, p)), moon = vec2(0.60, 0.315) + SHIFT.xy - vec2(0.0, 0.46 + SHIFT.y) * ss(1.0, 0.45, p);
  if (u.y > 0.0) c = seaSky(u, t, dusk, night, sun, moon);
  else {
    vec3 rd = normalize(vec3(u, 0.95)); const float H = 1.25; float d = min((H - 0.5 * SEA_A) / max(1e-4, -rd.y), 400.0), rough, far = PX * 1.05;
    if (d < 34.0) { d = (H - SEA_A) / -rd.y; float lo = d, r0;
      #ifdef LITE
      for (int i = 0; i < 6; i++) { float g = H + rd.y * d - SEA_A * swell(rd.xz * d, t, 5, vec2(far * d), r0).x; d += g / max(0.16, -rd.y) * 0.62; }
      #else
      for (int i = 0; i < 9; i++) { float g = H + rd.y * d - SEA_A * swell(rd.xz * d, t, 7, vec2(far * d), r0).x; if (g < 0.002 * d) break; d += g / max(0.13, -rd.y) * 0.66; }
      #endif
    }
    vec2 q = rd.xz * d; vec2 foot = vec2(far * d, min(far * d * d / H, 4.0));
    #ifdef LITE
    vec3 s = swell(q, t, 13, foot, rough);
    #else
    vec3 s = swell(q, t, 22, foot, rough);
    #endif
    n2 = -SEA_A * s.yz; float var = 0.0011 + SEA_A * SEA_A * rough; vec3 n = normalize(vec3(n2.x, 1.0, n2.y));
    float F = 0.02 + 0.98 * pow(1.0 - max(0.02, dot(n, -rd)), 5.0) / (1.0 + 14.0 * var); vec3 r = reflect(rd, n); r.y = abs(r.y) + 0.9 * sqrt(var);
    vec3 sk = seaBase(vec2(r.x, r.y) / max(0.3, r.z) * 0.95, dusk, night, sun, moon);
    vec3 deep = mix(mix(vec3(0.020, 0.150, 0.190), vec3(0.085, 0.040, 0.105), dusk), vec3(0.004, 0.016, 0.040), night), thin = mix(mix(vec3(0.14, 0.50, 0.42), vec3(0.55, 0.15, 0.13), dusk), vec3(0.020, 0.105, 0.165), night);
    c = mix(deep + thin * s.x * s.x * (0.55 + 1.6 * max(0.0, -n2.y)), sk, F);
    // The light on the water: how far this little piece of it leans from throwing it at us.
    vec2 li = mix(sun, moon, step(0.5, night)); vec3 L = normalize(vec3(li.x, max(li.y, 0.012), 0.95)), h = normalize(L - rd); vec2 lean = -h.xz / h.y + n2; float on = max(ss(0.52, 0.34, p), ss(0.58, 0.95, p));
    float spark = vn(q * vec2(11.0, 6.0) / (1.0 + 0.10 * d) + t * vec2(0.8, 1.7)); spark *= spark * 0.8;
    float gl = exp(-dot(lean, lean * vec2(1.0, 0.45)) / (2.0 * var)) * min(1.0, 0.0065 / var) * (0.35 + 2.6 * spark), soft = exp(-dot(lean, lean * vec2(1.0, 0.30)) * 19.0) * (0.45 + 1.2 * spark);
    vec3 lc = mix(mix(vec3(1.0, 0.76, 0.42), vec3(1.0, 0.42, 0.18), dusk), vec3(0.74, 0.86, 1.0), night); float calm = mix(1.0, ss(-0.50, -0.26, v.y), night);
    c += lc * on * (1.8 * gl + (0.26 - 0.10 * night) * soft) * calm;
    // Foam where the crests break, in torn threads.
    if (d < 26.0) { float fo = ss(0.62, 0.90, s.x + 0.30 * (vn(q * 1.7 + 3.0) - 0.5)); if (fo > 0.0) { float th = fbm3(q * vec2(9.0, 17.0) + n2 * 5.0); c = mix(c, foam + lc * 0.34 * (1.0 - 0.45 * night), fo * ss(0.44, 0.62, th) * 0.85 * ss(26.0, 9.0, d)); } }
    c = mix(c, seaBase(vec2(v.x, 0.004), dusk, night, sun, moon), 0.75 * ss(-0.030, 0.0, u.y));
  }
  // The boat, the sea in front of its foot, and what the water gives back of it.
  const float S = 0.066; float ro = 0.035 * sin(t * 0.8) + 0.02 * sin(t * 1.33 + 1.0); vec2 at = vec2(0.115, -0.335 + 0.0035 * sin(t * 1.1)); vec2 b = (v - at) / S; float w = 1.3 * PX / S;
  if (abs(b.x) < 3.2) {
    float line = 0.022 * sin(b.x * 5.0 - t * 2.0) + 0.012 * sin(b.x * 13.0 + t * 3.1); bool under = b.y < line; float dy = max(0.0, line - b.y); vec2 m = vec2(b.x + n2.x * (1.5 + 3.0 * dy), dy * 1.25 + n2.y * 2.5 * dy);
    vec4 bo = seaBoat(rot(under ? -ro : ro) * (under ? m : b), under ? w * 3.0 : w, dusk, night, lamp); c = mix(c, bo.rgb * (under ? mix(0.72, 0.9, night) : 1.0), bo.a * (under ? 0.62 * ss(2.6, 0.0, dy) : 1.0));
    if (under) {
      float lx = m.x + 0.62; c += vec3(1.0, 0.50, 0.15) * lamp * (0.25 + 0.75 * night) * 1.15 * exp(-lx * lx * 26.0 / (1.0 + dy)) * exp(-dy * 0.75) * ss(-0.10, 0.10, n2.y + 0.02);
      c += foam * 0.55 * ss(0.05, 0.0, dy) * ss(1.1, 0.7, abs(b.x - 0.02)) * vn(vec2(b.x * 9.0 - t * 2.0, 1.0)); }
    vec2 lp = b - vec2(-0.60, 0.66); c += vec3(1.0, 0.52, 0.18) * lamp * (0.42 * exp(-length(lp) * 2.6) + 0.10 * exp(-length(lp) * 0.9)) * (0.35 + 0.65 * night);
  }
  return c;
}

// ---------------------------------------------------------------- the mountains: autumn afternoon -> heavy snow at blue hour
float ridge(vec2 p, int n){ float s = 0.0, a = 0.56, w = 1.0; for (int i = 0; i < 7; i++) { if (i >= n) break; float r = 1.0 - abs(2.0 * vn(p) - 1.0); r *= r; s += a * r * w; w = clamp(r * 1.7, 0.0, 1.0); p = mat2(1.64, 1.18, -1.18, 1.64) * p + 7.73; a *= 0.50; } return s; }
// How high the land is at x (sideways) and z (away). Two peaks at the sides, one far away between them.
float peaks(vec2 q, int n){
  vec2 a = (q - vec2(-7.6, 12.6)) / vec2(7.0, 5.4), b = (q - vec2(10.0, 15.0)) / vec2(6.4, 5.0), c = (q - vec2(2.6, 18.5)) / vec2(9.5, 5.5);
  float e = max(max(5.6 * max(0.0, 1.0 - length(a)), 5.4 * max(0.0, 1.0 - length(b))), max(6.0 * max(0.0, 1.0 - length(c)), 1.9 * ss(15.0, 22.0, q.y)));
  return e * 0.74 + (0.42 + 0.46 * e) * (ridge(q * 0.27 + 17.3, n) - 0.36); }
// One tree: q is in tree heights from its foot; big ones have more branches; leafy: a golden crown, not a fir. Answers
// how much it covers, where snow lies on it, and how lit it is.
vec3 fir(vec2 q, float r, float w, float big, float leafy){
  if (q.y < -0.02 || q.y > 1.0 || abs(q.x) > 0.34) return vec3(0.0);
  float r2 = fract(r * 17.3), side = q.x < 0.0 ? 0.0 : 5.0, n = (11.0 + 7.0 * r2) * big, ax = abs(q.x + 0.010 * sin(q.y * 9.0 + r * 40.0)), y = 1.0 - q.y;
  vec2 g = vec2(q.x * 30.0 * big, q.y * 38.0 * big) + r * 60.0; float tuft = vn(g), fine = vn(g * 2.7 + 5.0);
  if (leafy > 0.5) { float env = (0.15 + 0.05 * r2) * pow(clamp(y * 1.15, 0.0, 1.0), 0.62) * ss(1.0, 0.80, y) * (0.72 + 0.56 * vn(vec2(q.y * 11.0 + r * 30.0, side))); float in_ = (ax - env) / 0.05 + 1.5 * (tuft - 0.45) + 1.0 * (fine - 0.5);
    float cov = max(inside(in_ * 0.03, max(w, 0.012)), inside(ax - 0.007 - 0.004 * y, w)); return vec3(cov, ss(0.35, 0.75, tuft + 0.35 * (fine - 0.5)), clamp(0.18 + 0.75 * tuft + 0.35 * (fine - 0.5) - 1.6 * q.x, 0.05, 1.0)); }
  float env = (0.155 + 0.105 * fract(r * 7.7)) * pow(y, 0.80) * (0.80 + 0.4 * vn(vec2(y * 6.0 + r * 30.0, side)));
  float s = pow(y, 0.84) * n - ax * n * (big > 1.5 ? 0.30 : 0.50) + 1.5 * (vn(vec2(y * n * 0.55 + ax * (big > 1.5 ? 2.0 : 9.0), side + r * 50.0)) - 0.5), i = floor(s), u = s - i;
  float len = env * (0.50 + 0.55 * u) * (0.70 + 0.52 * h1(i + side + r * 91.0)) + 0.005;
  float cov = max(inside(ax - len - 0.05 / big * (0.6 * tuft + 0.6 * fine - 0.52), w), inside(ax - 0.007 - 0.005 * y, w));
  float snow = ss(0.86, 0.36, u + 0.8 * (tuft - 0.5)) * ss(0.05, 0.35, u + ax * 2.5); float lit = clamp(0.5 - 0.5 * q.x / max(env, 0.02), 0.0, 1.0);
  return vec3(cov, snow, clamp((0.25 + 0.55 * u + 0.45 * (fine - 0.4)) * (0.40 + 0.75 * lit) * (0.60 + 0.5 * ax / max(len, 0.01)), 0.0, 1.0)); }
float quad(vec2 p, vec2 a, vec2 b, vec2 c, vec2 d){ // turning clockwise
  vec2 e = b - a, f = c - b, g = d - c, h = a - d; p -= a; float s = dot(p, vec2(-e.y, e.x)) / length(e); p += a - b; s = max(s, dot(p, vec2(-f.y, f.x)) / length(f)); p += b - c; s = max(s, dot(p, vec2(-g.y, g.x)) / length(g)); p += c - d; return max(s, dot(p, vec2(-h.y, h.x)) / length(h)); }
float snowGround(float x, float k){ return -0.100 - 0.097 * k + (0.012 + 0.007 * k) * sin(x * (2.6 + 0.7 * k) + k * 2.4 + 0.6) + 0.010 * sin(x * 7.3 + k * 4.0) - 0.028 * k * k * ss(0.55, 0.0, abs(x - 0.14)) * 0.5; }
vec3 snow(vec2 v, float t, float p){
  float ev = ss(0.0, 0.95, p), white = ss(0.05, 0.85, p); vec2 sunAt = vec2(-0.80, 0.13);
  float y = v.y + 0.08, sd = length((v - sunAt) * vec2(0.75, 1.0));
  vec3 day = mix(mix(vec3(1.0, 0.80, 0.52), vec3(0.80, 0.84, 0.80), ss(0.02, 0.30, y)), vec3(0.20, 0.44, 0.70), ss(0.16, 0.62, y)); day = mix(day, vec3(1.0, 0.88, 0.62), 0.75 * exp(-sd * 3.0));
  vec3 blue = mix(mix(vec3(0.335, 0.420, 0.560), vec3(0.160, 0.225, 0.360), ss(0.0, 0.26, y)), vec3(0.030, 0.056, 0.135), ss(0.10, 0.50, y)); vec3 sky = mix(day, blue, ev), c = sky;
  float cl = fbm(vec2(v.x * 1.7 - t * 0.008, v.y * 5.5 + v.x * 0.6) + 2.3), low = fbm3(vec2(v.x * 1.1 + t * 0.02, v.y * 3.2) + 9.1);
  c = mix(c, vec3(1.0, 0.93, 0.83), ss(0.46, 0.80, cl) * 0.72 * (1.0 - ev)); c = mix(c, c * (0.62 + 0.80 * low), ev * ss(0.05, 0.3, y));
  vec3 L = normalize(vec3(-0.80, 0.42, -0.42)), haze = mix(vec3(0.94, 0.80, 0.66), vec3(0.250, 0.330, 0.470), ev); haze = mix(haze, vec3(1.0, 0.86, 0.60), 0.6 * exp(-sd * 2.6) * (1.0 - ev));
  // The mountains: the eye's ray walks over the land until it meets it.
  float gy = snowGround(v.x, 0.0);
  if (y < 0.46 && v.y > gy - 0.002) { y = max(y, 0.004);
    float z = 6.5, h = 0.0; bool hit = false;
    #ifdef LITE
    const int M = 36, MO = 3; const float MIN = 0.028;
    #else
    const int M = 43, MO = 4; const float MIN = 0.012;
    #endif
    int near = 0; for (int i = 0; i < M; i++) { h = y * z - peaks(vec2(v.x * z, z), MO); if (hit || h < 0.006 * z) { hit = true; near++; z += 0.42 * h; if (near > 3) break; } else { z += max(MIN * z, h * 0.60); if (z > 25.0) break; } }
    hit = hit || (z < 25.0 && y < 0.05); if (hit) { vec2 q = vec2(v.x * z, z); float e = 0.014 + 1.1 * PX * z;
      #ifdef LITE
      const int N = 4;
      #else
      const int N = 7;
      #endif
      float hs[4]; for (int i = 0; i < 4; i++) hs[i] = peaks(q + (i == 1 ? vec2(e, 0.0) : i == 2 ? vec2(0.0, e) : i == 3 ? L.xz * 0.9 : vec2(0.0)), i == 3 ? 3 : N); float h0 = hs[0]; vec3 n = normalize(vec3(h0 - hs[1], e, h0 - hs[2]));
      float li = clamp(dot(n, L) * 1.35 + 0.05, 0.0, 1.0); li *= ss(-0.35, 0.45, h0 - hs[3] + 0.55); float up = n.y, alt = h0;
      float woods = ss(1.75, 0.75, alt + 1.3 * (vn(q * 2.1) - 0.5)), speck = 0.6 * vn(vec2(q.x, q.y * 0.6) * 31.0) + 0.4 * vn(q * 5.0); float cap = ss(0.42, 0.62, up + 0.20 * (speck - 0.5) + 0.16 * (alt - 3.1 + 3.4 * white));
      vec3 rock = mix(mix(vec3(0.23, 0.24, 0.35), vec3(0.88, 0.66, 0.50), li) * (0.86 + 0.28 * vn(q * 9.0)), mix(vec3(0.085, 0.120, 0.205), vec3(0.24, 0.30, 0.42), li), ev);
      vec3 tree = mix(mix(vec3(0.15, 0.18, 0.20), mix(vec3(0.40, 0.42, 0.20), vec3(0.88, 0.48, 0.14), ss(0.35, 0.65, speck)), li), mix(vec3(0.075, 0.110, 0.175), vec3(0.19, 0.25, 0.35), li), ev);
      vec3 snowy = mix(mix(vec3(0.42, 0.51, 0.72), vec3(1.0, 0.93, 0.82), ss(0.05, 0.75, li)), mix(vec3(0.165, 0.230, 0.370), vec3(0.46, 0.55, 0.70), li), ev);
      vec3 m = mix(rock, snowy, cap); m = mix(m, mix(tree, snowy, 0.35 * white), woods * 0.92);
      m = mix(m, mix(vec3(0.42, 0.32, 0.20), vec3(0.14, 0.19, 0.29), ev), ss(0.016, 0.002, y)); c = mix(m, haze, clamp(1.0 - exp(-(z - 5.0) * mix(0.040, 0.105, ev)) + 0.30 * ss(0.10, -0.02, y), 0.0, 1.0)); } }
  // The land in front of them, and what grows on it, from far to near.
  for (int i = 0; i < 4; i++) { float k = float(i), g = snowGround(v.x, k), near = k / 3.0;
    if (v.y < g + PX) { float d = g - v.y, f = vn(vec2(v.x * 9.0, v.y * 34.0) + k * 3.0), bl = 1.0 / (0.25 + 1.6 * near), fine = 0.45 * vn(vec2(v.x * 170.0 + v.y * 60.0, v.y * 210.0) * bl) + 0.55 * vn(vec2(v.x * 430.0 - v.y * 90.0, v.y * 150.0) * bl);
      float sun = ss(0.38, 0.62, vn(vec2(v.x * 5.0 - v.y * 9.0, v.y * 46.0) + k * 7.0)); // long shadows lie across the meadow
      vec3 grass = mix(mix(vec3(0.33, 0.27, 0.17), vec3(0.17, 0.145, 0.085), near), mix(vec3(0.93, 0.66, 0.30), vec3(0.72, 0.46, 0.16), near), (0.20 + 0.80 * sun) * (0.35 + 0.9 * fine)); grass += vec3(0.30, 0.18, 0.06) * exp(-d * 70.0);
      vec3 sn = mix(vec3(0.195, 0.265, 0.410), vec3(0.37, 0.46, 0.62), clamp(0.25 + 0.65 * f + 0.8 * exp(-d * 45.0), 0.0, 1.0)); sn = mix(mix(vec3(0.60, 0.66, 0.80), vec3(1.0, 0.95, 0.88), f), sn, ss(0.3, 0.9, p)); sn *= 1.0 - 0.45 * near * ss(0.02, 0.20, d) - 0.22 * ev * ss(0.25, 0.75, abs(v.x - 0.1)) * ss(-0.1, -0.3, v.y);
      float on = ss(0.0, 0.35, white * 1.35 - f * 0.55 - 0.45 * fine * (1.0 - near * 0.4)); vec3 gc = mix(mix(grass, haze, 0.42 - 0.40 * near), mix(sn, haze, 0.40 - 0.38 * near), on); c = mix(c, gc, inside(v.y - g, PX * 1.5)); }
    float H = i == 0 ? 0.060 : i == 1 ? 0.105 : i == 2 ? 0.190 : 0.56, sc = (i == 0 ? 5.0 : 3.3) / H, top = v.y - g + 0.30 * H; if (i == 3) sc = 3.1; if (top < 0.0 || top > 1.65 * H) continue;
    float x = v.x * sc + k * 11.7, ix = floor(x); for (int j = 0; j < 3; j++) { float id = ix + (j == 0 ? -1.0 : j == 1 ? 1.0 : 0.0), r = h1(id + k * 31.0), r1 = h1(id * 1.7 + k * 5.0 + 2.0), at = (id + 0.5 + 0.6 * (r1 - 0.5) - k * 11.7) / sc;
      if (i == 2 && abs(at - 0.17 + 0.16 * TALL) < 0.27) continue; if (i == 3 && abs(at - 0.05) < 0.58) continue; if (r1 < 0.10) continue;
      float hh = H * (0.62 + 0.62 * r), foot = snowGround(at, k) - H * 0.26 * h1(id * 2.3 + k); vec2 q = (v - vec2(at, foot)) / hh; float gold = i == 3 ? 0.0 : step(0.60, h1(id * 3.1 + k + 7.0)); vec3 f = fir(q, r, 1.4 * PX / hh, i == 3 ? 1.9 : i == 2 ? 1.2 : 0.9, gold); if (f.x <= 0.0) continue; vec3 leaf = mix(mix(vec3(0.025, 0.060, 0.058), vec3(0.34, 0.40, 0.18), f.z * f.z), mix(vec3(0.33, 0.12, 0.04), mix(vec3(1.0, 0.68, 0.18), vec3(0.95, 0.38, 0.09), h1(id + 9.0)), f.z), gold);
      leaf = mix(leaf, mix(vec3(0.034, 0.054, 0.092), vec3(0.105, 0.142, 0.205), f.z), ev * (1.0 - 0.10 * gold)); vec3 sn = mix(vec3(0.60, 0.68, 0.86), vec3(1.0, 0.96, 0.90), f.z); sn = mix(sn, mix(vec3(0.20, 0.27, 0.41), vec3(0.58, 0.67, 0.83), f.z), ev) * (1.0 - 0.35 * step(2.5, k) * ev);
      vec3 tc = mix(leaf, sn, mix(f.y, 0.5 + 0.5 * f.y, 0.6 * gold) * ss(0.12, 0.8, white * 1.2 - 0.3 * r) * 0.94); c = mix(c, mix(tc, haze, (1.0 - near) * mix(0.34, 0.52, ev)), f.x); } }
  // The cabin: a gable to us, the long side to the right; its windows are lit.
  const float S = 0.098; vec2 b = (v - vec2(0.115 - 0.16 * TALL, -0.402)) / S; float w = 1.4 * PX / S; float dusk = mix(0.35, 1.0, ev);
  vec2 wl = b - vec2(-0.45, 0.35); vec3 warm = vec3(1.0, 0.58, 0.20);
  if (box(b - vec2(0.3, 0.9), vec2(1.9, 1.35)) < 0.0) {
    vec3 wood = mix(vec3(0.46, 0.25, 0.13), vec3(0.115, 0.085, 0.095), ev), roofc = mix(vec3(0.24, 0.19, 0.19), vec3(0.075, 0.080, 0.115), ev), snlit = mix(vec3(0.97, 0.96, 0.95), vec3(0.64, 0.73, 0.88), ev), snsh = mix(vec3(0.62, 0.70, 0.86), vec3(0.27, 0.35, 0.52), ev); float th = 0.13 * white; float m, a;
    float lg = fract(b.y * 7.0), lo = 0.62 + 0.5 * ss(0.0, 0.35, lg) * ss(1.0, 0.55, lg);
    float chim = box(b - vec2(0.80, 1.42), vec2(0.115, 0.34)); m = inside(chim, w); c = mix(c, mix(vec3(0.50, 0.42, 0.38), vec3(0.13, 0.14, 0.18), ev) * (0.75 + 0.4 * vn(b * vec2(13.0, 19.0))) * (b.x < 0.80 ? 1.15 : 0.75), m);
    m = inside(length(max(abs(b - vec2(0.80, 1.775)) - vec2(0.11, 0.012), 0.0)) - 0.045 * white, w) * step(0.01, white); c = mix(c, mix(snsh, snlit, 0.6), m);
    m = inside(quad(b, vec2(0.10, 0.66), vec2(1.55, 0.62), vec2(1.55, 0.02), vec2(0.10, -0.04)), w); c = mix(c, wood * lo * 0.62, m); // the long side
    for (int i = 0; i < 2; i++) { vec2 q = b - vec2(0.55 + 0.58 * float(i), 0.335); float o = box(q, vec2(0.150, 0.150)); c = mix(c, wood * 0.45, inside(o - 0.035, w)); vec3 gl = mix(vec3(1.0, 0.80, 0.42), vec3(1.0, 0.56, 0.20), ss(0.1, -0.2, q.y) * 0.7); c = mix(c, gl * dusk + (1.0 - dusk) * vec3(0.20, 0.15, 0.08), inside(o, w) * (1.0 - 0.85 * inside(min(abs(q.x), abs(q.y)) - 0.012, w))); }
    float ax = abs(b.x + 0.45); m = inside(max(max(ax - 0.60, -0.04 - b.y), b.y - 1.40 + 1.18 * ax), w); c = mix(c, wood * lo * (1.0 + 0.45 * exp(-ax * 2.0) * ev), m); // the gable
    vec2 q = b - vec2(-0.72, 0.42); float o = box(q, vec2(0.165, 0.165)); c = mix(c, wood * 0.45, inside(o - 0.035, w)); vec3 gl = mix(vec3(1.0, 0.84, 0.48), vec3(1.0, 0.58, 0.22), ss(0.1, -0.2, q.y) * 0.7); c = mix(c, gl * dusk + (1.0 - dusk) * vec3(0.20, 0.15, 0.08), inside(o, w) * (1.0 - 0.85 * inside(min(abs(q.x), abs(q.y)) - 0.012, w)));
    q = b - vec2(-0.22, 0.27); o = box(q, vec2(0.150, 0.31)); c = mix(c, wood * mix(0.42, 1.5, 0.35 * ev), inside(o, w)); c = mix(c, warm * dusk, inside(box(q - vec2(0.0, 0.12), vec2(0.07, 0.08)), w)); c = mix(c, gl * dusk, inside(length(b - vec2(-0.45, 0.90)) - 0.085, w) * (1.0 - 0.8 * inside(abs(b.x + 0.45) - 0.012, w)));
    // roof: the far slope seen along the side, the gable's two edges; snow lies on it as a thick soft blanket
    float wob = 0.03 * sin(b.x * 6.0) + 0.015 * sin(b.x * 17.0); float rf = quad(b, vec2(-0.45, 1.47), vec2(1.10, 1.36), vec2(1.72, 0.55), vec2(0.27, 0.58)); m = inside(rf, w); a = (b.y - 0.56) * 0.9; c = mix(c, roofc * (0.78 + 0.45 * fract(-b.y * 9.0) * (0.7 + 0.6 * h2(floor(vec2(b.x * 9.0 + b.y * 4.0, b.y * 9.0))))), m);
    float bl = quad(b - vec2(0.0, 0.5 * th), vec2(-0.45, 1.47 + th * 0.6), vec2(1.10, 1.36 + th * 0.6), vec2(1.74, 0.55 - 0.3 * th + wob * white), vec2(0.27, 0.58 - 0.3 * th + wob * white)); float sh = ss(0.55, 1.45, b.y + 0.12 * (vn(b * 5.0) - 0.5)); c = mix(c, mix(snsh, snlit, 0.25 + 0.75 * sh), inside(bl - 0.02 * white, w) * ss(0.25, 0.6, white - 0.25 * vn(b * 6.0)));
    float edge = abs(b.y - 1.47 + 1.20 * ax) * 0.64; float eave = inside(max(edge - 0.045, ax - 0.76), w); c = mix(c, wood * 0.5, eave); edge = abs(b.y - 1.47 - 0.075 - 0.4 * th + 1.20 * ax) * 0.64; c = mix(c, mix(snsh, snlit, b.x < -0.45 ? 0.95 : 0.55), inside(max(edge - 0.05 - 0.35 * th, ax - 0.79), w) * ss(0.2, 0.5, white));
    float drift = 0.10 * (vn(vec2(b.x * 7.0, 2.0)) - 0.2) + 0.07 * white; c = mix(c, mix(vec3(0.30, 0.21, 0.09) * (0.6 + 0.9 * vn(b * vec2(60.0, 9.0))), mix(snsh, snlit, 0.25 + 0.4 * vn(b * 6.0)), white), inside(b.y - drift, w * (2.0 + 6.0 * white)) * ss(-0.14, 0.0, b.y) * ss(-1.25, -1.0, b.x) * ss(1.78, 1.55, b.x)); }
  { float gr = ss(0.10, -0.10, b.y); vec2 e1 = vec2((b.x + 0.72 + 0.25 * b.y) / (0.26 - 0.55 * b.y), b.y), e2 = vec2((b.x - 0.84 + 0.1 * b.y) / (0.52 - 0.60 * b.y), b.y); float pool = exp(-e1.x * e1.x) * exp(1.9 * e1.y) + 0.8 * exp(-e2.x * e2.x * e2.x * e2.x) * exp(2.2 * e2.y); c = mix(c, vec3(1.0, 0.66, 0.30), min(0.85, pool * gr * (0.05 + 0.75 * ev) * (0.75 + 0.5 * vn(b * vec2(3.0, 9.0)))));
    c += warm * ev * (0.26 * exp(-length((wl + vec2(0.1, 0.0)) * vec2(0.8, 1.0)) * 1.3) + 0.16 * exp(-length((b - vec2(0.85, 0.3)) * vec2(0.8, 1.0)) * 1.5)); }
  // Smoke from the chimney, leaning with the wind.
  vec2 s = v - vec2(0.193 - 0.16 * TALL, -0.225); if (s.y > 0.0 && abs(s.x) < 0.5) { float bend = 0.55 * pow(s.y, 1.35) + 0.016 * sin(s.y * 26.0 - t * 0.9) * ss(0.0, 0.15, s.y), wd = 0.011 + 0.16 * s.y; float dn = exp(-pow((s.x - bend) / wd, 2.0)); if (dn > 0.01) { dn *= ss(0.22, 0.75, fbm(vec2((s.x - bend) * 16.0, s.y * 13.0 - t * 0.55) + 4.0)) * exp(-s.y * 4.2) * ss(0.0, 0.02, s.y); c = mix(c, mix(vec3(0.93, 0.90, 0.90), vec3(0.55, 0.60, 0.70), ev), min(1.0, 1.7 * dn)); } }
  // The snow in the air: far flakes small and many, near ones large, soft and few.
  if (p > 0.0) {
    c = mix(c, mix(haze, vec3(0.72, 0.76, 0.84), 1.0 - ev), 0.16 * ss(0.0, 1.0, p) * ss(-0.45, 0.05, v.y));
    float gust = 0.35 + 1.0 * vn(vec2(v.x * 2.2 + t * 0.10, v.y * 3.0 + v.x + t * 0.25));
    #ifdef LITE
    const int FL = 5;
    #else
    const int FL = 8;
    #endif
    for (int i = 0; i < FL; i++) { float k = float(i) * (7.0 / float(FL - 1)), sc = 58.0 * pow(0.70, k), sp = 0.050 + 0.030 * k; vec2 q = rot(0.10 * sin(k * 5.0)) * v; q = q * sc + vec2(-t * sp * 0.40 * sc + 0.5 * sin(t * 0.6 + k * 2.0 + v.y * 4.0), t * sp * sc) + k * 7.31; vec2 g = floor(q); float r = h2(g + 0.5); if (r > (0.72 - 0.055 * k) * (0.35 + 0.65 * p)) continue; r = fract(r * 37.0);
      vec2 o = q - g - 0.5 - 0.62 * (vec2(h2(g + 3.7), h2(g + 8.1)) - 0.5); o.x += 0.10 * sin(t * 1.3 + r * 40.0); float rad = (0.045 + 0.085 * r * r) * (1.0 + 0.05 * k), soft = max(rad, 0.8 * PX * sc); float d = length(o * vec2(1.0, 0.90)) / soft, al = (rad * rad) / (soft * soft);
      float a = k < 4.5 ? exp(-d * d * 1.4) * (0.95 - 0.06 * k) : ss(1.25, 0.55, d) * (0.95 - 0.105 * k); a *= gust; c = mix(c, mix(vec3(1.0), vec3(0.80, 0.87, 0.97), ev), a * al * p * mix(0.65, 1.0, ss(-0.5, -0.1, v.y)) * mix(1.0, 0.62, ss(-0.05, 0.25, v.y))); } }
  return c;
}

// ---------------------------------------------------------------- the desert: an empty sky -> a ringed planet in it
// The dunes, from near to far, each by hand: (where its top is, its foot, its height, how far its long back runs to the
// left) and (how far its steep front runs to the right, how its edge winds down to us, how much air is before it).
const int DUNES = 14;
const vec4 DUNE_A[14] = vec4[14](vec4(-0.60, -0.60, 0.235, 1.00), vec4(0.60, -0.62, 0.300, 0.85), vec4(0.10, -0.50, 0.140, 0.60), vec4(-0.27, -0.385, 0.175, 0.66), vec4(0.34, -0.325, 0.130, 0.52), vec4(0.86, -0.300, 0.150, 0.55), vec4(-0.80, -0.275, 0.130, 0.45),
  vec4(0.03, -0.232, 0.080, 0.42), vec4(0.56, -0.205, 0.075, 0.36), vec4(-0.42, -0.182, 0.066, 0.36), vec4(0.27, -0.158, 0.044, 0.30), vec4(-0.95, -0.150, 0.050, 0.34), vec4(0.86, -0.140, 0.040, 0.30), vec4(-0.12, -0.128, 0.026, 0.34));
const vec3 DUNE_B[14] = vec3[14](vec3(0.52, -0.16, 0.00), vec3(0.50, -0.22, 0.02), vec3(0.34, 0.10, 0.05), vec3(0.42, -0.13, 0.09), vec3(0.32, -0.10, 0.17), vec3(0.34, -0.10, 0.20), vec3(0.34, 0.06, 0.24),
  vec3(0.25, -0.05, 0.33), vec3(0.22, 0.04, 0.40), vec3(0.22, -0.05, 0.46), vec3(0.18, 0.02, 0.56), vec3(0.20, 0.03, 0.60), vec3(0.17, 0.02, 0.66), vec3(0.20, 0.02, 0.72));
float duneTop(float x, vec4 a, vec3 b){ float u = (x - a.x) / (x < a.x ? a.w : b.x), k = min(abs(u), 1.0); return a.y + a.z * (x < a.x ? mix(1.0 - k, ss(1.0, 0.0, k), 0.75) : mix(1.0 - k, (1.0 - k) * (1.0 - k), 0.55)) + 0.05 * a.z * sin(x * 3.0 / a.w + a.x * 9.0) * k; }
vec3 duneSand(vec2 v, vec4 a, vec3 b, float p){
  float s = (a.y + a.z - v.y) / a.z, big = a.z * 6.0, wind = vn(v * vec2(5.0, 11.0) / (0.3 + big) + a.x * 7.0);
  float edge = a.x + b.y * (0.55 * s + 0.62 * sin(s * 2.6) * s) * 0.9 + 0.010 * big * sin(s * 7.0 + a.x * 20.0) * s; // the knife edge winds down to us
  float side = v.x - edge, e1 = a.x + b.y * (0.55 + 0.62 * 0.5155) * 0.9, span = max(0.0, a.x + b.x - e1) * (1.0 - ss(0.75, 1.75, s));
  float shade = inside(-side, 1.3 * PX) * ss(span + 0.035 * big, span * 0.72, side) * ss(1.85, 1.15, s);
  // the lit back: brightest along the edge, ripples across it, finer than a hand
  float fr = 210.0 / (0.25 + big), ph = (side * 0.75 + (v.y - a.y) * 1.35) * fr + 3.2 * wind + 1.1 * vn(v * fr * 0.22), keep = ss(1.5, 0.35, fr * 1.6 * PX); float rp = sin(ph) + 0.35 * sin(ph * 2.0 + 0.8);
  float lit = 0.60 + 0.42 * exp(min(side, 0.0) * 5.0 / (0.3 + big)) - 0.16 * ss(0.3, 1.5, s) + 0.18 * (wind - 0.5); lit += 0.085 * rp * keep * (0.4 + 0.9 * wind);
  vec3 c = mix(vec3(0.63, 0.245, 0.150), vec3(1.0, 0.655, 0.345), clamp(lit, 0.0, 1.0)); c += vec3(0.16, 0.15, 0.13) * ss(0.92, 1.15, lit);
  vec3 d = mix(vec3(0.150, 0.058, 0.115), vec3(0.340, 0.135, 0.175), clamp(0.15 + 0.55 * s + 0.35 * (wind - 0.3) + 0.10 * rp * keep + 0.35 * ss(0.0, span + 0.02, side), 0.0, 1.0));
  vec2 pl = vec2(v.x - 0.16 - SHIFT.x, (v.y + 0.10) * 0.9); float glow = p * exp(-dot(pl, pl) * 5.5); d += vec3(0.33, 0.155, 0.140) * glow; c = mix(c, c * vec3(1.02, 0.94, 0.90) + vec3(0.07, 0.035, 0.045), glow);
  c = mix(c, d, shade); float g = h2(floor(v / max(PX, 0.0009)) + 0.5); c *= 1.0 + 0.07 * (g - 0.5); c += vec3(0.35, 0.27, 0.16) * ss(0.997, 1.0, g) * (1.0 - shade);
  return c + vec3(0.32, 0.20, 0.10) * exp(-abs(side) * 260.0 / (0.4 + big)) * (1.0 - shade) * ss(1.7, 0.2, s) * step(side, 0.0); }
// A walker in a long coat, seen from behind, m in body heights from the feet.
float walker(vec2 m, float t){ float sw = sin(t * 2.2) * 0.5, d = seg(m, vec2(0.01, 0.46), vec2(0.085 + 0.02 * sw, 0.02)) - 0.030; d = min(d, seg(m, vec2(-0.01, 0.46), vec2(-0.085 - 0.02 * sw, 0.03)) - 0.030);
  float y = clamp((m.y - 0.24) / 0.58, 0.0, 1.0); d = min(d, max(abs(m.x + 0.012 * sin(t * 2.0) * (1.0 - y)) - mix(0.125, 0.082, ss(0.0, 0.9, y)) + 0.055 * ss(0.86, 1.0, y), max(0.24 - 0.10 * m.x - m.y, m.y - 0.82))); // coat, shoulders
  d = min(d, length((m - vec2(0.008, 0.905)) * vec2(1.12, 0.95)) - 0.068); d = min(d, seg(m, vec2(0.085, 0.72), vec2(0.150, 0.50)) - 0.024); d = min(d, seg(m, vec2(0.165, 0.98), vec2(0.150, 0.0)) - 0.009); // head, arm, staff
  float sc = 0.80 + 0.035 * sin(m.x * 16.0 - t * 5.0) - 0.10 * m.x; return min(d, max(abs(m.y - sc) - 0.030 + 0.030 * m.x, max(0.02 - m.x, m.x - 0.40 - 0.03 * sin(t * 3.1)))); } // the scarf in the wind
// How thick the rings are at r planet radii: fine grooves, the wide gap, the thin one near the edge.
float rings(float r, float w){ if (r < 1.24 || r > 2.32) return 0.0; float fine = ss(0.045, 0.015, w); // w: how much of r one pixel takes in; finer grooves than that melt together
  float a = 0.62 + 0.42 * (vn(vec2(r * 21.0, 1.3)) - 0.5) * ss(0.09, 0.03, w) + 0.38 * (vn(vec2(r * 63.0, 4.1)) - 0.5) * ss(0.022, 0.007, w) + 0.26 * (vn(vec2(r * 150.0, 8.7)) - 0.5) * ss(0.009, 0.003, w);
  a *= mix(0.32, 1.0, ss(1.46, 1.56, r)) * mix(1.0, 0.72, ss(1.98, 2.02, r)); return clamp(a, 0.0, 1.0) * ss(1.24, 1.31, r) * ss(2.32, 2.28, r) * (1.0 - 0.95 * ss(0.045, 0.028, abs(r - 1.95))) * (1.0 - 0.8 * fine * ss(0.016, 0.006, abs(r - 2.20))); }
vec3 desertSky(float y, float x){ vec3 c = mix(vec3(1.0, 0.66, 0.38), vec3(0.93, 0.44, 0.33), ss(-0.02, 0.13, y)); c = mix(c, vec3(0.50, 0.24, 0.37), ss(0.08, 0.27, y)); c = mix(c, vec3(0.105, 0.115, 0.27), ss(0.19, 0.44, y)); c = mix(c, vec3(0.035, 0.050, 0.140), ss(0.38, 0.66, y));
  return c + vec3(0.42, 0.24, 0.08) * exp(-length(vec2(x + 0.98, y * 1.5)) * 2.7); }
vec3 desert(vec2 v, float t, float p){
  const float HOR = -0.075; float y = v.y - HOR; vec3 c = desertSky(y, v.x); vec3 lightC = vec3(1.0, 0.70, 0.42);
  // Thin high veils of dust, and the first stars.
  float veil = fbm3(vec2(v.x * 1.3 + v.y * 1.1 + t * 0.004, v.y * 11.0 - v.x * 1.6) + 4.4); c = mix(c, vec3(1.0, 0.58, 0.44), 0.42 * ss(0.42, 0.80, veil) * ss(0.02, 0.10, y) * ss(0.46, 0.14, y));
  c += (stars(v, 44.0, t) + 0.8 * stars(v + 3.0, 92.0, t)) * ss(0.16, 0.46, y) * 0.9;
  float R = 0.205 * SHIFT.z; vec2 o = vec2(0.16, 0.155) + SHIFT.xy - vec2(0.0, 0.66 * (1.0 - ss(0.0, 1.0, p))); vec2 q = (v - o) / R; float d = length(q), w = 1.5 * PX / R; const float CA = 0.93590, SA = 0.35227;
  if (p > 0.0 && y > -0.03 && abs(q.x) < 3.2) {
    vec3 L = normalize(vec3(-0.78, 0.36, 0.52)), N = vec3(0.0, 0.9720, 0.2350); vec2 e = vec2(CA * q.x + SA * q.y, CA * q.y - SA * q.x); L = vec3(CA * L.x + SA * L.y, CA * L.y - SA * L.x, L.z); // the planet's own upright
    float lift = mix(1.0, 0.35, ss(0.10, -0.04, y));  // low in the sky it goes pale in the haze
    c += vec3(0.95, 0.55, 0.36) * 0.16 * exp(-max(0.0, d - 1.0) * 1.7) * lift * (0.4 + 0.6 * ss(0.9, -0.9, dot(q, vec2(0.90, -0.42))));
    float z = -e.y * N.y / N.z, r = length(vec3(e, z)); vec3 P = vec3(e, z); float dens = rings(r, 0.67 * w * length(vec2(e.x, 4.3 * z)) / max(r, 0.1));
    float al = dot(P, L), sh = al < 0.0 ? ss(0.96, 1.03, length(P - al * L)) : 1.0; // the ball's shadow on them
    vec3 rc = mix(vec3(0.70, 0.52, 0.44), vec3(1.0, 0.88, 0.70), vn(vec2(r * 11.0, 4.0)) * 0.75 + 0.35 * dens) * (0.035 + 1.02 * sh); float ring = dens * 0.96 * mix(0.45, 1.0, lift);
    if (z < 0.0) c = mix(c, rc, ring * (d < 1.0 ? inside(1.0 - d, w) : 1.0));
    if (d < 1.0 + w) { vec3 n = vec3(e, sqrt(max(0.0, 1.0 - d * d))); float li = dot(n, L), lat = n.y, lon = atan(n.x, n.z) + t * 0.012; vec2 m = vec2(lon * 2.2, lat * 7.0);
      #ifdef LITE
      float sw = fbm3(m * vec2(1.0, 1.7));
      #else
      float sw = fbm(m * vec2(1.0, 1.7) + 0.55 * vec2(fbm3(m * 2.3 + 1.0), fbm3(m * 2.3 + 6.0)));
      #endif
      vec2 g = vec2(lon + 0.56, lat - 0.335) / vec2(0.25, 0.105); float gr = length(g), spot = ss(1.15, 0.85, gr); // the great storm, the bands flow round it
      float la = lat + 0.055 * (sw - 0.48) * (1.0 + 1.4 * ss(2.2, 0.9, gr)) + 0.05 * g.y / (abs(g.y) + 0.25) * ss(2.0, 0.9, gr) * (1.0 - spot);
      float b1 = vn(vec2(la * 7.5, 2.4)), b2 = vn(vec2(la * 19.0, 6.1)), b3 = vn(vec2(la * 58.0 + 1.5 * sw, 3.0)); float bd = 0.52 * b1 + 0.33 * b2 + 0.15 * b3;
      vec3 s = mix(vec3(0.52, 0.235, 0.165), vec3(0.88, 0.53, 0.33), ss(0.22, 0.46, bd)); s = mix(s, vec3(1.0, 0.86, 0.67), ss(0.44, 0.68, bd)); s = mix(s, vec3(0.74, 0.62, 0.60), 0.45 * ss(0.55, 0.95, abs(lat))); s *= 0.90 + 0.22 * sw;
      float cur = vn(vec2(gr * 6.0 + 1.5 * sw, 3.0 + g.x * 0.8)); s = mix(s, mix(vec3(0.70, 0.225, 0.125), vec3(0.98, 0.56, 0.36), 0.25 + 0.65 * cur * gr), spot * 0.92); s = mix(s, vec3(1.0, 0.92, 0.80), 0.55 * ss(0.35, 0.0, abs(gr - 1.25)) * ss(0.3, 0.6, sw));
      for (int i = 0; i < 3; i++) { vec2 h = vec2(lon + 0.75 - 0.36 * float(i), lat - 0.66 + 0.012 * float(i)) / vec2(0.085, 0.034); s = mix(s, vec3(1.0, 0.93, 0.84), 0.8 * ss(1.2, 0.4, length(h))); } // a string of small white ones
      float k = -dot(n, N) / dot(L, N), sr = k > 0.0 ? rings(length(n + k * L), w * 2.0) : 0.0; // the rings' shadow on the ball
      float day = ss(-0.10, 0.95, li); s *= day * 1.12 * (1.0 - 0.80 * sr); s += vec3(0.050, 0.028, 0.055); float rim = 1.0 - n.z; s += vec3(1.0, 0.58, 0.36) * 0.55 * rim * rim * rim * ss(-0.15, 0.6, li);
      c = mix(c, mix(s, c, (1.0 - lift) * 0.8), inside(d - 1.0, w)); }
    c += vec3(1.0, 0.60, 0.40) * 0.40 * exp(-max(0.0, d - 1.0) * 26.0) * inside(1.0 - d, w) * ss(-0.35, 0.8, dot(q / max(d, 0.01), vec2(-0.908, 0.419))) * lift; // its thin air
    if (z >= 0.0) c = mix(c, rc, ring);
  }
  c = mix(c, desertSky(y, v.x), 0.70 * ss(0.10, -0.01, y));
  // The sand, from the nearest dune back, until nothing shows through.
  if (v.y < -0.05) { float left = 1.0; vec3 sum = vec3(0.0), air = desertSky(max(y, 0.0) * 0.5, v.x) * vec3(0.98, 0.94, 0.95);
    for (int i = 0; i < DUNES; i++) { vec4 a = DUNE_A[i]; vec3 b = DUNE_B[i]; if (v.y > a.y + a.z + 0.03) continue; float top = duneTop(v.x, a, b), e = v.y - top;
      if (e > 0.03 * a.z * 6.0) continue;
      if (e < PX) { float al = inside(e, 1.4 * PX) * left; sum += al * mix(duneSand(v, a, b, p), air, b.z); left -= al; if (left < 0.01) break; }
      if (e > -PX) { float big = a.z * 6.0, off = v.x - a.x; float bl = exp(-max(e, 0.0) / (0.011 * big)) * ss(-0.16 * big, 0.0, off) * ss(0.34 * big, 0.02, off) * ss(0.30, 0.80, fbm3(vec2(off * 26.0 / big - t * 1.5, (e + off * 0.12) * 120.0 / big + a.x * 9.0))) * 0.85 * left; sum += bl * mix(vec3(1.0, 0.74, 0.48), air, b.z * 0.7); left -= bl; } }
    c = sum + c * left; }
  // Someone is walking there, a long shadow beside, the footprints behind.
  const vec2 W = vec2(0.020, -0.274); const float WH = 0.082; vec2 m = (v - W) / WH;
  if (m.x > -3.0 && m.x < 5.0 && m.y > -3.0 && m.y < 1.2) { float w2 = 1.3 * PX / WH;
    vec2 g = vec2((m.x - m.y * 0.0) , m.y + 0.10 * m.x); vec2 sm = vec2(-g.y * 3.2, g.x * 0.27); if (g.x > 0.0) c = mix(c, c * vec3(0.42, 0.33, 0.45), inside(walker(sm, t), 0.05 + 0.10 * sm.y) * 0.85 * ss(1.25, 0.5, sm.y));
    if (m.y < 0.0) { float n = -m.y, fade = ss(2.9, 1.6, n) * (1.0 - ss(0.86, 0.94, n) * ss(1.34, 1.26, n)), s = log(1.0 + 0.55 * n) * 9.0, id = floor(s), f = s - id - 0.5, sd = mod(id, 2.0) * 2.0 - 1.0, px = -0.50 * n + 0.30 * n * n - 0.02 + sd * 0.055 * (1.0 + 0.4 * n); float fp = length(vec2((m.x - px) / (0.055 * (1.0 + 0.45 * n)), f / 0.30)); c = mix(c, c * vec3(0.50, 0.40, 0.48), ss(1.15, 0.75, fp) * 0.8 * fade); c += vec3(0.20, 0.12, 0.06) * ss(0.35, 0.0, abs(fp - 1.3)) * step(px, m.x) * fade; }
    float bd = walker(m, t); c = mix(c, mix(vec3(0.085, 0.040, 0.075), vec3(0.95, 0.46, 0.22), 0.75 * ss(-0.030, 0.0, bd) * ss(0.02, -0.09, m.x)), inside(bd, w2)); }
  return c;
}

// ---------------------------------------------------------------- the black hole: a dark point in a green wall -> the hole with its disc
// Whole in itself (no tables, no picture of anything): for the film's frames and for a still. The light's way round is
// followed in a few steps to where it goes through the disc's plane, and on to where it goes through it again.
#ifdef LITE
const float HOLESTEPS = 14.0;
#else
const float HOLESTEPS = 22.0;
#endif
vec3 holeFire(float t){ vec3 c = mix(vec3(0.72, 0.13, 0.03), vec3(1.0, 0.50, 0.14), ss(0.2, 0.55, t)); c = mix(c, vec3(1.0, 0.77, 0.46), ss(0.5, 0.95, t)); return mix(c, vec3(1.0, 0.96, 0.90), ss(0.9, 1.5, t)); }
vec4 holeDisc(float r, float th, float side, float t, float px){
  const float RIM = 12.5; if (r < 1.65 || r > RIM) return vec4(0.0);
  float om = sqrt(0.5 / (r * r * r)), g = sqrt(max(0.05, 1.0 - 1.0 / r)) / (1.0 - om * side), ph = th - om * t * 5.0 + 0.25 * r;
  // (Round the circle and back to where it began: the threads are laid by the angle's own cosine and sine.)
  vec2 c = vec2(cos(ph), sin(ph)); // (px: how far out one point of the picture reaches; threads finer than that are left as their mean.)
  float n = 0.5 * mix(vn(vec2(r * 1.9, 3.0) + c * 1.1), 0.5, ss(0.35, 0.9, px * 1.9)) + 0.32 * mix(vn(vec2(r * 5.3, 9.0) + c * 1.7), 0.5, ss(0.35, 0.9, px * 5.3)) + 0.18 * mix(vn(vec2(r * 13.0, 1.0) + c * 2.3), 0.5, ss(0.35, 0.9, px * 13.0));
  // Dense inside and in front, and only toward its outer edge worn into threads.
  float heat = pow(3.0 / max(r, 2.0), 0.72), k = ss(1.65, 2.25 + 1.4 * px, r), outer = 1.0 - ss(RIM * 0.45, RIM, r), worn = ss(0.0, 0.75, 1.0 - outer); n = ss(0.18, 0.78, n);
  float thick = clamp(3.4 * outer + (n - 0.5) * 0.8 * worn, 0.0, 1.0) * k; thick = (1.0 - pow(1.0 - 0.998 * thick, 3.6)) * ss(0.0, 0.45, outer);
  return vec4(holeFire(heat * (0.60 + 0.42 * n) * g) * pow(heat, 2.2) * mix(0.25 + 1.45 * n * n, 1.9 * n * n, worn) * pow(g, 2.2) * k * sqrt(outer) * ss(0.0, 0.3, outer) * 1.9, thick); }
vec3 hole(vec2 v, float t, float p){
  float open = ss(0.05, 0.75, p); vec2 at = mix(vec2(0.10, 0.02), vec2(0.0, 0.10), TALL); float rs = mix(0.012, 0.058, open) * mix(1.0, 0.8, TALL);
  vec2 q = (v - at) / rs; float b = max(length(q), 0.02), px = PX / rs; vec2 e = q / b;
  float bent = b > 2.598 ? 2.0 / b + 2.945 / (b * b) + 0.55 * max(0.0, -log((b - 2.598) / 2.2)) : 0.0, by = ss(-px, px, b - 2.6);
  // The sky, seen past it.
  vec2 s = (q - e * bent * 9.0) * 0.058; float gas = fbm(s * 2.3 + 4.0), dust = fbm3(s * 5.0 + 9.0);
  vec3 sky = vec3(0.012, 0.016, 0.024) + stars(s, 26.0, t) + stars(s + 7.0, 60.0, t) * 0.6 + ss(0.42, 0.85, gas) * mix(vec3(0.05, 0.16, 0.20), vec3(0.30, 0.15, 0.10), ss(0.35, 0.7, dust));
  // The green wall, going: its rim is drawn in toward the hole.
  float wall = 1.0 - ss(0.10, 0.62, p); vec2 m = q - e * bent * 4.0; float an = atan(m.y, m.x), fold = 0.5 + 0.5 * sin(an * 3.0 + 2.6 * sin(an * 2.0 + 1.0) + length(m) * 0.25);
  if (wall > 0.0) { float edge = length(m) * rs - mix(0.0, 1.35, wall) + 0.10 * fold * (1.0 - wall); vec3 cloth = vec3(0.043, 0.812, 0.49) * (0.72 + 0.34 * mix(0.82, fold, 1.0 - wall)); sky = mix(sky, cloth, inside(edge, 2.0 * PX)); }
  vec3 c = vec3(0.0), sum = vec3(0.0); float left = 1.0;
  const float TILT = 0.34, ROLL = 0.20; vec3 n = vec3(-sin(ROLL) * cos(TILT), cos(ROLL) * cos(TILT), sin(TILT)), X = normalize(vec3(cos(ROLL), sin(ROLL), 0.0)), Y = cross(n, X);
  float show = ss(0.35, 0.9, p), side = b * dot(n.xy, vec2(-e.y, e.x));
  if (show > 0.0 && b < 15.0) {
    float phi = atan(n.z, -dot(n.xy, e)), u = 0.0, du = 1.0 / b, h = phi / HOLESTEPS;
    for (int k = 0; k < 2; k++) {
      for (float i = 0.0; i < HOLESTEPS; i++) { du += 0.5 * h * (1.5 * u * u - u); u += h * du; du += 0.5 * h * (1.5 * u * u - u); if (u > 1.0 || u < 0.0) break; }
      if (u > 1.0 || u <= 0.01) break;
      float f = phi + 3.14159265 * float(k); vec3 d = vec3(sin(f) * e, cos(f)); float r = 1.0 / u;
      // The black is whole: the disc begins where the light that just goes by meets its plane, and so passes below it.
      if (k == 0) { float edge = 2.66 / phi + (0.34 - 0.02 * phi) * phi; r = 1.65 + (r - edge) * 10.85 / (max(12.5, 1.3 * edge) - edge); }
      vec4 got = holeDisc(r, atan(dot(d, Y), dot(d, X)), side, t, px * (k > 0 ? 3.0 : mix(1.4, 6.0, ss(0.35, -0.2, dot(e, n.xy)))));
      // (Its image from under the hole has gone the longer way; and close in, a whole turn of it is thinner than a point.)
      if (k > 0) got *= vec4(vec3(0.8), 1.0) * ss(0.0, 0.10 + 1.5 * px, b - 2.62);
      got *= by; sum += left * got.rgb; left *= 1.0 - got.a * show; h = 3.14159265 / HOLESTEPS;
    } }
  // The shadow's own edge: a soft line, strong on the side that comes; what stands before the shadow stands before it too.
  float off = b - 2.624, ring = off < 0.0 ? exp(-pow(off / max(0.035, 0.9 * px), 2.0)) : 0.62 * exp(-off / 0.10) + 0.38 * exp(-off / 0.42), gr = 1.0 / (1.0 - 0.21 * clamp(side, -2.8, 2.8));
  sum = show * (sum + left * ring * holeFire(0.62 * gr) * 0.7 * pow(gr, 3.2));
  c = sky * by * left + sum + show * vec3(1.0, 0.55, 0.25) * 0.10 * exp(-0.28 * abs(b - 3.2)) * by * left; return pow(1.0 - exp(-1.25 * c), vec3(0.92));
}

// ---------------------------------------------------------------- cut paper, moving, as a title sequence has it
float beat(float t){ float f = fract(t); return floor(t) + ss(0.0, 0.42, f); } // turns with a snap, then waits
vec3 shapes(vec2 v, float t, int k){
  float w = 1.4 * PX, d = length(v), a = atan(v.y, v.x); const vec3 INK = vec3(0.075, 0.065, 0.085), CREAM = vec3(0.965, 0.925, 0.835), RED = vec3(0.905, 0.205, 0.135), YEL = vec3(1.0, 0.790, 0.130); vec3 c;
  if (k == 0) { // discs that keep coming, none of them quite in the middle
    float f = fract(t * 0.55), id = floor(t * 0.55); c = RED; for (int i = 0; i < 8; i++) { float n = id - 7.0 + float(i), r = 0.150 * (7.0 - float(i) + f); vec2 q = v - 0.16 * r * vec2(cos(n * 2.4), sin(n * 2.4)); float e = atan(q.y, q.x), m = mod(n, 4.0); float cut = r * (1.0 + 0.014 * sin(e * 3.0 + n) + 0.009 * sin(e * 7.0 + n * 3.0));
      c = mix(c, m < 0.5 ? RED : m < 1.5 ? YEL : m < 2.5 ? INK : YEL, inside(length(q) - cut, w)); } return c; }
  if (k == 1) { // broad bands that flow across, a printed curtain of the seventies
    vec2 u = vec2(v.x * 3.0 + t * 0.30, v.x * 6.1 - t * 0.21 + 1.3); float s = v.y * 7.0 + 0.95 * sin(u.x + v.y * 2.4) + 0.42 * sin(u.y + v.y * 3.6) + t * 0.10, sx = 2.85 * cos(u.x + v.y * 2.4) + 2.56 * cos(u.y + v.y * 3.6), sy = 7.0 + 2.28 * cos(u.x + v.y * 2.4) + 1.51 * cos(u.y + v.y * 3.6), e = w * length(vec2(sx, sy)), f = mod(s, 4.6);
    const vec3 COB = vec3(0.090, 0.205, 0.640), MINT = vec3(0.500, 0.840, 0.725); c = mix(COB, CREAM, inside(1.35 - f, e)); c = mix(c, MINT, inside(2.00 - f, e)); c = mix(c, YEL, inside(3.05 - f, e)); c = mix(c, CREAM, inside(3.40 - f, e)); c = mix(c, COB, inside(4.6 - f, e)); return mix(c, CREAM, inside(f, e)); }
  if (k == 2) { // fish scales, each row hangs over the one below and lifts in its turn
    vec2 g = v * 2.7; float wg = w * 2.7, j0 = floor(g.y / 0.34) - 2.0; const vec3 DEEP = vec3(0.030, 0.240, 0.205), PINK = vec3(1.0, 0.600, 0.690), ORA = vec3(0.960, 0.430, 0.170); c = DEEP;
    for (int i = 0; i < 5; i++) { float j = j0 + float(i), f = fract(t * 0.16 - j * 0.11), up = 0.10 * ss(0.0, 0.16, f) * ss(0.50, 0.24, f), x = g.x + 0.5 * mod(j, 2.0), id = floor(x); vec2 q = vec2(x - id - 0.5, g.y - j * 0.34 - up); float r = length(q), n = mod(j, 4.0);
      vec3 a0 = n < 0.5 ? DEEP : n < 1.5 ? PINK : n < 2.5 ? CREAM : DEEP, a1 = n < 0.5 ? CREAM : n < 1.5 ? DEEP : n < 2.5 ? DEEP : PINK, a2 = n < 0.5 ? DEEP : n < 1.5 ? CREAM : n < 2.5 ? ORA : DEEP; vec3 sc = mix(a0, a1, inside(r - 0.385, wg)); sc = mix(sc, a2, inside(r - 0.255, wg));
      sc = mix(sc, n == 2.0 ? ORA : CREAM, inside(0.468 - r, wg)); c = mix(c, sc, inside(r - 0.500, wg)); } return c; }
  if (k == 3) { // slabs that fall in from above and shoot up from below, to a drum
    c = vec3(0.115, 0.070, 0.270); float x = v.x * 7.0 + 0.5; for (int j = -1; j <= 1; j++) { float id = floor(x) + float(j), r = h1(id + 3.0), up = mod(id, 2.0) * 2.0 - 1.0, b = beat(t * 1.1 + r * 2.0), l = 0.30 + 0.52 * h1(b - fract(b) + id * 7.0) * (1.0 - fract(b)) + 0.52 * h1(b - fract(b) + 1.0 + id * 7.0) * fract(b); float y = v.y * up + 0.5, sk = (r - 0.5) * 0.30, m = abs(x - id - 0.5 - sk * (y - 0.4)) - 0.37 + 0.10 * y * (r - 0.3);
      float e = max(m / 7.0, y - l - (x - id - 0.5) * 0.09 * (r - 0.5) * 2.0); float n = mod(id, 5.0); c = mix(c, n < 0.5 ? vec3(1.0, 0.400, 0.440) : n < 1.5 ? YEL : n < 2.5 ? CREAM : n < 3.5 ? vec3(0.130, 0.640, 0.700) : vec3(1.0, 0.540, 0.180), inside(e, w)); } return c; }
  if (k == 4) { // the coil one falls into: a single band, wound up
    d += 0.012 * sin(a + t * 0.7); float s = d * 5.6 + a / TAU - t * 0.42, sc = 1.0 / 5.6; c = mix(vec3(0.925, 0.295, 0.085), INK, inside((abs(fract(s) - 0.5) - 0.25) * sc, w)); return mix(c, YEL, inside((abs(fract(s + 0.28) - 0.5) - 0.030) * sc, w)); }
  if (k == 5) { // arrows, row against row
    float r = v.y * 3.0 + 1.5, id = floor(r), f = r - id - 0.5, up = mod(id, 2.0) * 2.0 - 1.0; float x = (v.x * up + abs(f) * 0.30) * 3.0 + 0.72 * beat(t * 0.8 + 0.33 * id) + h1(id) * 3.0, n = mod(floor(x), 3.0), fx = fract(x); vec3 a0 = n < 0.5 ? vec3(0.030, 0.480, 0.460) : n < 1.5 ? CREAM : INK, a1 = n < 0.5 ? CREAM : n < 1.5 ? INK : vec3(0.030, 0.480, 0.460); vec3 rd = id == 1.0 ? RED : YEL; if (n > 1.5) a0 = rd; else if (n > 0.5) a1 = rd;
    return mix(a0, a1, ss(1.0 - 4.0 * w, 1.0, fx)); }
  // moons: half discs that turn over
  vec2 g = v * 3.0 + vec2(0.5, 0.0) + 0.0, i = floor(g + vec2(0.0, 0.5)), f = g + vec2(0.0, 0.5) - i - 0.5; float q = h2(i + 0.5), b = beat(t * 0.5 + (i.x + i.y) * 0.17) + floor(q * 4.0), n = mod(i.x + i.y * 2.0, 3.0), wg = w * 3.0; vec3 bg = n < 0.5 ? CREAM : n < 1.5 ? vec3(0.110, 0.290, 0.760) : vec3(1.0, 0.560, 0.120), fg = n < 0.5 ? vec3(0.110, 0.290, 0.760) : n < 1.5 ? CREAM : INK;
  c = mix(CREAM, bg, inside(box(f, vec2(0.5)) , wg)); c = mix(c, fg, inside(length(f) - 0.415, wg)); vec2 h = rot(b * 1.570796) * f; return mix(c, n < 0.5 ? INK : n < 1.5 ? YEL : CREAM, inside(max(length(f) - 0.420, h.y), wg));
}
// "#define ONLY k" before this source compiles that world alone: a good deal quicker than all of them in one program.
#ifndef ONLY
#define ONLY -1
#endif
vec3 world(int k, vec2 v, float t, float p){
  vec2 gx = vec2(dFdx(v.x), dFdy(v.x)), gy = vec2(dFdx(v.y), dFdy(v.y)); PX = clamp(sqrt(0.5 * (dot(gx, gx) + dot(gy, gy))), 0.0004, 0.012);
  #if ONLY < 0 || ONLY == 0
  if (k == 0) return sea(v, t, p);
  #endif
  #if ONLY < 0 || ONLY == 1
  if (k == 1) return snow(v, t, p);
  #endif
  #if ONLY < 0 || ONLY == 3
  if (k == 3) return desert(v, t, p);
  #endif
  #if ONLY < 0 || ONLY == 12
  if (k == 12) return hole(v, t, p);
  #endif
  #if ONLY < 0 || (ONLY > 3 && ONLY < 11)
  return shapes(v, t, k - 4);
  #else
  return vec3(0.0);
  #endif
}
`;
/** (`deep` is not drawn here: it is a still of our own clip of the whale, first-reel.ts.) */
export const WORLD = { sea: 0, snow: 1, desert: 3, rings: 4, waves: 5, scales: 6, bars: 7, spiral: 8, arrows: 9, moons: 10, deep: 11, hole: 12 } as const;

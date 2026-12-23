// @ts-nocheck From our website's first screen (lib/film/hole/glsl.ts, checked and tested there with three's types, which OVS does not carry).
// The black hole's programs: its threads and its sky (each drawn once), the light bent round it, its glow, the last step.
import { CRIT, FAR, ROWS, TURN } from './light';

export const RIN = 2.1; // the disc's inner edge (nearer than round a hole that stands still: this one turns)
const MID = Math.sqrt(0.5 / 125).toFixed(6); // how fast the disc goes round at 5 horizons

export const QUAD = 'void main(){ gl_Position = vec4(position.xy, 0.0, 1.0); }';
const NOISE = /* glsl */ `
  float h2(vec2 p){ p = fract(p * vec2(123.34, 456.21)); p += dot(p, p + 45.32); return fract(p.x * p.y); }
  float vn(vec2 p, float n){ vec2 i = floor(p), f = p - i; f = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    vec2 a = mod(i, n), b = mod(i + 1.0, n);
    return mix(mix(h2(a), h2(vec2(b.x, a.y)), f.x), mix(h2(vec2(a.x, b.y)), h2(b), f.x), f.y); }
  float fbm(vec2 p, float n){ float s = 0.0, a = 0.5; for (int i = 0; i < 6; i++) { s += a * vn(p, n); p = p * 2.0 + 3.0; n *= 2.0; a *= 0.5; } return s; }`;

/** Threads for the disc: grains of the same stuff, all of them joining at the edges. */
export const THREADS = `precision highp float; uniform vec2 uRes; ${NOISE}
  void main(){ vec2 p = gl_FragCoord.xy / uRes;
    float a = fbm(p * 8.0, 8.0), b = fbm(p * 8.0 + 11.0, 8.0), c = fbm(p * 16.0 + 5.0, 16.0);
    float r = 1.0 - abs(2.0 * fbm(p * 8.0 + 23.0, 8.0) - 0.98) * 3.2;
    gl_FragColor = vec4(smoothstep(0.24, 0.74, a), smoothstep(0.24, 0.74, b), smoothstep(0.24, 0.74, c), clamp(r, 0.0, 1.0)); }`;

/** Gas between the stars, with its own light and its own dark: rgb what glows, a what hides. */
export const GAS = `precision highp float; uniform vec2 uRes; ${NOISE}
  void main(){ vec2 p = gl_FragCoord.xy / uRes * 3.0;
    vec2 w = vec2(fbm(p + 1.7, 64.0), fbm(p + 8.2, 64.0)) - 0.5, v = vec2(fbm(p * 1.4 + 2.6 * w + 3.1, 64.0), fbm(p * 1.4 + 2.6 * w + 12.4, 64.0)) - 0.5;
    float d = fbm(p * 1.1 + 2.4 * v + 5.0, 64.0), lies = smoothstep(0.38, 0.66, vn(p * 0.62 + 0.9 * w + 2.0, 64.0));
    float body = pow(smoothstep(0.36, 0.78, d), 1.7) * lies;
    // It glows along its folds, most where two of them meet.
    float fold = pow(1.0 - abs(2.0 * fbm(p * 2.1 + 3.0 * v + 20.0, 64.0) - 1.0), 5.0);
    vec3 c = mix(vec3(0.020, 0.150, 0.190), vec3(0.260, 0.080, 0.045), smoothstep(-0.12, 0.13, w.x + 0.5 * v.y)); c = mix(c, vec3(0.170, 0.050, 0.120), smoothstep(0.06, 0.22, v.x) * 0.6);
    float dark = smoothstep(0.50, 0.70, fbm(p * 2.6 + 3.2 * w + 31.0, 64.0)) * smoothstep(0.02, 0.4, lies);
    gl_FragColor = vec4(c * (body * (0.55 + 1.9 * fold) + 0.10 * lies * lies) * (1.0 - 0.85 * dark), clamp(0.35 * body + 0.95 * dark, 0.0, 1.0)); }`;

/** The sky: rgb the stars. They stand in drifts and leave places empty. */
export const SKY = `precision highp float; uniform vec2 uRes; ${NOISE}
  vec3 layer(vec2 px, float cell, float keep, float size, float power, float seed){
    vec2 g = px / cell, c = floor(g); vec3 s = vec3(0.0);
    float r = h2(c + seed); if (r > keep) return s;
    vec2 o = (g - c - 0.5 - 0.62 * (vec2(h2(c + seed + 3.1), h2(c + seed + 9.7)) - 0.5)) * cell;
    float m = pow(h2(c + seed + 17.0), 9.0); float w = size * (0.8 + 0.9 * m);
    vec3 tint = mix(vec3(1.0, 0.78, 0.56), vec3(0.62, 0.78, 1.0), h2(c + seed + 5.3)); tint = mix(tint, vec3(1.0), 0.35);
    return tint * (0.12 + 0.88 * m) * power * exp(-dot(o, o) / (w * w)); }
  void main(){ vec2 px = gl_FragCoord.xy, p = px / uRes;
    float way = fbm(p * 2.4 + 1.3 * vec2(fbm(p * 3.0 + 1.7, 64.0), fbm(p * 3.0 + 8.2, 64.0)) + 6.0, 64.0), knot = fbm(p * 9.0 + 20.0, 64.0);
    float many = pow(smoothstep(0.36, 0.68, way), 1.6) * (0.35 + 1.3 * smoothstep(0.36, 0.7, knot));
    vec3 s = layer(px, 7.0, 0.018 + 0.62 * many, 0.66, 0.26, 0.0) + layer(px, 19.0, 0.05 + 0.42 * many, 0.78, 0.55, 40.0) + layer(px, 97.0, 0.16 + 0.5 * many, 1.12, 2.4, 80.0);
    gl_FragColor = vec4(s, 1.0); }`;

/** The page seen through the bent light, the sky behind it, and the disc round the hole. */
export const BEND = (lite: boolean) => /* glsl */ `
  precision highp float;
  #define TAU 6.2831853
  #define LEAST ${(RIN * 0.8).toFixed(3)}
  uniform sampler2D tPage, tSky, tGas, tThreads, tLight, tFilm;
  uniform vec2 uRes, uC, uDrift, uW; uniform vec3 uN, uX, uY;
  uniform float uU, uRs, uK, uKs, uRout, uTime, uPitch, uCells, uCut, uFeed, uT, uIn, uGone, uV, uAll, uHeat, uCoil, uShow, uSpace, uGain, uSkyPx, uBeam, uFoot, uEat;
  float ss(float a, float b, float x){ x = clamp((x - a) / (b - a), 0.0, 1.0); return x * x * (3.0 - 2.0 * x); }
  float column(float b){ return b < ${CRIT.toFixed(6)} ? 0.5 - 0.5 * sqrt(1.0 - b / ${CRIT.toFixed(6)}) : 0.5 + 0.5 * sqrt((b - ${CRIT.toFixed(6)}) / ${(FAR - CRIT).toFixed(6)}); }
  // What glows at this heat: ember, orange, straw, white, and a breath of blue at the very top.
  vec3 fire(float t){
    vec3 c = mix(vec3(0.62, 0.085, 0.012), vec3(1.0, 0.29, 0.055), ss(0.18, 0.5, t));
    c = mix(c, vec3(1.0, 0.47, 0.13), ss(0.45, 0.9, t)); c = mix(c, vec3(1.0, 0.74, 0.44), ss(0.85, 1.35, t));
    return mix(c, vec3(0.93, 0.95, 1.0), ss(1.2, 2.1, t)); }
  vec4 thread(vec2 uv, vec2 gx, vec2 gy){ return textureGrad(tThreads, uv, gx, gy); }
  vec4 cell(float id, vec2 f, vec2 dx, vec2 dy){ id = mod(id, 32.0); vec2 o = vec2(mod(id, 8.0), 3.0 - floor(id / 8.0)), k = vec2(8.0, 4.0);
    return textureGrad(tFilm, (o + clamp(f, 0.01, 0.99)) / k, dx / k, dy / k); }

  // The disc at q (in its own plane, in horizons): what it gives (rgb) and hides (a).
  vec4 disc(vec2 q, vec2 qx, vec2 qy, float r, float side, float slant){
    float th = atan(q.y, q.x); vec2 er = q / r, et = vec2(-er.y, er.x);
    // How r and the angle change from pixel to pixel (by hand: the angle jumps where the turn is full).
    float rx = dot(er, qx), ry = dot(er, qy), ax = dot(et, qx) / r / TAU, ay = dot(et, qy) / r / TAU;
    float a = th / TAU;
    // Its going round, and what that does to the light: brighter and whiter where it comes, redder where it goes.
    float om = sqrt(0.5 / (r * r * r));
    float g = sqrt(max(0.05, 1.0 - 1.0 / r)) / (1.0 - om * side);
    float beam = pow(g, uBeam);

    // ---- the film, wound on
    vec3 pic = vec3(0.0); float on = 0.0; float hot = uHeat;
    if (uCoil > 0.0) {
      float turn = fract(a); float w = (uRout - r) / uPitch - turn; float n = floor(w); float v = w - n;
      float along = (n + turn) * TAU;
      // How long ago this bit of it came in, and so which frame it is.
      float x = (-uW.x + sqrt(max(0.0, uW.x * uW.x + 2.0 * uW.y * along))) / uW.y;
      float te = uT - x; float speed = uW.x + uW.y * x;
      if (n >= 0.0) {
        float c = mod(uCut + uV * (te - uIn), uCells) + uFeed;
        vec2 dc = -vec2(ax, ay) * TAU * uV / speed, dv = -vec2(rx, ry) / uPitch;
        float edge = min(te - uIn, uGone - te) * uV; float px = 0.5 * (abs(dc.x) + abs(dc.y)) + 1e-3;
        hot = max(ss(0.85, 2.3, x), uHeat);
        // (Its end is cut clean while it is film, and frays away once it glows.)
        float worn = px + 1.6 * hot * hot; on = ss(-px, 2.0 * worn - px, edge - hot * hot * (0.6 + 0.6 * sin(v * 23.0 + n * 3.0)));
        vec2 f = vec2((fract(c) - 0.5) / 0.93 + 0.5, (v - 0.5) / 0.67 + 0.5);
        float aa = 0.5 * (abs(dv.x) + abs(dv.y)) + 0.004; float ab = px + 0.004;
        // As it heats, its frames run into one another along the way it goes.
        float smear = 1.0 + 26.0 * hot * hot;
        vec4 p = cell(floor(c), f, vec2(dc.x / 0.93 * smear, dv.x / 0.67), vec2(dc.y / 0.93 * smear, dv.y / 0.67));
        float frame = mix(ss(-ab, ab, 0.5 - abs(fract(c) - 0.5) - 0.035), 1.0, ss(0.1, 0.5, hot));
        float inside = ss(-aa, aa, 0.335 - abs(v - 0.5)) * frame;
        float holes = ss(-aa, aa, 0.024 - abs(min(v, 1.0 - v) - 0.088)) * ss(-ab * 6.0, ab * 6.0, 0.20 - abs(fract(c * 6.0) - 0.5)) * (1.0 - ss(0.02, 0.10, max(aa, ab)));
        pic = pow(p.rgb, vec3(2.2)) * p.a * inside;
        on *= ss(-aa, aa, 0.5 - abs(v - 0.5) - 0.012) * (1.0 - holes * (1.0 - hot));
      }
    }

    // ---- what it becomes
    float outer = 1.0 - ss(uRout * 0.45, uRout, r), inner = ss(${(RIN * 0.80).toFixed(3)}, ${(RIN * 1.10).toFixed(3)}, r), rim = outer * inner;
    float heat = pow(3.0 / max(r, 2.0), 0.72);
    vec3 plasma = vec3(0.0); float thick = 0.0; float amount = max(uAll, on * hot);
    if (amount > 0.001) {
      // Threads, drawn out by the going round. Two ages of them, one going as the other comes, or they would wind up for ever.
      float s1 = 0.0, s2 = 0.0, shear = om - ${MID}; const float LIFE = 15.0;
      for (int k = 0; k < 2; k++) {
        float f = fract(uTime / LIFE + 0.5 * float(k)), w = 1.0 - abs(2.0 * f - 1.0);
        float ph = a - (shear * (f - 0.5) * LIFE * 5.0 + ${MID} * uTime * 5.0) / TAU + 0.37 * float(k) + 0.05 * r;
        float dsh = 1.5 * om / r * (f - 0.5) * LIFE * 5.0 / TAU + 0.05;
        vec2 gx = vec2(ax + dsh * rx, rx), gy = vec2(ay + dsh * ry, ry);
        vec2 m1 = vec2(1.0, 0.21), m2 = vec2(1.0, 0.66);
        vec4 t1 = thread(vec2(ph, r) * m1, gx * m1, gy * m1), t2 = thread(vec2(ph, r) * m2 + 0.31, gx * m2, gy * m2);
        ${lite ? 'float t3 = 0.5;' : 'vec2 m3 = vec2(1.0, 0.95); float t3 = thread(vec2(ph, r) * m3 + 0.63, gx * m3, gy * m3).b;'}
        s1 += w * (0.58 * t1.r + 0.42 * t2.g); s2 += w * (0.36 * t2.a + 0.64 * t3);
      }
      // Dense inside, and only toward its outer edge worn into threads.
      float worn = ss(0.0, 0.75, 1.0 - outer);
      float body = mix(0.22 + 1.35 * s1 * s1, 1.7 * s1 * s1, worn), fine = 0.60 + 0.80 * s2 * s2;
      thick = clamp(3.4 * outer + (s1 - 0.5) * 0.8 * worn, 0.0, 1.0) * inner * ss(0.0, 0.5, outer);
      plasma = fire(heat * (0.80 + 0.5 * s1) * mix(1.0, g, 0.85)) * pow(heat, 2.2) * body * fine * rim * inner * 2.5 * beam;
      // (Its frames' colours stay in it a while.)
      plasma *= mix(vec3(1.0), 0.35 + 2.2 * pic / (dot(pic, vec3(0.34)) + 0.12), 0.75 * on * (1.0 - uHeat));
      // Seen along its face there is more of it to look through.
      plasma *= mix(1.0, slant, 0.55); thick = 1.0 - pow(1.0 - 0.998 * thick, 1.8 * slant);
    }
    vec3 film = pic * (0.75 + 1.6 * ss(0.0, 0.6, hot)) * beam + fire(0.35 + 0.8 * hot) * hot * (0.35 + 1.4 * pic) * 1.3;
    float f = max(uAll, on * ss(0.45, 1.0, hot));
    return vec4(mix(film * on, plasma * uGain * max(uAll, on), f), mix(on, thick * max(uAll, on), f)) * uShow;
  }

  void main(){
    // (Under the first screen the page stands as it is.)
    if (gl_FragCoord.y < uFoot) { gl_FragColor = texture2D(tPage, gl_FragCoord.xy / uRes); return; }
    float px = uU / uRs; vec2 p = (gl_FragCoord.xy - uC) * px; float b = max(1e-3, length(p)); vec2 e = p / b;
    float x = column(min(b, ${FAR.toFixed(1)}));
    float bent = b < ${FAR.toFixed(1)} ? texture2D(tLight, vec2(x, 0.5)).g : 2.0 / b + 2.945 / (b * b);
    // Outside the critical ring light goes by; inside, it does not come back.
    float by = ss(-0.7 * px, 0.7 * px, b - ${CRIT.toFixed(4)});
    vec2 pp = (uC + (p - e * uK * bent) / px) / uRes, pdx = clamp(dFdx(pp), -0.02, 0.02), pdy = clamp(dFdy(pp), -0.02, 0.02);
    vec4 page = texture2D(tPage, pp);
    // (Its second image is a small one: four points of it to each, or its edges would be steps.)
    if (uK * bent > b * 0.98) page = 0.25 * (texture2D(tPage, pp + 0.375 * pdx + 0.125 * pdy) + texture2D(tPage, pp - 0.125 * pdx + 0.375 * pdy) + texture2D(tPage, pp - 0.375 * pdx - 0.125 * pdy) + texture2D(tPage, pp + 0.125 * pdx - 0.375 * pdy));
    page *= by;
    // (What has come to the hole itself is gone: or its light, drawn out all the way round, would be a line before the disc.)
    page *= mix(1.0, ss(0.8, 2.6, abs(b - uK * bent)), uEat);
    // The letters stand before the disc; but their second image, whose light went round the far side, is behind it.
    float first = step(uK * bent, b); page *= mix(ss(2.5, 1.7, bent), 1.0, first);
    vec2 sp = (p - e * uKs * bent) / px / uSkyPx + uDrift; vec2 sx = clamp(dFdx(sp), -0.02, 0.02), sy = clamp(dFdy(sp), -0.02, 0.02);
    vec3 sky = vec3(0.0);
    if (page.a < 0.999) {
      vec4 st = textureGrad(tSky, sp, sx, sy);
      // Two depths of gas: a far one, large and dim, and a near one that hides some of it and moves more as the eye does.
      vec2 s0 = sp - uDrift; vec4 far = textureGrad(tGas, s0 * 0.23 + uDrift * 0.05 + vec2(0.31, 0.62), sx * 0.23, sy * 0.23), near = textureGrad(tGas, s0 * 0.52 + uDrift * 0.30 + vec2(0.74, 0.18), sx * 0.52, sy * 0.52);
      sky = (st.rgb * 1.6 * (1.0 - 0.8 * far.a) + far.rgb * 0.42) * (1.0 - 0.75 * near.a) + near.rgb * 0.40 + vec3(0.0004, 0.0006, 0.0011);
      sky *= by * uSpace;
    }
    // Where the ray goes through the disc's plane: once, and again.
    float phi = atan(uN.z, -dot(uN.xy, e)), side = b * dot(uN.xy, vec2(-e.y, e.x));
    vec3 sum = first * page.rgb; float left = 1.0 - first * page.a;
    for (int k = 0; k < 2; k++) {
      float ph = phi + ${Math.PI.toFixed(7)} * float(k), u = texture2D(tLight, vec2(x, (ph * ${((ROWS - 1) / ROWS / TURN).toFixed(8)}) + ${(0.5 / ROWS).toFixed(6)})).r;
      vec3 dir = vec3(sin(ph) * e, cos(ph)); float r = 1.0 / max(u, 0.02); float s = r;
      // The black is whole: nothing crosses it. The disc begins where the light that just goes by meets its plane, before the
      // hole as much as behind it: its near side passes below.
      if (k == 0) { float edge = 1.0 / max(texture2D(tLight, vec2(column(${(CRIT * 1.02).toFixed(4)}), (ph * ${((ROWS - 1) / ROWS / TURN).toFixed(8)}) + ${(0.5 / ROWS).toFixed(6)})).r, 0.02);
        r = LEAST + (r - edge) * (uRout - LEAST) / (max(uRout, 1.3 * edge) - edge); }
      vec2 q = r * vec2(dot(dir, uX), dot(dir, uY));
      vec2 qx = clamp(dFdx(q), -2.0, 2.0), qy = clamp(dFdy(q), -2.0, 2.0);
      if (uShow > 0.0 && r < uRout && r > LEAST) {
        float slant = clamp(0.34 / max(0.06, abs(uN.z) + abs(1.0 / s - 1.0 / b)), 0.7, 1.7);
        vec4 d = disc(q, qx, qy, r, side, slant);
        // (Where a whole turn of it is thinner than a pixel, the soft line below stands for it.)
        if (k > 0) d *= ss(0.03, 0.12, b - 2.598) * ss(1.3, 0.35, abs(1.0 / max(texture2D(tLight, vec2(column(b + px), (ph * ${((ROWS - 1) / ROWS / TURN).toFixed(8)}) + ${(0.5 / ROWS).toFixed(6)})).r, 0.02) - r)); if (k > 0) d.rgb *= 0.72 / (1.0 + 0.16 * max(d.r, max(d.g, d.b)));
        d *= by; sum += left * d.rgb; left *= 1.0 - d.a; }
    }
    if (first < 0.5) { sum += left * page.rgb; left *= 1.0 - page.a; }
    sum += left * sky;
    // Light that went round before it came: the shadow's own edge, a soft line, strong where the disc comes and faint where
    // it goes. What stands before the shadow stands before it too.
    float off = b - ${(CRIT * 1.01).toFixed(4)}, ring = off < 0.0 ? exp(-pow(off / max(0.035, 0.9 * px), 2.0)) : 0.62 * exp(-off / 0.10) + 0.38 * exp(-off / 0.42);
    float g = 1.0 / (1.0 - 0.21 * clamp(side, -2.8, 2.8)), lit = pow(g, 3.2) * (0.75 + 0.25 * sin(3.0 * atan(e.y, e.x) + uTime * 0.05));
    sum += left * ring * uAll * fire(0.62 * g) * 0.7 * lit * uShow;
    // (No glare in the shadow: it is the blackest thing there is. How much of it a pixel takes goes along.)
    gl_FragColor = vec4(min(sum, vec3(60.0)), 1.0 - left * ss(${(CRIT * 1.015).toFixed(3)}, ${(CRIT * 0.95).toFixed(3)}, b) * ss(0.0, 0.5, uSpace));
  }`;

export const DOWN = `precision highp float; uniform sampler2D t; uniform vec2 uPx; uniform float uFirst;
  vec3 at(vec2 o){ vec3 c = texture2D(t, (gl_FragCoord.xy * 2.0 + o) * uPx).rgb; if (uFirst > 0.5) { float m = max(c.r, max(c.g, c.b)); c *= smoothstep(0.9, 3.0, m) / (1.0 + 0.22 * m); } return c; }
  void main(){ gl_FragColor = vec4(at(vec2(0.0)) * 0.25 + (at(vec2(1.2, 1.2)) + at(vec2(-1.2, 1.2)) + at(vec2(1.2, -1.2)) + at(vec2(-1.2, -1.2))) * 0.1375 + (at(vec2(2.4, 0.0)) + at(vec2(-2.4, 0.0)) + at(vec2(0.0, 2.4)) + at(vec2(0.0, -2.4))) * 0.05, 1.0); }`;

export const UP = `precision highp float; uniform sampler2D t; uniform vec2 uPx, uTo; uniform float uK;
  void main(){ vec2 p = gl_FragCoord.xy * uTo, d = uPx; vec3 c = texture2D(t, p).rgb * 0.25;
    c += (texture2D(t, p + d * vec2(1.0, 0.0)).rgb + texture2D(t, p - d * vec2(1.0, 0.0)).rgb + texture2D(t, p + d * vec2(0.0, 1.0)).rgb + texture2D(t, p - d * vec2(0.0, 1.0)).rgb) * 0.125;
    c += (texture2D(t, p + d).rgb + texture2D(t, p - d).rgb + texture2D(t, p + d * vec2(1.0, -1.0)).rgb + texture2D(t, p + d * vec2(-1.0, 1.0)).rgb) * 0.0625;
    gl_FragColor = vec4(c * uK, 1.0); }`;

export const LAST = `precision highp float; uniform sampler2D t, tGlow; uniform vec2 uRes, uBox; uniform float uGlow, uDark;
  // (three.js's NeutralToneMapping, so that the page looks the same with this step as without it.)
  vec3 tone(vec3 c){ float x = min(c.r, min(c.g, c.b)); c -= (x < 0.08 ? x - 6.25 * x * x : 0.04) * (1.0 - uDark); float peak = max(c.r, max(c.g, c.b));
    const float S = 0.76, D = 0.24; if (peak < S) return c; float n = 1.0 - D * D / (peak + D - S); c *= n / peak; return mix(c, vec3(n), 1.0 - 1.0 / (0.15 * (peak - n) + 1.0)); }
  float ign(vec2 p){ return fract(52.9829189 * fract(dot(p, vec2(0.06711056, 0.00583715)))); }
  void main(){ vec2 uv = gl_FragCoord.xy / uRes; vec4 s = texture2D(t, uv); float here = step(uBox.x, uv.y);
    if (here < 0.5) { vec3 c = tone(max(s.rgb / max(s.a, 1e-4), 0.0)); c = mix(c * 12.92, 1.055 * pow(max(c, vec3(1e-6)), vec3(1.0 / 2.4)) - 0.055, step(0.0031308, c)); gl_FragColor = vec4(c, 1.0) * s.a; return; }
    vec3 c = s.rgb + texture2D(tGlow, uv).rgb * vec3(1.0, 0.86, 0.74) * uGlow * s.a;
    uv.y = (uv.y - uBox.x) / uBox.y;
    // The page's words are read on it.
    c *= 1.0 - uDark * min(0.88, 0.5 * smoothstep(0.40, 0.30, uv.y) * smoothstep(0.46, 0.34, uv.x) + 0.55 * smoothstep(0.42, 0.0, uv.y) + 0.35 * smoothstep(0.9, 1.0, uv.y) + 0.25 * smoothstep(0.55, 1.05, length((uv - 0.5) * vec2(1.0, 0.8))));
    c = tone(max(c, 0.0)); c = max(c, 0.0); c = mix(c * 12.92, 1.055 * pow(max(c, vec3(1e-6)), vec3(1.0 / 2.4)) - 0.055, step(0.0031308, c));
    c += (ign(gl_FragCoord.xy) - 0.5) / 255.0 * uDark; gl_FragColor = vec4(c, 1.0); }`;

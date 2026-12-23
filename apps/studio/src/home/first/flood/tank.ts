// @ts-nocheck From our website's first screen (lib/film/flood/tank.ts, checked and tested there with three's types, which OVS does not carry).
// What the flood is seen by: the wall behind (a dark room, then sea), the water's face, drops, air, and what drifts in the deep.
// Each is one drawing; all share the sea's numbers (sea.ts). The picture is in light, not in screen values: glass.ts turns it
// into those.
import * as THREE from 'three';
import type { Air } from './air';
import { FALL, type Drops } from './drops';
import { SEA, type SeaUniforms } from './sea';

/** Where the wall stands. */
const WALL = -2.5;
/** The wall before the water: a dark room in the blue light of the program's opening, by the place on the screen (0 to 1). In light. */
export const ROOM = /* glsl */ `vec3 roomAt(vec2 q){ vec2 d = (q - vec2(0.31, 0.78)) * vec2(1.0, 0.8), e = (q - vec2(0.86, 0.30)) * vec2(1.0, 0.9);
  return vec3(0.0012, 0.0024, 0.0068) + vec3(0.026, 0.128, 0.40) * (0.62 * exp(-dot(d, d) * 5.5) + 0.38 * exp(-dot(d, d) * 26.0)) + vec3(0.010, 0.050, 0.150) * exp(-dot(e, e) * 9.0); }`;

const plain = <T extends THREE.BufferGeometry>(g: T, m: THREE.ShaderMaterial, order: number) => {
  const o = new THREE.Mesh(g, m);
  o.frustumCulled = false;
  o.renderOrder = order;
  return o;
};
/** Light over light: what covers takes, what shines adds. */
const OVER = { transparent: true, depthWrite: false, blending: THREE.CustomBlending, blendSrc: THREE.OneFactor, blendDst: THREE.OneMinusSrcAlphaFactor } as const;

export function wall(sea: SeaUniforms, lite: boolean) {
  const roof = { value: 9 };
  const m = new THREE.ShaderMaterial({
    depthTest: false,
    depthWrite: false,
    uniforms: { ...sea, uTop: roof },
    vertexShader: 'varying vec3 vR; varying vec2 vQ; uniform vec3 uEyeP; uniform float uUp; void main(){ vQ = position.xy * 0.5 + 0.5; vec4 f = inverse(projectionMatrix * viewMatrix) * vec4(position.xy, 1.0, 1.0); vR = f.xyz / f.w - uEyeP; vR.y -= uUp; gl_Position = vec4(position.xy, 0.0, 1.0); }',
    fragmentShader: `precision highp float; varying vec3 vR; varying vec2 vQ; uniform float uTop; ${SEA} ${ROOM}
        void main(){
          float dk = uSea.y; vec3 P = uEyeP + vR * ((${WALL.toFixed(1)} - uEyeP.z) / vR.z);
          vec3 c = roomAt(vQ);
          vec2 s = soak(P); float whole = length(P - uEyeP) * (uTank.z - ${WALL.toFixed(1)}) / (uEyeP.z - ${WALL.toFixed(1)}); float part = clamp(s.x / whole, 0.0, 1.0);
          if (part > 0.0) {
            // Light nets on it while it is near; then it falls away from us.
            vec3 net = nets(P, 1.1, 1.0); c *= mix(vec3(1.0), 0.66 + 0.26 * net * exp(-0.14 * max(0.0, s.y)), part * (1.0 - dk));
            float l = part * mix(whole, 110.0, dk * dk); vec3 t = exp(-l * mix(vec3(0.40, 0.125, 0.040), vec3(0.150, 0.040, 0.034), dk)); vec3 sea = abyss(vR);
            if (dk > 0.0) {
              // Light from the whole surface, let through here and there: soft, side by side, hardly to be seen.
              float e = vR.y / -vR.z / uHalf.y, a = 0.0, b = 0.0;
              for (int i = 0; i < SHAFTS; i++) { vec3 q = uEyeP + vR * ((-3.0 - 24.0 / float(SHAFTS) * float(i) - uEyeP.z) / vR.z); a += nets(q, 0.20, 3.2).g * 1.0; }
              sea *= 1.0 + 0.55 * (a / float(SHAFTS) - 1.0) * ss(-0.7, 1.0, e) * (1.0 - 0.6 * uMood);
              // The surface far off, from below: a band of broken light where it meets the blue.
              vec3 top = uEyeP + vR * ((uTop - uEyeP.y) / max(1e-3, vR.y)); float d = length(top - uEyeP); if (vR.y > 0.0) sea += vec3(0.10, 0.34, 0.42) * nets(vec3(top.x * 0.5, 0.0, top.z * 0.24), 0.5, 1.2 + d * 0.012).g * exp(-d * 0.028) * ss(0.25, 0.95, e) * (1.0 - 0.7 * uMood);
            }
            c = c * t + mix(tankWater(s.y), sea, dk) * (1.0 - exp(-l * mix(0.20, 0.042, dk)));
          }
          gl_FragColor = vec4(c, 1.0);
        }`,
    defines: { SHAFTS: lite ? 3 : 6 },
  });
  return { mesh: plain(new THREE.PlaneGeometry(2, 2), m, -3), roof };
}

/** The surface, from the glass back to where it is lost: seen from over it, and then from under it. `mask`: the name, flat, for it to show. */
export function surface(sea: SeaUniforms, lite: boolean, mask: THREE.Texture) {
  const g = lite ? new THREE.PlaneGeometry(2, 1, 72, 20) : new THREE.PlaneGeometry(2, 1, 200, 56);
  g.translate(0, 0.5, 0);
  const box = { value: new THREE.Vector4() };
  const m = new THREE.ShaderMaterial({
    ...OVER,
    side: THREE.DoubleSide,
    uniforms: { ...sea, uMask: { value: mask }, uBox: box },
    vertexShader: `precision highp float; varying vec3 vP; varying float vF, vE, vS; ${SEA}
        void main(){ float r = position.y; vE = r; float z = mix(uTank.z, mix(${WALL.toFixed(1)}, -80.0, uSea.y), pow(r, 1.0 + 1.3 * uSea.y)), w = (uEyeP.z - z) / (uEyeP.z - uTank.z) * (0.5 / uTank.y) * 1.02;
          float x = position.x * w, back = ss(0.0, 0.35, r) * uSea.w * (1.0 - uSea.y); float wob = back * (0.75 * sin(z * 1.25 + uSea.z * 0.7 + 1.0) + 0.38 * sin(z * 2.9 - uSea.z * 1.3) + 0.13 * sin(z * 7.3 + x * 2.0)); vec4 l = lineOf(x + wob); vF = l.g;
          float y = l.r + ss(0.0, 0.08, r) * (0.05 + 0.16 * uSea.w + 0.10 * uSea.y) * (0.6 * sin(x * 1.3 + z * 1.9 + uSea.z * 1.6) + 0.4 * sin(-x * 2.3 + z * 1.1 - uSea.z * 2.2));
          vS = (lineOf(x + wob + 0.06).r - lineOf(x + wob - 0.06).r) / 0.12; float torn = ss(0.9, 2.4, abs(vS)) * back; y += torn * 0.16 * sin(z * 11.0 + x * 5.0 + uSea.z * 6.0);  vP = vec3(x - uLean.x * (y - uLean.y), y, z); gl_Position = projectionMatrix * viewMatrix * lift(vP); }`,
    fragmentShader: `precision highp float; varying vec3 vP; varying float vF, vE, vS; uniform sampler2D uMask; uniform vec4 uBox; ${SEA}
        float h2(vec2 p){ p = fract(p * vec2(123.34, 456.21)); p += dot(p, p + 45.32); return fract(p.x * p.y); }
        float vn(vec2 p){ vec2 i = floor(p), f = p - i; f = f*f*(3.0-2.0*f); return mix(mix(h2(i), h2(i+vec2(1,0)), f.x), mix(h2(i+vec2(0,1)), h2(i+vec2(1,1)), f.x), f.y); }
        vec2 rip(vec2 p, float t){ vec2 g = vec2(0.0);
          g += vec2(1.3, 1.9) * 0.05 * cos(dot(p, vec2(1.3, 1.9)) + t * 1.6); g += vec2(-2.3, 1.1) * 0.035 * cos(dot(p, vec2(-2.3, 1.1)) - t * 2.2);
          g += vec2(3.7, -2.9) * 0.022 * cos(dot(p, vec2(3.7, -2.9)) + t * 2.7); g += vec2(-5.1, -4.3) * 0.013 * cos(dot(p, vec2(-5.1, -4.3)) + t * 3.3); g += vec2(8.7, 3.1) * 0.008 * cos(dot(p, vec2(8.7, 3.1)) - t * 4.1); return g; }
        void main(){
          vec3 I = normalize(vP - uEyeP); float far = length(vP - uEyeP), t = uSea.z, dk = uSea.y; float calm = 1.0 / (1.0 + 0.0009 * far * far);
          vec2 g = rip(vP.xz, t) * (0.8 + 1.5 * uSea.w) * mix(1.0, calm, dk); vec3 N = normalize(vec3(-g.x - vS * (1.0 - dk), 1.0, -g.y)); float over = mix(ss(0.10, -0.06, dot(I, N) - 0.10 * step(0.0, uEyeP.y - vP.y)), step(dot(I, N), 0.0), dk);
          vec3 c = vec3(0.0), c1; float a = 0.0, a1;
          float sud = clamp(vF * 0.95, 0.0, 1.0); vec2 L = vec2(vP.x + vP.y * sign(vS), vP.z); L += 0.25 * vec2(vn(L * 2.0 + t), vn(L.yx * 2.3 - t)); float lace = vn(L * vec2(4.0, 5.0) + t * 0.6) * 0.42 + vn(L * 11.0 - t) * 0.30 + vn(L * 29.0 + t) * 0.28; // On its steep face foam hangs in streaks, thick at the crest, torn open below.
          float st = ss(0.55, 1.7, abs(vS)) * (1.0 - dk), hi = ss(0.6, 3.4, vP.y - uLean.y); vec2 D = vec2((vP.x * sign(vS) - vP.y) * 0.55 + t * 1.9, vP.z * 3.2 + 0.5 * vn(vec2(vP.y * 1.3, vP.z * 2.0) + t)); float hang = vn(D * vec2(1.0, 1.0)) * 0.5 + vn(D * vec2(2.3, 2.6) + 3.0) * 0.3 + vn(D * vec2(6.0, 7.0)) * 0.2;
          sud = max(ss(1.02 - sud, 1.32 - sud, lace) * (1.0 - 0.75 * st), st * ss(0.62 - 0.20 * hi, 0.76 - 0.12 * hi, hang) * 0.92);
          if (over > 0.0) {
            float f = 0.03 + 0.97 * pow(1.0 - max(0.0, dot(-I, N)), 5.0); vec3 R = reflect(I, N); R.y = abs(R.y);
            // What it shows: the wall, brighter upwards, and the letters standing in it.
            float k = (R.z < 0.0 ? ((vP.z > 0.0 ? 0.0 : ${WALL.toFixed(1)}) - vP.z) / R.z : 0.0); vec3 H = vP + R * k; vec3 sky = vec3(0.026, 0.128, 0.40) * (0.75 + 0.5 * ss(-3.0, 4.0, H.y)) + vec3(0.8, 1.0, 0.92) * ss(0.86, 0.97, R.y) * 1.3;
            if (vP.z > 0.0) { vec2 q = (H.xy - uBox.xy) / uBox.zw + 0.5; if (q.x > 0.0 && q.x < 1.0 && q.y > 0.0 && q.y < 1.0) sky = mix(sky, vec3(0.86, 0.83, 0.74), texture2D(uMask, q).r); }
            c = sky * f; a = f;
            // The face is water one looks into: dark at its foot, thin and full of light under the crest.
            vec3 body = mix(vec3(0.001, 0.105, 0.095), vec3(0.040, 0.50, 0.32), hi * hi) * (0.70 + 0.60 * vn(D * vec2(0.8, 1.6) + 9.0)); c = mix(c, body + sky * f, st * 0.92); a = mix(a, 1.0, st * 0.92);
            c = mix(c, vec3(0.72, 0.95, 0.90) * (0.72 + 0.4 * lace), sud * 0.85); a = mix(a, 1.0, sud * 0.85); c1 = c; a1 = a;
          }
          if (over < 1.0) {
            // From under it: past a small angle nothing of the sky comes through, it is a mirror of the deep; where a wave leans, it does.
            vec3 n = -N; float ci = max(0.0, dot(-I, n)), st = 1.77 * (1.0 - ci * ci); vec3 R = reflect(I, n);
            vec3 low = mix(vec3(0.010, 0.33, 0.24) * (0.8 + 0.5 * vn(vP.xz * vec2(1.4, 2.6) + t)), abyss(vec3(R.x, R.y, -abs(R.z))) * 1.35, dk); float open = ss(1.35, 0.72, st);
            c = mix(low, mix(vec3(0.10, 0.80, 0.50), vec3(0.42, 0.95, 0.98) * 0.85, dk), open); c = mix(c, vec3(0.35, 0.85, 0.78) * 0.7, sud * 0.22 * (1.0 - dk)); a = 1.0;
            c = mix(c, seaFog(c, vP - vec3(0.0, 0.02, 0.0)), dk); a *= mix(1.0, ss(1.0, 0.45, vE), ss(0.0, 0.2, dk));
            c *= a; if (over > 0.0) { c = mix(c, c1, over); a = mix(a, a1, over); }
          }
          gl_FragColor = vec4(c, a);
        }`,
  });
  return { mesh: plain(g, m, 3), box };
}

/** The drops of drops.ts. */
export function spray(sea: SeaUniforms, drops: Drops) {
  const g = new THREE.InstancedBufferGeometry();
  g.setAttribute('position', new THREE.Float32BufferAttribute([-1, -1, 0, 1, -1, 0, 1, 1, 0, -1, 1, 0], 3));
  g.setIndex([0, 1, 2, 0, 2, 3]);
  const all = [drops.from, drops.flung].map((a) => new THREE.InstancedBufferAttribute(a, 4).setUsage(THREE.DynamicDrawUsage));
  g.setAttribute('from', all[0]);
  g.setAttribute('flung', all[1]);
  g.instanceCount = 0;
  const clock = { value: 0 };
  const m = new THREE.ShaderMaterial({
    ...OVER,
    side: THREE.DoubleSide,
    uniforms: { ...sea, uClock: clock },
    vertexShader: `precision highp float; attribute vec4 from, flung; uniform float uClock; varying vec2 vQ; varying float vS; ${SEA}
        void main(){ float t = uClock - from.w; vec3 v = flung.xyz, p = from.xyz + v * t - vec3(0.0, ${(FALL / 2).toFixed(2)} * t * t, 0.0); v.y -= ${FALL.toFixed(1)} * t;
          vQ = position.xy; vS = flung.w; float r = flung.w * step(0.0, t) * step(t, 2.4) * step(lineAt(p.xy).r - 0.05, p.y);
          // Drawn out by its own speed while the shutter is open.
          vec4 m = viewMatrix * lift(p); vec2 s = (viewMatrix * vec4(v, 0.0)).xy * 0.015; r *= 1.0 + 0.25 * sin(t * 31.0 + from.x * 40.0); float l = length(s); vec2 d = l > 1e-4 ? s / l : vec2(0.0, 1.0); l *= step(0.0, 0.1 - r); m.xy += d * position.y * (r + l * step(1e-5, r)) + vec2(-d.y, d.x) * position.x * r * (1.0 - 0.35 * l / (l + r + 1e-4));
          gl_Position = projectionMatrix * m; }`,
    fragmentShader: `precision highp float; varying vec2 vQ; varying float vS; float ss(float a, float b, float x){ x = clamp((x - a) / (b - a), 0.0, 1.0); return x * x * (3.0 - 2.0 * x); }
        void main(){ float d = length(vQ); if (vS > 0.1) { float m = exp(-d * d * 3.2) - 0.04; if (m < 0.0) discard; m *= 0.15; gl_FragColor = vec4(vec3(0.62, 0.97, 0.86) * m, m);\n#include <tonemapping_fragment>\n#include <colorspace_fragment>\nreturn; } float a = smoothstep(1.0, 0.55, d); if (a < 0.01) discard;
          // A drop is a lens: the wall upside down in it, dark at its rim, one hard light.
          float rim = smoothstep(0.45, 0.98, d), sp = smoothstep(0.30, 0.12, length(vQ - vec2(-0.25, 0.40))), low = smoothstep(0.7, -0.8, vQ.y); vec3 c = mix(vec3(0.03, 0.17, 0.40), vec3(0.55, 0.88, 1.0), low * (1.0 - rim)) * (1.0 - 0.55 * rim) + sp * 1.2; float fine = 1.0 - ss(0.006, 0.014, vS); c = mix(c, vec3(0.62, 0.97, 0.86), fine); a *= mix(0.72, 0.55, fine); gl_FragColor = vec4(c * a, a);\n#include <tonemapping_fragment>\n#include <colorspace_fragment>\n}`,
  });
  const renew = () => {
    g.instanceCount = drops.count;
    drops.written((first, count) => {
      for (const a of all) {
        a.addUpdateRange(first * 4, count * 4);
        a.needsUpdate = true;
      }
    });
  };
  return { mesh: plain(g, m, 4), clock, renew };
}

/** The bubbles of air.ts. */
export function bubbles(sea: SeaUniforms, air: Air) {
  const all = new THREE.InterleavedBuffer(air.seen, 4).setUsage(THREE.DynamicDrawUsage);
  const g = new THREE.BufferGeometry();
  g.setAttribute('position', new THREE.InterleavedBufferAttribute(all, 3, 0));
  g.setAttribute('size4', new THREE.InterleavedBufferAttribute(all, 1, 3));
  g.setDrawRange(0, 0);
  /** So many points a unit is high, one unit before the eye. */
  const pix = { value: 100 };
  const m = new THREE.ShaderMaterial({
    ...OVER,
    uniforms: { ...sea, uPix: pix },
    vertexShader: `precision highp float; attribute float size4; uniform float uPix; varying float vR; varying vec3 vP; ${SEA}
        void main(){ vP = position; vec4 m = viewMatrix * lift(position); gl_Position = projectionMatrix * m; vR = size4; gl_PointSize = max(2.0, vR * 2.0 * uPix / -m.z); }`,
    fragmentShader: `precision highp float; varying float vR; varying vec3 vP; ${SEA}
        void main(){ vec2 q = (gl_PointCoord - 0.5) * vec2(2.0, -2.0); q.y *= 1.0 + 1.6 * vR; float d = length(q); if (d > 1.0) discard;
          // A ball of air in water: a mirror round its edge, a window in its middle, the light over it caught twice.
          float z = sqrt(1.0 - d * d), edge = ss(0.55, 0.98, d); vec3 up = mix(vec3(0.02, 0.16, 0.20), vec3(0.42, 0.95, 0.95), ss(-0.6, 0.9, q.y)); vec3 c = up * (0.12 + 0.95 * edge);
          c += vec3(0.85, 1.0, 1.0) * (1.1 * ss(0.20, 0.04, length(q - vec2(-0.26, 0.46))) + 0.35 * ss(0.30, 0.0, abs(d - 0.80)) * ss(-0.35, -0.9, q.y));
          float a = (0.10 + 0.62 * edge) * ss(1.0, 0.90, d); float net = nets(vP, 0.9, 2.0).g; c *= 0.62 + 0.4 * net; vec3 f = seaFog(c, vP); gl_FragColor = vec4(f * a, a); }`,
  });
  const points = new THREE.Points(g, m);
  points.frustumCulled = false;
  points.renderOrder = 5;
  let was = 0;
  const renew = () => {
    const n = Math.max(was, air.count);
    was = air.count;
    g.setDrawRange(0, air.count);
    if (!n) return;
    all.addUpdateRange(0, n * 4);
    all.needsUpdate = true;
  };
  return { points, pix, renew };
}

/** What drifts in any sea: motes, near ones large and out of focus, far ones points; the hand and the whale push them. */
export function motes(sea: SeaUniforms, lite: boolean, pix: { value: number }) {
  const a = new Float32Array((lite ? 150 : 900) * 3);
  for (let i = 0; i < a.length; i++) a[i] = Math.random();
  const g = new THREE.BufferGeometry();
  g.setAttribute('position', new THREE.BufferAttribute(a, 3));
  const push = { value: new THREE.Vector4() };
  const span = { value: new THREE.Vector3(24, 14, 34) };
  const m = new THREE.ShaderMaterial({
    ...OVER,
    blendDst: THREE.OneFactor,
    uniforms: { ...sea, uPix: pix, uPush: push, uSpan: span },
    vertexShader: `precision highp float; uniform float uPix; uniform vec4 uPush; uniform vec3 uSpan; varying float vA, vB; varying vec3 vP; ${SEA}
        void main(){ vec3 r = position; float t = uSea.z; vec3 p = (fract(r + vec3(0.010 * sin(t * 0.31 + r.y * 40.0), 0.012 * sin(t * 0.23 + r.x * 50.0), 0.0)) - 0.5) * uSpan; p.z -= 8.0;
          vec2 d = p.xy - uPush.xy; p.xy += uPush.zw * exp(-dot(d, d) * 0.35) * 0.05;
          vP = p; vec4 m = viewMatrix * lift(p); gl_Position = projectionMatrix * m; float away = -m.z, focus = uEyeP.z, blur = abs(1.0 / away - 1.0 / focus) * focus * 0.055; float s = 0.010 + 0.022 * fract(r.x * 91.7) * fract(r.y * 37.1); float w = s + blur;
          vA = min(1.0, (s * s) / (w * w) * 2.6) * ss(0.0, 0.25, lineAt(p.xy).r - p.y); vB = blur / w; gl_PointSize = clamp(w * 2.0 * uPix / away, 1.0, 64.0); vA *= min(1.0, w * 2.0 * uPix / away); }`,
    fragmentShader: `precision highp float; varying float vA, vB; varying vec3 vP; ${SEA}
        void main(){ float d = length(gl_PointCoord - 0.5) * 2.0; float a = mix(exp(-d * d * 3.0), ss(1.0, 0.8, d) * 0.7, vB); float far = ss(4.0, 30.0, length(vP - uEyeP) - 14.0); vec3 c = abyss(vP - uEyeP) * mix(2.6, 1.3, far) + mix(vec3(0.05, 0.13, 0.15), vec3(0.008, 0.05, 0.085), far) * (0.25 + nets(vP, 0.7, 2.0)) * open(vP); gl_FragColor = vec4(c * a * vA * uSea.y, 0.0); }`,
  });
  const points = new THREE.Points(g, m);
  points.frustumCulled = false;
  points.renderOrder = 6;
  return { points, push, span };
}

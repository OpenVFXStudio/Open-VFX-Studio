// @ts-nocheck From our website's first screen (lib/film/flood/whale.ts, checked and tested there with three's types, which OVS does not carry).
// The whale's skin and how it is drawn. The skin is drawn once into a picture (tone, relief, hollows) and the body is bent
// along a swimming line in the vertex shader (swim.ts says where each joint is), so that a frame costs little.
import * as THREE from 'three';
import { SEA, type SeaUniforms } from './sea';
import { BONES, type Swim } from './swim';
import { EYE, FIN, knobs, KNOBBED, shaping } from './whale-shape';

const NOISE = /* glsl */ `
  float h1(float n){ return fract(sin(n * 127.1) * 43758.5453); }
  float h3(vec3 p){ p = fract(p * vec3(443.897, 441.423, 437.195)); p += dot(p, p.yzx + 19.19); return fract((p.x + p.y) * p.z); }
  float n3(vec3 p){ vec3 i = floor(p), f = p - i; f = f*f*(3.0-2.0*f);
    return mix(mix(mix(h3(i), h3(i+vec3(1,0,0)), f.x), mix(h3(i+vec3(0,1,0)), h3(i+vec3(1,1,0)), f.x), f.y), mix(mix(h3(i+vec3(0,0,1)), h3(i+vec3(1,0,1)), f.x), mix(h3(i+vec3(0,1,1)), h3(i+vec3(1,1,1)), f.x), f.y), f.z); }
  float f3(vec3 p){ return 0.52*n3(p) + 0.26*n3(p*2.03+7.1) + 0.13*n3(p*4.1+3.7) + 0.07*n3(p*8.2+1.3); }
  float ss(float a, float b, float x){ x = clamp((x-a)/(b-a), 0.0, 1.0); return x*x*(3.0-2.0*x); }`;

/**
 * The skin, drawn over the unrolled body: r tone, g and b the way the relief leans, a hollows (dark, unlit). In two goes:
 * `first` draws tone, height and hollows; `then` asks each point's neighbours how the height leans. (All in one, it is a
 * program that takes seconds to compile.)
 */
function bakeMaterials(first: THREE.Texture) {
  const vertexShader = `attribute float part; attribute vec3 tang; varying vec3 vP, vN, vT; varying float vPart; varying float vA; varying vec2 vU;
      void main(){ vP = vec3(position.xy, abs(position.z)); vN = vec3(normal.xy, normal.z * (position.z < 0.0 ? -1.0 : 1.0)); vT = tang; vPart = part; vA = uv.y * 1.5; vU = uv; gl_Position = vec4(uv * 2.0 - 1.0, 0.0, 1.0); }`;
  const flat = { side: THREE.DoubleSide, depthTest: false, depthWrite: false, vertexShader };
  return [new THREE.ShaderMaterial({ ...flat,
    uniforms: { uKnob: { value: knobs().map((k) => new THREE.Vector4(...k)) } },
    fragmentShader: `precision highp float; varying vec3 vP, vN, vT; varying float vPart, vA; uniform vec4 uKnob[${KNOBBED}];
      ${NOISE}
      const vec2 EYE = vec2(${EYE.join(',')});
      float mouth(float x){ return -0.0045 - 0.045*x + 0.1*x*x - 0.034*pow(ss(0.135, 0.205, x), 1.5); }
      // Where along the girth the pleats begin: under the lip, under the eye and the flipper, up to the navel.
      float pleat0(float x){ return mix(mix(0.50, 0.605, ss(0.0, 0.14, x)), mix(0.665, 0.80, ss(0.34, 0.57, x)), ss(0.17, 0.30, x)); }
      vec2 pleats(vec3 p, float a){ // depth of the groove, how much we are among them
        float g0 = pleat0(p.x), q = (a - g0) / (1.0 - g0); if (q < -0.05 || p.x > 0.62) return vec2(0.0);
        float w = q * 12.5 + 0.35 * (n3(vec3(p.x * 9.0, q * 3.0, 1.0)) - 0.5); float id = floor(w), f = abs(fract(w) - 0.5) * 2.0;
        float from = 0.018 + 0.03 * h1(id + 3.0), to = 0.50 + 0.075 * h1(id + 9.0) - 0.10 * ss(4.0, 0.0, id);
        float on = ss(from, from + 0.02, p.x) * ss(to, to - 0.045, p.x) * ss(-0.03, 0.03, q);
        float groove = pow(f, 7.0); return vec2(groove * on, on);
      }
      float worn(vec3 p){ return f3(p * vec3(9.0, 26.0, 26.0)); }
      // Barnacles: small rings in clusters.
      vec2 barn(vec3 p, float dens, float amount){ vec3 g = p * dens, c = floor(g); vec2 o = vec2(0.0);
        for (int k = 0; k < 8; k++) { vec3 b = c + vec3(k & 1, (k >> 1) & 1, (k >> 2) & 1) - step(fract(g), vec3(0.5)); float r = h3(b + 0.5); if (r > amount) continue;
          float d = length(g - b - 0.5 - 0.3 * (vec3(h3(b + 1.7), h3(b + 4.1), h3(b + 9.3)) - 0.5)) / (0.30 + 0.16 * h3(b + 2.2));
          if (d < 1.0) o = max(o, vec2(ss(1.0, 0.62, d) * (1.0 - 0.75 * ss(0.42, 0.2, d)), ss(1.0, 0.8, d))); }
        return o; }
      float clusters(vec3 p){ return ss(0.60, 0.70, n3(p * 34.0 + 4.0)); }
      vec2 crust(vec3 p){
        float m; if (vPart < 0.5) { m = clusters(p) * max(ss(0.10, 0.0, p.x) * ss(-0.02, -0.045, p.y), 0.8 * ss(0.13, 0.06, p.x) * ss(-0.006, 0.0, p.y - mouth(p.x))); m = max(m, ss(0.012, 0.004, length(p - vec3(0.012, -0.029, 0.0)))); }
        else if (vPart < 2.5) m = max(ss(-0.024, -0.034, p.x) * ss(0.55, 0.62, n3(vec3(0.0, 0.0, p.z * 44.0))), 0.0) * step(0.05, p.z);
        else m = ss(0.13, 0.15, p.z) * ss(0.55, 0.6, n3(p * 60.0));
        return m > 0.02 ? barn(p, 260.0, m * 0.85) : vec2(0.0); }
      float eyeD(vec3 p){ vec2 e = p.xy - EYE; e = vec2(e.x * 0.96 + e.y * 0.28, e.y * 0.96 - e.x * 0.28); return length(e * vec2(1.0, 1.7 + 14.0 * abs(e.x))) / 0.0092; }
      float relief(vec3 p, float a){
        float h = 0.00016 * (worn(p * 1.7) - 0.5) + 0.00005 * (n3(p * vec3(260.0, 420.0, 420.0)) - 0.5);
        if (vPart < 0.5) {
          vec2 pl = pleats(p, a); h -= 0.0036 * pl.x * (0.75 + 0.5 * n3(p * 40.0));
          h += 0.0009 * (n3(p * vec3(26.0, 60.0, 60.0)) - 0.5) * (1.0 - pl.y);
          float d = p.y - mouth(p.x), jaw = ss(0.212, 0.198, p.x);
          h -= jaw * (0.0062 * exp(-pow(d / 0.0017, 2.0)) + 0.0016 * exp(-pow((d - 0.0045) / 0.0026, 2.0)));
          // Folds behind the corner of the mouth and round the shoulder.
          float r = length((p.xy - vec2(0.196, -0.040)) * vec2(1.0, 0.9)); h -= 0.0009 * ss(0.045, 0.012, r) * n3(p * 44.0) * pow(0.5 + 0.5 * sin(r * 800.0 + 9.0 * n3(p * 46.0)), 4.0) * ss(0.19, 0.21, p.x);
          vec2 s = p.xy - vec2(0.325, -0.055); float sr = length(s * vec2(1.0, 1.5)); h -= 0.0012 * ss(0.075, 0.045, sr) * ss(0.030, 0.045, sr) * ss(0.25, 0.75, n3(p * 26.0)) * pow(0.5 + 0.5 * sin(sr * 520.0 + 14.0 * n3(p * 28.0)), 4.0);
          float e = eyeD(p); h += 0.0030 * exp(-pow((e - 1.35) / 0.42, 2.0)) - 0.0026 * ss(1.1, 0.8, e) - 0.0009 * exp(-pow((e - 2.05 - 0.5 * (n3(p * 90.0) - 0.5)) / 0.20, 2.0)) - 0.0005 * exp(-pow((e - 2.75 - 0.8 * (n3(p * 90.0) - 0.5)) / 0.25, 2.0)) * step(p.y, EYE.y + 0.004);
          float rough = 0.25 * (n3(p * 420.0) - 0.5); for (int i = 0; i < ${KNOBBED}; i++) { float k = length(p - uKnob[i].xyz) / uKnob[i].w; if (k < 1.6) h += uKnob[i].w * 0.95 * ss(1.55, 0.1, k + rough); }
          // The blowholes.
          vec2 b = p.xz - vec2(0.206, 0.0045 + (p.x - 0.206) * 0.12); if (p.y > 0.0) h -= 0.003 * ss(0.0022, 0.0, abs(b.y)) * ss(0.013, 0.008, abs(b.x));
          // Ribs and muscle, hardly there.
          h += 0.0011 * sin(p.x * 190.0 + p.y * 30.0) * ss(0.33, 0.42, p.x) * ss(0.62, 0.5, p.x) * ss(-0.05, 0.0, p.y) * ss(0.075, 0.05, p.y) * 0.35;
        } else if (vPart < 2.5) h += 0.0010 * (n3(vec3(p.x * 30.0, 0.0, p.z * 90.0)) - 0.5) + 0.0006 * sin(p.z * 300.0) * ss(-0.01, -0.03, p.x);
        else h += 0.0007 * (n3(vec3(p.x * 40.0, 0.0, p.z * 120.0)) - 0.5);
        return h + 0.0022 * crust(p).x;
      }
      // Scars: thin pale lines, a few long, in pairs as teeth and ropes make them; and round pale marks.
      float scars(vec3 p, float a){ float s = 0.0, rub = 0.35 + 0.65 * n3(p * 300.0); vec2 q = vec2(p.x, a * 0.32);
        for (int i = 0; i < 34; i++) { float f = float(i); vec2 c = vec2(0.03 + 0.95 * h1(f + 0.3), 0.02 + 0.26 * h1(f + 5.1)); float an = 6.283 * h1(f + 2.2), l = 0.012 + 0.05 * pow(h1(f + 7.7), 2.0); vec2 d = vec2(cos(an), sin(an)), e = q - c; float x = dot(e, d), y = dot(e, vec2(-d.y, d.x)) + 14.0 * x * x * (h1(f + 4.4) - 0.5);
          float w = 0.00045 + 0.0005 * h1(f + 8.8); s = max(s, ss(w * 1.6, w * 0.5, abs(y)) * ss(l, l * 0.6, abs(x)) * rub); if (h1(f + 6.6) > 0.55) s = max(s, 0.8 * ss(w * 1.4, w * 0.4, abs(y - 0.0032)) * ss(l, l * 0.5, abs(x + 0.004))); }
        vec2 g = q * 58.0, c = floor(g); float r = h3(vec3(c, 3.0)); if (r > 0.93) { float d = length((g - c - 0.5) * vec2(1.0, 1.7)) / (0.18 + 0.16 * fract(r * 91.0)); s = max(s, 0.55 * ss(1.0, 0.75, d) * (0.6 + 0.4 * ss(0.4, 0.7, d))); }
        return s; }
      void main(){
        vec3 p = vP; float a = vA, h = relief(p, a);
        float tone, hollow = 1.0; float w = worn(p);
        if (vPart < 0.5) {
          vec2 pl = pleats(p, a);
          tone = 0.030 + 0.045 * (w - 0.4) + 0.030 * ss(0.5, 0.75, n3(p * vec3(14.0, 40.0, 40.0) + 3.0));
          // White below, torn at its edge, along the pleats.
          float pale = ss(0.545, 0.60, a * 0.70 + 0.40 * f3(p * vec3(7.0, 30.0, 30.0) + 2.0) + 0.05 * ss(0.30, 0.16, p.x) - 0.06 * ss(0.10, 0.0, p.x) - 0.07 * ss(0.5, 0.75, p.x)); pale *= 1.0 - 0.75 * ss(0.60, 0.70, n3(p * vec3(24.0, 70.0, 70.0) + 11.0)) * ss(0.84, 0.62, a);
          tone = mix(tone, 0.60 + 0.30 * w, pale * 0.96); tone = mix(tone, 0.030, pl.x * 0.92); hollow = 1.0 - 0.75 * pl.x;
          float d = p.y - mouth(p.x), jaw = ss(0.212, 0.2, p.x); float lip = jaw * exp(-pow(d / 0.0021, 2.0)); tone = mix(tone, 0.018, lip); hollow *= 1.0 - 0.8 * lip;
          tone = mix(tone, 0.20, 0.55 * jaw * ss(-0.0075, -0.0035, d) * ss(0.0, -0.0025, d) * ss(0.35, 0.65, n3(p * vec3(60.0, 200.0, 200.0)))); // the lip, worn pale
          float e = eyeD(p); hollow *= 1.0 - 0.7 * ss(1.15, 0.9, e); tone = mix(tone, 0.034, ss(3.4, 1.4, e));
          for (int i = 0; i < ${KNOBBED}; i++) { float k = length(p - uKnob[i].xyz) / uKnob[i].w; tone = mix(tone, 0.09 + 0.08 * h1(float(i)), 0.62 * ss(1.25, 0.5, k)); hollow *= 1.0 - 0.15 * ss(0.35, 0.0, abs(k - 1.35)); }
          tone += 0.10 * ss(0.64, 0.66, p.x) * ss(0.72, 0.70, p.x) * ss(0.088, 0.108, p.y) * w;
        } else if (vPart < 2.5) {
          // Pale on both faces, dark towards the shoulder, mottled.
          float dark = ss(0.42, 0.62, f3(vec3(p.x * 22.0, p.y * 40.0, p.z * 13.0) + 6.0) + 0.42 * ss(0.10, 0.0, p.z) + 0.10 * ss(0.0, 0.03, p.x) * step(0.0, p.y) - 0.06);
          tone = mix(0.55 + 0.25 * w, 0.045 + 0.05 * w, dark * 0.9); tone = mix(tone, 0.62, 0.5 * ss(0.6, 0.72, n3(p * vec3(120.0, 90.0, 60.0))));
        } else {
          float under = step(p.y, 0.006 + 0.010 * pow(p.z / 0.158, 2.0)); float edge = ss(0.004, 0.022, p.x - (0.928 + 0.128 * pow(p.z / 0.158, 1.32))) * ss(0.156, 0.135, p.z); float pale = ss(0.40, 0.50, f3(vec3(p.x * 30.0, 0.0, p.z * 24.0) + 1.0) + 0.10) * ss(0.01, 0.04, p.z) * edge;
          tone = mix(0.045 + 0.03 * w, 0.66 + 0.2 * w, pale * under);
        }
        tone = mix(tone, 0.42 + 0.2 * w, 0.62 * scars(p, vPart < 0.5 ? a : p.z * 3.0 + 0.2));
        vec2 b = crust(p); tone = mix(tone, 0.62 * (0.55 + 0.45 * b.x), b.y * 0.9);
        gl_FragColor = vec4(sqrt(clamp(tone, 0.0, 1.0)), h * 100.0, hollow, 1.0);
      }`,
  }), new THREE.ShaderMaterial({ ...flat,
    uniforms: { tFirst: { value: first } },
    fragmentShader: `precision highp float; varying vec3 vP, vN, vT; varying vec2 vU; uniform sampler2D tFirst;
      void main(){
        vec2 px = 1.0 / vec2(textureSize(tFirst, 0)); vec4 k = texture2D(tFirst, vU); vec3 N = normalize(vN), T = normalize(vT - N * dot(vT, N)), B = cross(N, T);
        vec3 pu = dFdx(vP), pv = dFdy(vP); float hu = (texture2D(tFirst, vU + vec2(px.x, 0.0)).g - texture2D(tFirst, vU - vec2(px.x, 0.0)).g) * 0.005, hv = (texture2D(tFirst, vU + vec2(0.0, px.y)).g - texture2D(tFirst, vU - vec2(0.0, px.y)).g) * 0.005;
        // The slope over the surface, from the steps of the height along the picture's two ways.
        float uu = dot(pu, pu), uv = dot(pu, pv), vv = dot(pv, pv), D = max(1e-14, uu * vv - uv * uv); vec3 g = (pu * (vv * hu - uv * hv) + pv * (uu * hv - uv * hu)) / D;
        vec2 lean = clamp(-vec2(dot(g, T), dot(g, B)), -1.6, 1.6);
        gl_FragColor = vec4(k.r, lean * 0.3125 + 0.5, k.b);
      }`,
  })];
}


export class Whale {
  readonly mesh: THREE.Mesh<THREE.BufferGeometry, THREE.ShaderMaterial>;
  readonly uniforms;
  /** Its skin is there. */
  painted = false;
  private readonly geo = new THREE.BufferGeometry();
  private readonly skin: THREE.WebGLRenderTarget;
  /** (The first go of the skin; it is needed only while the second is drawn.) */
  readonly first: THREE.WebGLRenderTarget;
  /** The two goes, each in a scene of its own. */
  readonly baker: THREE.Scene[];
  private readonly bake: THREE.ShaderMaterial[];
  private readonly bones: THREE.DataTexture;
  private readonly none = new THREE.Camera();
  private done = 0;

  constructor(private readonly lite: boolean, sea: SeaUniforms, private readonly swim: Swim) {
    const [w, h] = lite ? [2048, 768] : [4096, 1536];
    this.skin = new THREE.WebGLRenderTarget(w, h, { depthBuffer: false, generateMipmaps: true, minFilter: THREE.LinearMipmapLinearFilter, magFilter: THREE.LinearFilter, anisotropy: lite ? 2 : 8, colorSpace: THREE.NoColorSpace });
    this.first = new THREE.WebGLRenderTarget(w, h, { type: THREE.HalfFloatType, depthBuffer: false, minFilter: THREE.NearestFilter, magFilter: THREE.NearestFilter });
    this.bones = new THREE.DataTexture(swim.bones, BONES, 3, THREE.RGBAFormat, THREE.FloatType);
    this.uniforms = {
      uBones: { value: this.bones },
      uSkin: { value: this.skin.texture },
      uLen: { value: swim.length },
      uFin: { value: new THREE.Vector4() },
      uTail: { value: new THREE.Vector2() },
      uGaze: { value: new THREE.Vector3(0, 0, 1) },
      /** 0: here, 1: gone in the murk. How far the murk takes it, how much light it has on our side. */
      uMurk: { value: 1 },
      uClear: { value: 1 },
      uFill: { value: 0.2 },
      ...sea,
    };
    const material = new THREE.ShaderMaterial({
      side: THREE.DoubleSide,
      uniforms: this.uniforms,
      vertexShader: `precision highp float; attribute float part; attribute vec3 tang; uniform highp sampler2D uBones; uniform float uLen, uUp; uniform vec4 uFin; uniform vec2 uTail; varying vec3 vP, vB, vN, vT; varying vec2 vUv; varying float vPart;
        mat3 rx(float a){ float c = cos(a), s = sin(a); return mat3(1,0,0, 0,c,s, 0,-s,c); }
        mat3 ry(float a){ float c = cos(a), s = sin(a); return mat3(c,0,-s, 0,1,0, s,0,c); }
        mat3 rz(float a){ float c = cos(a), s = sin(a); return mat3(c,s,0, -s,c,0, 0,0,1); }
        void main(){
          vec3 p = position, n = normal, t = tang; vUv = uv; vPart = part; vB = p; float s = p.x;
          if (part > 0.5 && part < 2.5) {
            float sd = part < 1.5 ? 1.0 : -1.0, r = max(0.0, p.z * sd) / 0.305;
            // Out, swept back, let down, feathered, and bent along its length by the water.
            float down = part < 1.5 ? uFin.x : uFin.y, bend = part < 1.5 ? uFin.z : uFin.w;
            p.y += bend * r * r * 0.12; n.z -= bend * r * 0.5 * n.y * sd;
            mat3 m = ry(sd * 1.06) * rx(sd * down) * rz(0.34);
            p = m * p; n = m * n; t = m * t; s = ${FIN[0]}; p += vec3(${FIN[0]}, ${FIN[1]}, ${FIN[2]} * sd);
          } else if (part > 2.5) { float a = abs(p.z) / 0.158, q = p.x - 0.95; float c = cos(uTail.x), z = sin(uTail.x); p.y += uTail.y * a * a * 0.05; p.xy = vec2(0.95 + c * q - z * p.y, z * q + c * p.y); n.xy = vec2(c * n.x - z * n.y, z * n.x + c * n.y); s = min(p.x, 0.95); }
          float g = clamp(s, 0.0, 1.0) * ${(BONES - 1).toFixed(1)}; int i = int(min(floor(g), ${(BONES - 2).toFixed(1)})); float f = g - float(i);
          vec3 C = mix(texelFetch(uBones, ivec2(i, 0), 0).xyz, texelFetch(uBones, ivec2(i + 1, 0), 0).xyz, f);
          vec3 T = normalize(mix(texelFetch(uBones, ivec2(i, 1), 0).xyz, texelFetch(uBones, ivec2(i + 1, 1), 0).xyz, f));
          vec3 U = mix(texelFetch(uBones, ivec2(i, 2), 0).xyz, texelFetch(uBones, ivec2(i + 1, 2), 0).xyz, f); U = normalize(U - T * dot(U, T)); vec3 Z = cross(U, T);
          vP = C + (-T * (p.x - s) + U * p.y + Z * p.z) * uLen; vN = -T * n.x + U * n.y + Z * n.z; vT = -T * t.x + U * t.y + Z * t.z;
          gl_Position = projectionMatrix * viewMatrix * vec4(vP.x, vP.y + uUp, vP.z, 1.0);
        }`,
      fragmentShader: `precision highp float; varying vec3 vP, vB, vN, vT; varying vec2 vUv; varying float vPart; uniform sampler2D uSkin; uniform vec3 uGaze; uniform float uMurk, uClear, uFill;
        ${SEA}
        const vec2 EYE = vec2(${EYE.join(',')});
        void main(){
          vec4 k = texture2D(uSkin, vUv, 0.45); float tone = k.r * k.r, hollow = k.a;
          vec3 V = normalize(uEyeP - vP), N0 = normalize(vN); if (dot(N0, V) < 0.0 && vPart > 0.5) N0 = -N0; vec3 T = normalize(vT - N0 * dot(vT, N0)), B = cross(N0, T);
          vec2 l = (k.gb - 0.5) * 3.2; l.y *= sign(vB.z); vec3 N = normalize(N0 + T * l.x + B * l.y);
          // The sun is behind us and over us: on what is turned to us, and on its back; nets slide over both. Round it the
          // water's own blue; from below next to nothing.
          float up = N.y * 0.5 + 0.5, back = max(0.0, dot(N, normalize(vec3(-0.12, 0.96, 0.10)))), face = max(0.0, dot(N, normalize(vec3(-0.30, 0.50, 0.81))));
          vec3 net = mix(nets(vP, 1.75, 1.3), nets(vP + 7.0, 0.8, 2.6), 0.45); float lit = open(vP);
          vec3 light = (vec3(0.78, 1.02, 1.08) * back * (0.12 + 1.10 * net) * 1.25 + vec3(0.95, 1.02, 1.03) * face * (0.62 + 0.55 * net) * 1.18 + vec3(0.80, 0.98, 1.06) * uFill * (0.25 + 0.75 * max(0.0, dot(N, V))) * (0.55 + 0.45 * net)) * lit + mix(vec3(0.004, 0.014, 0.034), vec3(0.030, 0.120, 0.200), up * up);
          vec3 col = tone * light * hollow;
          // Wet skin: the lit surface over it lies on its curves, and breaks up in its relief.
          vec3 R = reflect(-V, N); float fr = 0.022 + 0.42 * pow(1.0 - max(0.0, dot(N, V)), 4.0); col += hollow * lit * (fr * vec3(0.10, 0.42, 0.60) * ss(-0.1, 1.0, R.y) * (0.5 + 0.7 * net) + vec3(0.55, 0.85, 1.0) * 0.16 * pow(max(0.0, dot(R, normalize(vec3(-0.25, 0.85, 0.46)))), 14.0) * net * net);
          if (vPart < 0.5) {
            vec2 e = vB.xy - EYE; e = vec2(e.x * 0.96 + e.y * 0.28, e.y * 0.96 - e.x * 0.28); float d = length(e * vec2(1.0, (1.7 + 14.0 * abs(e.x)) / max(0.06, uGaze.z))) / 0.0092;
            if (d < 1.0) {
              vec2 q = e / 0.0092, c = q - uGaze.xy * vec2(0.30, 0.16); float r = length(c);
              float px = fwidth(r) + 0.02; vec3 iris = mix(vec3(0.012, 0.007, 0.005), vec3(0.052, 0.027, 0.013), ss(0.22, 0.50, r)) * (0.85 + 0.25 * sin(atan(c.y, c.x) * 23.0) * ss(0.3, 0.5, r));
              vec3 ball = mix(iris, vec3(0.075, 0.080, 0.085), smoothstep(0.60 - px, 0.60 + px, r)); ball *= 1.0 - 0.8 * exp(-pow((r - 0.60) / 0.07, 2.0));
              ball = mix(vec3(0.002), ball, smoothstep(0.24 - px, 0.24 + px, length(c * vec2(0.74, 1.35))));
              ball *= vec3(0.75, 0.98, 1.0) * 2.2 * (0.45 + 0.55 * ss(0.5, -0.55, q.y)); ball += vec3(0.75, 1.0, 1.0) * 0.85 * ss(0.10 + px, 0.03, length(c - vec2(-0.13, 0.20))) + vec3(0.25, 0.5, 0.55) * 0.25 * ss(0.35, 0.1, length(c - vec2(0.12, -0.16)));
              col = mix(col, ball * (1.0 - 0.7 * ss(0.62, 1.0, d)), ss(1.0, 0.9, d));
            }
          }
          // (Its own murk: clear water near us, so that it is sharp and has its whites; the far end of it goes blue.)
          float far = max(0.0, soak(vP).x - 5.0) * uClear; vec3 t = exp(-far * vec3(0.062, 0.036, 0.029)); col = mix(col * t + abyss(vP - uEyeP) * (1.0 - t), abyss(vP - uEyeP), uMurk);
          gl_FragColor = vec4(col, 1.0);
          #include <tonemapping_fragment>
          #include <colorspace_fragment>
        }`,
    });
    this.mesh = new THREE.Mesh(this.geo, material);
    this.mesh.frustumCulled = false;
    this.mesh.renderOrder = -1;
    this.bake = bakeMaterials(this.first.texture);
    this.baker = this.bake.map((m) => {
      const o = new THREE.Mesh(this.geo, m);
      o.frustumCulled = false;
      return new THREE.Scene().add(o);
    });
  }

  /** Its body, in steps, once. (A phone would stand still for all of it.) */
  *build() {
    if (this.geo.index) return;
    const s = yield* shaping(this.lite);
    for (const [name, n] of [['position', 3], ['normal', 3], ['tang', 3], ['uv', 2], ['part', 1]] as const) this.geo.setAttribute(name, new THREE.Float32BufferAttribute(s[name], n));
    this.geo.setIndex(s.index);
  }

  /** As it swims now. */
  pose() {
    const { swim, uniforms: u } = this;
    this.bones.needsUpdate = true;
    u.uFin.value.set(...swim.fins);
    u.uTail.value.set(...swim.flukes);
    u.uGaze.value.set(...swim.gaze);
  }

  /** Draws the skin, once: a strip of it at each call, so that no frame pays for all of it. True when it is there. */
  paint(renderer: THREE.WebGLRenderer, strips: number) {
    if (this.painted) return true;
    const was = renderer.getRenderTarget();
    const [go, strip] = [Math.floor(this.done / strips), this.done % strips];
    const to = go ? this.skin : this.first;
    const h = Math.ceil(to.height / strips);
    this.skin.texture.generateMipmaps = go === 1 && strip === strips - 1;
    to.scissorTest = true;
    to.scissor.set(0, strip * h, to.width, h);
    renderer.setRenderTarget(to);
    renderer.render(this.baker[go], this.none);
    renderer.setRenderTarget(was);
    if (++this.done < strips * 2) return false;
    this.first.dispose();
    return (this.painted = true);
  }
  /** Gives the skin's memory back; it is drawn anew when it is wanted again. */
  free() {
    this.skin.dispose();
    this.first.dispose();
    this.painted = false;
    this.done = 0;
  }
  dispose() {
    this.free();
    this.geo.dispose();
    this.mesh.material.dispose();
    this.bake.forEach((m) => m.dispose());
    this.bones.dispose();
  }
}

// @ts-nocheck From our website's first screen (lib/film/hole/dress.ts, checked and tested there with three's types, which OVS does not carry).
// What the page's own things wear while the hole is open: the letters are lit by the disc, stand in its light one before
// another, and are drawn out toward it; the last one, the O, heats and is worn away; the film runs together as it goes in.
// And the green wall, which is the page's own green to the last bit until it moves.
import * as THREE from 'three';
import { ROOM } from '../flood/tank';
import { dressed } from '../happening';
import type { Strip } from '../strip';
import type { Cloth } from './cloth';

type Shader = THREE.WebGLProgramParametersWithUniforms;
/** Replaces it, and says so when there is nothing to replace: the page's shaders are another file's. */
function put(s: string, what: string | RegExp, by: string) {
  const out = s.replace(what, () => by);
  if (out === s) throw new Error(`hole: no "${String(what).slice(0, 50)}" in the shader`);
  return out;
}

const five = () => ({ value: Array.from({ length: 5 }, () => new THREE.Vector3()) });
export type Lamp = ReturnType<typeof lampUniforms>;
export const lampUniforms = () => ({
  /** The disc's light: from where, and how much. */
  uL: five(),
  uLc: five(),
  /** The name from the front, as a small picture, and where it is: who stands in whose light. */
  uName: { value: null as THREE.Texture | null },
  uBox: { value: new THREE.Vector4(1, 1, 0, 1) },
  uZ: { value: new THREE.Vector2(-0.2, 0.2) },
  /** On, 0 or 1. Which way the long shadows fall, and how much. The stars' own light, from the other side. */
  uLamp: { value: 0 },
  uCast: { value: new THREE.Vector4(1, 0, 0, 0) },
  uStar: { value: 0 },
  /** Where it pulls, how far that reaches, how hard. */
  uTide: { value: new THREE.Vector4(0, 0, 1, 0) },
});

/** `hot`: the O's own, how far it is worn away. */
export function lamp<M extends THREE.Material>(of: M, u: Lamp, lite: boolean, hot: { value: number }): M {
  return dressed(of, `hole-lamp${lite}`, (s: Shader) => {
    Object.assign(s.uniforms, u, { uHotO: hot });
    s.vertexShader = put(s.vertexShader, '#include <common>', '#include <common>\nvarying vec3 vAt; uniform vec4 uTide;');
    s.vertexShader = put(s.vertexShader, '#include <project_vertex>', `vec4 wAt = modelMatrix * vec4(transformed, 1.0);
      // The near side is pulled harder than the far one: it is drawn out toward the hole.
      vec2 to = uTide.xy - wAt.xy; float far = length(to) + 0.001; float tide = uTide.w * exp(-far * far / (uTide.z * uTide.z)); wAt.xy += to / far * tide; wAt.z -= tide * 0.5;
      vAt = wAt.xyz; vec4 mvPosition = viewMatrix * wAt; gl_Position = projectionMatrix * mvPosition;`);
    let f = s.fragmentShader;
    f = put(f, '#include <common>', `#include <common>
      varying vec3 vAt; uniform vec4 uTide; uniform vec3 uL[5], uLc[5]; uniform sampler2D uName; uniform vec4 uBox; uniform vec2 uZ; uniform float uLamp, uHotO, uStar; uniform vec4 uCast;
      float hN(vec2 p){ p = fract(p * vec2(123.34, 456.21)); p += dot(p, p + 45.32); return fract(p.x * p.y); }
      float vN(vec2 p, float n){ vec2 i = floor(p), f = p - i; f = f * f * (3.0 - 2.0 * f); float a = mod(i.x, n), b = mod(i.x + 1.0, n); return mix(mix(hN(vec2(a, i.y)), hN(vec2(b, i.y)), f.x), mix(hN(vec2(a, i.y + 1.0)), hN(vec2(b, i.y + 1.0)), f.x), f.y); }`);
    // The O heats in streaks, along the way it turns, and wears through between them.
    f = put(f, '#include <map_fragment>', `#include <map_fragment>
      float ember = 0.0; if (uHotO > 0.0) { vec2 c = vAt.xy - uTide.xy; float a = atan(c.y, c.x) / 6.2831853 + 0.5, r = length(c);
        float n = 0.6 * vN(vec2(a * 9.0 - r * 2.0, r * 16.0), 9.0) + 0.4 * vN(vec2(a * 26.0 - r * 5.0, r * 46.0), 26.0);
        if (n < uHotO * 1.05 - 0.42) discard; ember = uHotO * smoothstep(0.75, 0.15, n - uHotO * 0.35); diffuseColor.rgb *= 1.0 - 0.85 * uHotO; }`);
    // (Their sides have the green's shade: without the green they are what their faces are.)
    f = put(f, '#include <color_fragment>', 'diffuseColor.rgb *= mix(vColor.rgb, vec3(1.0), uStar);');
    f = put(f, '#include <lights_fragment_end>', `#include <lights_fragment_end>
      if (uLamp > 0.0) {
        vec3 wn = inverseTransformDirection(normal, viewMatrix), toEye = normalize(cameraPosition - vAt), got = vec3(0.0), shine = vec3(0.0);
        float jit = fract(52.9829189 * fract(dot(gl_FragCoord.xy, vec2(0.06711056, 0.00583715))));
        // Its bevels: where a letter ends against the dark.
        float bevel = smoothstep(0.10, 0.45, wn.z) * smoothstep(0.985, 0.86, wn.z), thrown = 1.0; vec3 edge = vec3(0.0);
        #if defined(USE_SHADOWMAP) && NUM_DIR_LIGHT_SHADOWS > 0
        if (uCast.w > 0.0) thrown = getShadow(directionalShadowMap[0], directionalLightShadows[0].shadowMapSize, 1.0, directionalLightShadows[0].shadowBias, directionalLightShadows[0].shadowRadius, vDirectionalShadowCoord[0]);
        #endif
        for (int i = 0; i < 5; i++) {
          vec3 to = uL[i] - vAt; float d2 = dot(to, to); vec3 l = to / sqrt(d2); float nl = dot(wn, l); if (nl <= 0.0) continue;
          // Letters stand in each other's light. (What is drawn to the hole goes back a little: its rear edge is still a letter's.)
          float open = 1.0;
          if (wn.z < 0.55) for (int k = 0; k < ${lite ? 4 : 8}; k++) { float far = 0.10 + (float(k) + 0.5 * jit) * ${lite ? '0.30' : '0.16'}; vec3 q = vAt + l * far; if (q.z > uZ.y || q.z < min(uZ.x, vAt.z) - 0.02 || far * far > d2) break;
            open *= 1.0 - 0.72 * texture2D(uName, (q.xy - uBox.zw) / uBox.xy + 0.5).r; }
          // (The letters nearer to it throw theirs over the rest; and dust takes the light on its way.)
          open *= mix(1.0, thrown, uCast.w * smoothstep(0.1, 0.7, dot(l, uCast.xyz)));
          vec3 c = uLc[i] * open * exp(-0.34 * sqrt(d2)) / (0.9 + d2); got += c * nl; edge += c * nl * bevel; shine += c * nl * pow(max(0.0, dot(wn, normalize(l + toEye))), 26.0) * 1.6;
        }
        got /= 1.0 + 0.62 * dot(got, vec3(0.3, 0.6, 0.1)); got += edge * 1.1;
        // Star-light, from the other side: a thin cold line.
        got += uStar * vec3(0.20, 0.36, 0.66) * (bevel * 1.5 + 0.05 * smoothstep(0.35, 0.0, abs(wn.z))) * smoothstep(-0.1, 0.9, dot(wn, vec3(-0.66, 0.62, 0.42)));
        reflectedLight.directDiffuse += uLamp * got * diffuseColor.rgb; reflectedLight.directSpecular += uLamp * shine;
      }
      reflectedLight.directDiffuse += ember * ember * mix(vec3(1.5, 0.28, 0.04), vec3(5.0, 3.0, 1.5), ember * ember);`);
    s.fragmentShader = f;
  });
}

/** (The page's film parts where uGap says, from .x to .y; the one that is drawn in may be parted round its ends.) */
const ROUND = 'uGap.x <= uGap.y ? step(0.5, step(rag, uGap.x) + step(uGap.y, rag)) : step(uGap.y, rag) * step(rag, uGap.x)';
/** The film as it goes in: `blur` cells of it go by while one frame is looked at. */
export function swept(strip: Strip, blur: { value: number }, lite: boolean) {
  const taps = lite ? 5 : 9;
  const film = dressed(strip.material, `hole-film${lite}`, (s: Shader) => {
    s.uniforms.uBlur = blur;
    let f = s.fragmentShader;
    f = put(f, 'uniform sampler2D tTyped;', 'uniform sampler2D tTyped; uniform float uBlur;');
    f = put(f, 'whole = step(0.5, step(rag, uGap.x) + step(uGap.y, rag));', `whole = ${ROUND};`);
    f = put(f, 'diffuseColor.a = (1.0 - smoothstep(-hw, hw, hole))', `float open = smoothstep(-hw, hw, hole), jit = fract(52.9829189 * fract(dot(gl_FragCoord.xy, vec2(0.06711056, 0.00583715)))) - 0.5;
          // (Its holes run together into one pale line.)
          if (uBlur >= 0.17) open = 0.43 * (1.0 - smoothstep(-0.006, 0.006, abs(min(fs.y, 1.0 - fs.y) - 0.088) - 0.033));
          else if (uBlur >= 0.04) { open = 0.0; for (int k = 0; k < ${taps}; k++) open += smoothstep(-hw, hw, holeAt(vec2(fs.x + uBlur * ((float(k) + 0.5 + jit) / ${taps.toFixed(1)} - 0.5), fs.y))) / ${taps.toFixed(1)}; }
          diffuseColor.a = (1.0 - open)`);
    f = put(f, 'img = pow(img, vec3(2.2));', `img = pow(img, vec3(2.2));
          if (uBlur >= 0.04 && typed < 0.5) {
            vec3 sum = vec3(0.0); float all = 0.0;
            for (int k = 0; k < ${taps}; k++) {
              float x = fs.x + uBlur * ((float(k) + 0.5 + jit) / ${taps.toFixed(1)} - 0.5);
              vec2 g2 = vec2((fract(x) - 0.5) / pic.x + 0.5, g.y); float in1 = smoothstep(0.51, 0.49, abs(g2.x - 0.5)) * smoothstep(0.51, 0.49, abs(g2.y - 0.5));
              if (in1 > 0.0) sum += pow(cellOf(tA, floor(x), g2, e, e2), vec3(2.2)) * in1; all += in1;
            }
            gIn = all / ${taps.toFixed(1)}; img = sum / max(all, 1e-3);
          }`);
    s.fragmentShader = f;
  });
  const depth = dressed(strip.depth, 'hole-film-shadow', (s: Shader) => {
    s.fragmentShader = put(s.fragmentShader, '(along > uGap.x && along < uGap.y)', '(uGap.x <= uGap.y ? along > uGap.x && along < uGap.y : along > uGap.x || along < uGap.y)');
  });
  return { film, depth };
}

/** The cloth as it is seen. */
export function wall(cloth: Cloth) {
  const geo = new THREE.BufferGeometry();
  geo.setAttribute('position', new THREE.BufferAttribute(cloth.pos, 3).setUsage(THREE.DynamicDrawUsage));
  geo.setAttribute('normal', new THREE.BufferAttribute(cloth.nor, 3).setUsage(THREE.DynamicDrawUsage));
  // Where each point of it hangs on the screen (0 to 1): it carries the room's light with it. (It is 1.05 of the screen, cloth.hang.)
  const { nx, ny } = cloth;
  const at = Float32Array.from({ length: nx * ny * 2 }, (_, k) => ((k % 2 ? Math.floor((k >> 1) / nx) / (ny - 1) : ((k >> 1) % nx) / (nx - 1)) - 0.5) * 1.05 + 0.5);
  geo.setAttribute('at', new THREE.BufferAttribute(at, 2));
  geo.setIndex(cloth.faces());
  /** How dark the page's shadows are on it; under which line of the picture it is not drawn (the next scene stands there). */
  const u = { uShade: { value: 0.5 }, uFoot: { value: 0 } };
  const material = new THREE.ShadowMaterial({ transparent: false, side: THREE.DoubleSide });
  material.onBeforeCompile = (s) => {
    Object.assign(s.uniforms, u);
    s.vertexShader = put(s.vertexShader, 'void main() {', 'attribute vec2 at; varying vec2 vAt; varying vec3 vN;\nvoid main() {\nvN = normal; vAt = at;');
    s.fragmentShader = put(s.fragmentShader, 'void main() {', `varying vec2 vAt; varying vec3 vN; uniform float uShade, uFoot; ${ROOM}\nvoid main() {\nif (gl_FragCoord.y < uFoot) discard;`);
    s.fragmentShader = put(s.fragmentShader, /gl_FragColor = vec4\( color[^;]*;/, `vec3 n = normalize(vN); float side = n.z < 0.0 ? 0.62 : 1.0; n *= sign(n.z + 1e-5);
      const vec3 l = vec3(-0.349, 0.548, 0.760); const vec3 h = vec3(-0.186, 0.292, 0.938);
      // (Flat, all of this is nothing: the wall is the room's, as the page shows it: after its tone curve, with its shadows.)
      float lit = 1.0 + 1.15 * (dot(n, l) - l.z); float sheen = 0.22 * (pow(max(0.0, dot(n, h)), 14.0) - ${Math.pow(0.938, 14).toFixed(5)});
      vec3 c = roomAt(vAt); float low = min(c.r, min(c.g, c.b)); c -= low < 0.08 ? low - 6.25 * low * low : 0.04;
      c = mix(c * 12.92, 1.055 * pow(max(c, 1e-6), vec3(1.0 / 2.4)) - 0.055, step(0.0031308, c));
      c = mix(c, vec3(0.0, 0.0157, 0.0471), uShade * (1.0 - getShadowMask()));
      c = mix(c / 12.92, pow((c + 0.055) / 1.055, vec3(2.4)), step(0.04045, c));
      c *= max(0.03, lit) * side; c += vec3(0.4, 0.62, 0.95) * max(0.0, sheen) * side;
      // What the last step's tone curve takes away is given first.
      float m = min(c.r, min(c.g, c.b)); float x = m < 0.04 ? sqrt(max(m, 0.0) / 6.25) : m + 0.04;
      gl_FragColor = vec4(c + x - m, 1.0);`);
  };
  const mesh = new THREE.Mesh(geo, material);
  mesh.receiveShadow = true;
  mesh.frustumCulled = false;
  mesh.visible = false;
  mesh.renderOrder = -1;
  return { mesh, u };
}

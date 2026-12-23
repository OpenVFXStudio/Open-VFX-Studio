// @ts-nocheck From our website's first screen (lib/film/flood/sea.ts, checked and tested there with three's types, which OVS does not carry).
// What everything in the water has in common: where the water's line is, how light goes on its way through it, the nets of
// light on what stands in it. One piece of shader, one set of uniforms, shared by the letters, the film, the whale and the picture.
import * as THREE from 'three';

export const seaUniforms = () => ({
  uLine: { value: null as THREE.Texture | null },
  uCaus: { value: null as THREE.Texture | null },
  /** Left end of the tank, 1 / its width, the glass, the floor. */
  uTank: { value: new THREE.Vector4(-8, 1 / 16, 2.7, -5) },
  /** On, how deep (0 a tank, 1 the sea), time, how rough. */
  uSea: { value: new THREE.Vector4(0, 0, 0, 0) },
  /** The eye, seen from the water; and how high the page has gone up with the water on it. (All of it is worked out as if it had not.) */
  uEyeP: { value: new THREE.Vector3(0, 0, 21) },
  uUp: { value: 0 },
  uHalf: { value: new THREE.Vector2(0.4, 0.23) },
  uFogK: { value: 1 },
  /** How wet what stands in the air still is. */
  uWetness: { value: 0 },
  /** How far the water's face leans over (a wave's crest runs ahead of its foot), and from what height. */
  uLean: { value: new THREE.Vector2(0, -5) },
  /** The whale's shadow, from here to there; how dark it is, how wide. And how dark it is altogether, for a moment. */
  uShadeA: { value: new THREE.Vector4(60, 0, 60, 0) },
  uShadeB: { value: new THREE.Vector2(0, 5) },
  uMood: { value: 0 },
});
export type SeaUniforms = ReturnType<typeof seaUniforms>;

export const SEA = /* glsl */ `
#ifndef SEA_IN
#define SEA_IN
uniform sampler2D uLine, uCaus; uniform vec4 uTank, uSea; uniform vec3 uEyeP; uniform vec2 uHalf; uniform float uFogK, uWetness, uMood, uUp; uniform vec2 uLean, uShadeB; uniform vec4 uShadeA;
float ss(float a, float b, float x){ x = clamp((x - a) / (b - a), 0.0, 1.0); return x * x * (3.0 - 2.0 * x); }
vec4 lift(vec3 p){ return vec4(p.x, p.y + uUp, p.z, 1.0); }
// The line at x: r its height, g foam, b how it streams. Smooth between the columns (a cubic, by two looks).
vec4 lineOf(float x){ float n = float(textureSize(uLine, 0).x); float q = clamp((x - uTank.x) * uTank.y, 0.004, 0.996) * n - 0.5, i = floor(q), f = q - i;
  float w0 = (1.0-f)*(1.0-f)*(1.0-f)/6.0, w1 = (4.0 - 6.0*f*f + 3.0*f*f*f)/6.0, w3 = f*f*f/6.0, w2 = 1.0-w0-w1-w3;
  vec4 a = textureLod(uLine, vec2((i - 0.5 + w1/(w0+w1)) / n, 0.5), 0.0), b = textureLod(uLine, vec2((i + 1.5 + w3/(w2+w3)) / n, 0.5), 0.0);
  vec4 l = a * (w0+w1) + b * (w2+w3); l.r += uSea.w * (0.030 * sin(x * 3.7 + uSea.z * 4.3) + 0.018 * sin(x * 8.3 - uSea.z * 6.9) + 0.009 * sin(x * 17.0 + uSea.z * 9.7)); return l; }
vec4 lineAt(vec2 p){ return lineOf(p.x + uLean.x * (p.y - uLean.y)); }
// How much of the light from above the whale leaves for this place.
float open(vec3 P){ vec2 a = P.xy - uShadeA.xy, b = uShadeA.zw - uShadeA.xy; float d = length(a - b * clamp(dot(a, b) / max(1e-3, dot(b, b)), 0.0, 1.0)); return (1.0 - uShadeB.x * ss(uShadeB.y, uShadeB.y * 0.25, d)) * (1.0 - 0.45 * uMood); }
// How far the light from P to the eye goes through water; and how far P is under the line.
vec2 soak(vec3 P){ vec3 d = P - uEyeP; vec3 G = P.z > uTank.z ? P : uEyeP + d * ((uTank.z - uEyeP.z) / d.z);
  float a = lineAt(G.xy).r - G.y, b = lineAt(P.xy).r - P.y; float f = a > 0.0 && b > 0.0 ? 1.0 : a <= 0.0 && b <= 0.0 ? 0.0 : max(a, b) / (abs(a) + abs(b));
  return vec2(length(P - G) * f, b); }
// The open water itself, by the way one looks: light above, black below.
vec3 abyss(vec3 d){ float e = d.y / max(1e-3, -d.z) / uHalf.y, x = d.x / max(1e-3, -d.z) / uHalf.x;
  vec3 c = mix(vec3(0.0007, 0.0034, 0.0120), vec3(0.0020, 0.0190, 0.0640), ss(-1.15, 0.05, e)); c = mix(c, vec3(0.0070, 0.0820, 0.2050), ss(-0.20, 0.95, e)); c += vec3(0.026, 0.128, 0.205) * ss(0.45, 1.30, e) * (0.75 + 0.25 * ss(1.3, -0.5, abs(x + 0.30)));
  return c * (1.0 + 0.35 * ss(1.5, -0.4, abs(x + 0.30)) * ss(-0.7, 0.9, e)) * (1.0 - 0.62 * uMood); }
vec3 tankWater(float under){ return mix(vec3(0.007, 0.225, 0.285), vec3(0.0010, 0.032, 0.062), ss(0.0, 5.0, under)); }
vec3 seaFog(vec3 c, vec3 P){ vec2 s = soak(P); float dk = uSea.y, l = s.x * uFogK;
  vec3 t = exp(-l * mix(vec3(0.40, 0.125, 0.040), vec3(0.120, 0.044, 0.028), dk));
  return c * t + mix(tankWater(s.y), abyss(P - uEyeP), dk) * (1.0 - exp(-l * mix(0.20, 0.042, dk))); }
// The nets: thrown slantwise from above. Round 1 where there is neither net nor gap.
vec3 nets(vec3 P, float size, float blur){ vec2 q = vec2(P.x + 0.22 * P.y, P.z * 0.9 + 0.62 * P.y) * 0.2 * size; return textureLod(uCaus, q, blur).rgb * 4.0; }
#endif
`;

/** Puts the water into the shaders of what is lit by the stage: nets on it, the way of its light, and how it is when wet. `shines`: more of its own. */
export const soaked =
  (u: SeaUniforms, lite: boolean, shines = '') =>
  (s: THREE.WebGLProgramParametersWithUniforms) => {
    Object.assign(s.uniforms, u);
    s.vertexShader = s.vertexShader.replace('#include <common>', '#include <common>\nvarying vec3 vSeaP; uniform float uUp;').replace('#include <project_vertex>', '#include <project_vertex>\nvSeaP = (modelMatrix * vec4(transformed, 1.0)).xyz; vSeaP.y -= uUp;');
    s.fragmentShader = s.fragmentShader.replace('#include <common>', `#include <common>\nvarying vec3 vSeaP;\n${SEA}`).replace('#include <tonemapping_fragment>', `
      if (uSea.x > 0.5) {
        vec3 wn = inverseTransformDirection(normal, viewMatrix); float b = lineAt(vSeaP.xy).r - vSeaP.y, inn = ss(-0.03, 0.05, b);
        if (inn > 0.0) {
          vec3 net = mix(nets(vSeaP, 1.6, ${lite ? '1.0' : '1.8'}), nets(vSeaP, 2.3, ${lite ? '1.7' : '2.6'}), uSea.y); float face = clamp(0.62 + 0.55 * wn.y + 0.10 * wn.z, 0.05, 1.3);
          vec3 li = mix(vec3(0.72, 0.84, 0.84) + net * 0.24, (vec3(0.120, 0.205, 0.330) + vec3(0.62, 0.70, 0.66) * net * (0.16 + 0.95 * ss(0.62, 1.32, nets(vSeaP + vec3(uSea.z * 0.12, 0.0, 0.0), 0.30, 3.4).g))) * mix(1.12, 0.80, ss(0.6, -0.4, (vSeaP.y / uEyeP.z) / uHalf.y)) * open(vSeaP), uSea.y) * mix(1.0, face * 1.25, uSea.y);
          gl_FragColor.rgb *= mix(vec3(1.0), li, inn); ${shines}
        }
        // Wet: it runs down it in strings, darker and with more shine.
        if (uWetness > 0.0) { float q = vSeaP.x * 9.0, st = 0.5 + 0.5 * sin(q + 2.0 * sin(q * 0.37) + 0.6 * sin(vSeaP.y * 2.0)); float w = uWetness * (1.0 - inn) * ss(1.0 - uWetness * 1.1, 1.25 - uWetness * 1.1, 0.5 + 0.5 * st); gl_FragColor.rgb = gl_FragColor.rgb * (1.0 - 0.22 * w) + vec3(0.9, 1.0, 0.95) * 0.10 * w * ss(0.82, 1.0, st); }
        gl_FragColor.rgb = seaFog(gl_FragColor.rgb, vSeaP);
      }
      #include <tonemapping_fragment>`);
  };

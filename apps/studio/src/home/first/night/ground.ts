// @ts-nocheck From our website's first screen (lib/film/places.ts, checked and tested there with three's types, which OVS does not carry).
import * as THREE from 'three';

/** How much farther than the far corner the edge goes, for it is ragged. */
const BEYOND = 0.35;

/** The ground: the live picture keyed into the hero's box, with what stands over water shown in it. */
export function ground(pic: THREE.Texture, mirror: THREE.Texture) {
  /** Where they begin (0..1 across), how long ago, how strong. */
  const rings = Array.from({ length: 4 }, () => new THREE.Vector3(0, 99, 0));
  let next = 0;
  const material = new THREE.ShaderMaterial({
    depthTest: false,
    depthWrite: false,
    // (Not "transparent": it is drawn first, among the solid things, with a blend of its own.)
    blending: THREE.CustomBlending,
    blendSrc: THREE.OneFactor,
    blendDst: THREE.OneMinusSrcAlphaFactor,
    uniforms: {
      uPic: { value: pic },
      uMirror: { value: mirror },
      uIn: { value: 0 },
      uTime: { value: 0 },
      uFoot: { value: 0.3 },
      uWet: { value: 0 },
      uShade: { value: 0.46 },
      uRes: { value: new THREE.Vector2(1, 1) },
      uFrom: { value: new THREE.Vector2(0.8, 0.2) },
      uRect: { value: new THREE.Vector4(0, 0, 1, 1) },
      uRings: { value: rings },
    },
    vertexShader: 'void main(){ gl_Position = vec4(position.xy, 0.0, 1.0); }',
    fragmentShader: `
      uniform vec3 uRings[${rings.length}]; uniform sampler2D uPic, uMirror; uniform float uIn, uTime, uFoot, uWet, uShade; uniform vec2 uRes, uFrom; uniform vec4 uRect;
      float h(vec2 p){ return fract(sin(dot(p, vec2(41.3, 289.1))) * 43758.5453); }
      float n(vec2 p){ vec2 i = floor(p), f = fract(p); f = f*f*(3.0-2.0*f); return mix(mix(h(i), h(i+vec2(1,0)), f.x), mix(h(i+vec2(0,1)), h(i+vec2(1,1)), f.x), f.y); }
      void main(){
        vec2 s = gl_FragCoord.xy / uRes; vec2 uv = (s - uRect.xy) / uRect.zw;
        if (uv.y < 0.0 || uv.y > 1.0 || uIn <= 0.0) discard;
        float asp = uRes.x / uRes.y * uRect.z / uRect.w;
        vec3 c = texture2D(uPic, uv).rgb;
        if (uWet > 0.0 && uv.y < uFoot) {
          // What stands over the water shows in it, broken by the waves, less the nearer it comes.
          float d = uFoot - uv.y; float k = 0.004 + d * 0.06;
          // Rings go out from the foot of a letter that was struck: flat, as they lie on the water.
          float ring = 0.0;
          for (int i = 0; i < ${rings.length}; i++) { vec3 r = uRings[i]; if (r.y > 2.6) continue;
            float x = length(vec2((uv.x - r.x) * asp, d * 3.6)) - r.y * 0.42; ring += r.z * exp(-r.y * 1.5) * cos(x * 95.0) * exp(-x * x * 420.0); }
          c += vec3(0.62, 0.8, 1.0) * ring * 0.6;
          vec2 q = vec2(uv.x + ring * 0.03 + k * (n(vec2(uv.x * 9.0, uv.y * 46.0 / (0.25 + d) + uTime * 1.3)) - 0.5) * 1.8, uFoot + d * (1.0 + 0.10 * sin(uv.y * 210.0 + uTime * 2.4)));
          vec4 m = texture2D(uMirror, q * uRect.zw + uRect.xy);
          float a = m.a * uWet * smoothstep(0.95, 0.0, d / max(0.05, uFoot)) * (0.70 + 0.30 * n(vec2(uv.x * 30.0, uv.y * 190.0 + uTime * 2.0)));
          c = mix(c, pow(clamp(m.rgb / max(m.a, 0.01), 0.0, 1.0), vec3(1.0 / 2.2)) * 0.8, a);
        }
        // The words are read on it: darker at the foot, most of all at the left where they stand.
        c *= (1.0 - uShade * smoothstep(0.46, 0.0, uv.y) * mix(1.0, 0.72, smoothstep(0.3, 0.7, uv.x)) ) * (1.0 - 0.7 * uShade * smoothstep(0.88, 1.0, uv.y));
        // The key: it spreads from where the words were said; its edge is ragged, as a key being pulled.
        vec2 q = (uv - uFrom) * vec2(asp, 1.0), w = uv * vec2(asp, 1.0);
        float edge = length(q) + 0.16 * (n(w * 7.0) - 0.5) + 0.05 * (n(w * 40.0) - 0.5);
        float r = uIn * (length(vec2(asp, 1.0)) + ${BEYOND.toFixed(2)});
        float a = uIn >= 1.0 ? 1.0 : smoothstep(r, r - 0.012, edge);
        c += vec3(0.62, 0.84, 1.0) * smoothstep(0.03, 0.0, abs(edge - r + 0.01)) * step(uIn, 0.999);
        gl_FragColor = vec4(c * a, a);
      }`,
  });
  const mesh = new THREE.Mesh(new THREE.PlaneGeometry(2, 2), material);
  mesh.frustumCulled = false;
  mesh.renderOrder = -2;
  return {
    mesh,
    material,
    u: material.uniforms,
    ring(x: number, hard: number) {
      rings[next++ % rings.length].set(x, 0, hard);
    },
    go(dt: number) {
      for (const r of rings) r.y += dt;
    },
  };
}

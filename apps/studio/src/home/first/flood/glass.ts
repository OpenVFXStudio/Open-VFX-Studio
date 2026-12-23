// @ts-nocheck From our website's first screen (lib/film/flood/glass.ts, checked and tested there with three's types, which OVS does not carry).
// The picture through the front glass: bent, with the thick bright lip where the water stands against it, milky where the
// whale's flukes push the water, calm and dark where words are read. The last thing that is drawn.
import * as THREE from 'three';
import { SEA, type SeaUniforms } from './sea';

/** So many marks of the hand. */
export const HANDS = 6;

export class Glass {
  readonly scene = new THREE.Scene();
  readonly eye = new THREE.Camera();
  readonly u;
  private readonly mesh: THREE.Mesh<THREE.PlaneGeometry, THREE.ShaderMaterial>;

  constructor(sea: SeaUniforms, picture: THREE.Texture, lite: boolean) {
    this.u = {
      ...sea,
      tScene: { value: picture },
      uRes: { value: new THREE.Vector2(1, 1) },
      uPer: { value: new THREE.Vector2(1, 1) },
      uBack: { value: new THREE.Matrix4() },
      uHand: { value: Array.from({ length: HANDS }, () => new THREE.Vector4()) },
      /** Where the first screen's foot is, and how high it is: shares of the window's height. */
      uHero: { value: new THREE.Vector2(0, 1) },
      /** Where the flukes push, how hard, which way. */
      uWipe: { value: new THREE.Vector4() },
      /** How dark it is under the words: all in all; and at the field, the headline, the top. */
      uShade: { value: 0.62 },
      uInk: { value: new THREE.Vector3() },
    };
    this.mesh = new THREE.Mesh(
      new THREE.PlaneGeometry(2, 2),
      new THREE.ShaderMaterial({
        depthTest: false,
        depthWrite: false,
        uniforms: this.u,
        defines: { HANDS: lite ? 3 : HANDS },
        vertexShader: 'varying vec3 vR; uniform vec3 uEyeP; uniform float uUp; uniform mat4 uBack; void main(){ vec4 f = uBack * vec4(position.xy, 1.0, 1.0); vR = f.xyz / f.w - uEyeP; vR.y -= uUp; gl_Position = vec4(position.xy, 0.0, 1.0); }',
        fragmentShader: `precision highp float; varying vec3 vR; uniform sampler2D tScene; uniform vec2 uRes, uPer, uHero; uniform vec4 uHand[6]; uniform float uShade; uniform vec3 uInk; uniform vec4 uWipe; ${SEA}
        float h2(vec2 p){ p = fract(p * vec2(123.34, 456.21)); p += dot(p, p + 45.32); return fract(p.x * p.y); }
        float vn(vec2 p){ vec2 i = floor(p), f = p - i; f = f*f*(3.0-2.0*f); return mix(mix(h2(i), h2(i+vec2(1,0)), f.x), mix(h2(i+vec2(0,1)), h2(i+vec2(1,1)), f.x), f.y); }
        void main(){
          vec2 uv = gl_FragCoord.xy / uRes; if (uv.y < uHero.x) discard; vec3 G = uEyeP + vR * ((uTank.z - uEyeP.z) / vR.z); vec4 l = lineAt(G.xy); float under = l.r - G.y, t = uSea.z, lx = G.x + uLean.x * (G.y - uLean.y), slope = 0.0, steep = 0.0; float px = 1.0 / (uPer.y * uRes.y); if (uSea.w > 0.01) { slope = (lineOf(lx + 0.05).r - lineOf(lx - 0.05).r) / 0.10; steep = ss(0.8, 2.2, abs(slope)) * uSea.w; under += steep * (0.55 * (vn(G.xy * vec2(3.1, 2.7) + vec2(t * 1.7, -t * 2.2)) - 0.5) + 0.26 * (vn(G.xy * 9.0 + vec2(t * 3.0, t * 2.0)) - 0.5)) * (1.0 + abs(slope) * 0.4); }
          vec2 o = vec2(0.0); vec3 add = vec3(0.0), mul = vec3(1.0); float white = 0.0;
          if (under > -0.3) {
            float real = under / sqrt(1.0 + slope * slope);
            const float W = 0.15;
            if (under > 0.0) {
              // Its own unrest: strong just under the line, little below.
              float near = exp(-under * 1.5) ; vec2 q = G.xy * vec2(2.3, 3.1);
              o += vec2(sin(q.y * 1.7 + t * 2.3 + sin(q.x + t)), cos(q.x * 1.9 - t * 1.9 + sin(q.y * 1.3 - t * 1.4))) * (0.006 + 0.075 * near * (0.35 + 1.3 * uSea.w));
              o.x += clamp(slope, -1.5, 1.5) * 0.16 * near; o.y -= 0.10 * near;
              if (real < W) {
                // The lip is a lens: in it the picture stands on its head, pressed flat.
                float k = 1.0 - real / W; o.y -= k * k * 0.62 + k * 0.10; o.x += slope * k * 0.22;
                mul *= mix(vec3(1.0), vec3(0.60, 0.86, 0.86), ss(0.0, 0.25, k)); add += vec3(0.30, 0.62, 0.56) * 0.50 * ss(0.30, 0.62, k) * ss(1.0, 0.74, k);
                add += vec3(0.80, 1.0, 0.95) * 0.95 * ss(0.10, 0.02, abs(k - 0.66)) * (0.55 + 0.45 * sin(G.x * 1.7 + slope * 5.0 + t * 0.8)); mul *= 1.0 - 0.55 * ss(0.80, 1.0, k); add *= (1.0 - 0.6 * ss(0.85, 1.0, k)) * (1.0 - 0.8 * steep);
              }
              // Air beaten into it.
              float churn = l.g * exp(-under * (0.75 + 0.5 * sin(G.x * 1.1))); white = max(churn, steep * 0.85 * exp(-max(0.0, real) * 3.4)); if (white > 0.01) { vec2 q = G.xy + 0.35 * vec2(vn(G.xy * 1.7 + t), vn(G.yx * 1.9 - t)); float n = 0.40 * vn(q * vec2(3.1, 2.3) + vec2(0.0, -t * 1.2)) + 0.28 * vn(q * vec2(8.3, 6.1) + vec2(t * 0.7, -t * 2.4)) + 0.18 * vn(q * 21.0 + vec2(0.0, -t * 4.0)) + 0.14 * vn(q * 47.0 + vec2(0.0, -t * 7.0)); white = clamp(white, 0.0, 1.0) * ss(0.80 - 0.62 * white, 1.12 - 0.40 * white, n + 0.16); }
              o.y = min(o.y, under * 0.8);
            } else {
              // It climbs the glass a little.
              float k = 1.0 + real / 0.055; if (k > 0.0) { o.y += k * 0.05; mul *= 1.0 - 0.30 * k; }
              mul *= 1.0 - 0.5 * ss(2.2 * px, 0.0, -real);
            }
          }
          if (uSea.x > 0.5) for (int i = 0; i < HANDS; i++) { vec4 k = uHand[i]; vec2 d = G.xy - k.xy; float r = dot(d, d), s = exp(-r * 1.6); o += (k.zw * 0.040 + vec2(-d.y, d.x) * length(k.zw) * 0.05 * sin(r * 5.0 - t * 5.0)) * s * step(0.0, under); }
          float milk = 0.0;
          if (uWipe.z > 0.001) {
            // What the flukes push before them: the picture heaves, and is milky with fine air.
            float w = (G.x - uWipe.x) * uWipe.w; vec2 q = G.xy * 0.42 + vec2(-uWipe.w * t * 0.8, -t * 0.2); q += 0.9 * vec2(sin(q.y * 1.9 + t * 0.9), cos(q.x * 1.7 - t * 0.7));
            float band = exp(-w * w * (w > 0.0 ? 0.22 : 0.045)) * uWipe.z; o += vec2(-uWipe.w * (0.6 + 0.4 * sin(q.y * 2.3 + q.x)), 0.7 * sin(q.x * 2.1 + t)) * band * 0.26;
            mat2 M = mat2(0.80, 0.60, -0.60, 0.80); vec2 m = q * 1.7; float n = 0.0, k = 0.5; for (int i = 0; i < 5; i++) { n += k * vn(m); m = M * m * 2.07 + vec2(t * 0.35, n); k *= 0.5; }
            milk = band * ss(0.30, 0.78, n);
          }
          vec3 c = texture2D(tScene, uv + o * uPer).rgb * mul + add; c = mix(c, vec3(0.22, 0.58, 0.72) * (0.75 + 0.5 * ss(-4.0, 5.0, G.y)), milk * 0.55);
          c = mix(c, mix(vec3(0.08, 0.46, 0.38), vec3(0.62, 0.95, 0.86), ss(0.15, 0.9, white)), white * 0.86);
          // The words are read on it.
          uv.y = (uv.y - uHero.x) / uHero.y; float wet = ss(-0.1, 0.5, under), wide = step(1.0, uRes.x / uRes.y), ink = mix(max(uInk.x, uInk.y), mix(uInk.y, uInk.x, ss(0.42, 0.62, uv.x)), wide);
          float side = mix(max(ss(0.74, 0.50, uv.x), ss(0.27, 0.21, uv.y)), 1.0, wide); { float at = ss(0.36, 0.26, uv.y) * mix(side, ss(0.42, 0.34, uv.x) + ss(0.62, 0.68, uv.x), wide) * wet * ink; float y = max(c.g, c.b); c *= mix(1.0, 0.16 * (1.0 + (y - 0.16) / (y + 0.5)) / max(y, 0.16), at * step(0.16, y)); } c *= 1.0 - wet * (uShade * ink * ss(0.46, 0.0, uv.y) * mix(1.0, 0.72, ss(0.3, 0.7, uv.x)) * mix(0.25 + 0.75 * side, 1.0, wide) + 0.30 * uInk.z * ss(0.86, 1.0, uv.y));
          gl_FragColor = vec4(c, 1.0);
          #include <tonemapping_fragment>
          #include <colorspace_fragment>
          // (Dark blue in eight bits shows its steps; a grain finer than one hides them.)
          gl_FragColor.rgb += (h2(gl_FragCoord.xy + fract(t) * 61.0) + h2(gl_FragCoord.yx + fract(t) * 37.0) - 1.0) / 255.0 * wet;
        }`,
      }),
    );
    this.mesh.frustumCulled = false;
    this.scene.add(this.mesh);
  }

  dispose() {
    this.mesh.geometry.dispose();
    this.mesh.material.dispose();
  }
}

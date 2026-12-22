// The chroma key of a clip in the preview: the render's filters with the same maths (ovs-render compose/key.rs), before
// the clip's effects and colour. crates/ovs-render/tests/cut_parity.rs renders a chart through this file and through
// ffmpeg and compares them.
//
// libavfilter/vf_chromakey.c on yuva444p (BT.601, limited range, as swscale turns RGBA into it): the mean distance of the
// pixel's and its eight neighbours' chroma from the key's, cut at `similarity` and eased over `blend`. Then
// libavfilter/vf_despill.c (mix 0.5, expand 0) on the pixel's own RGB. Both LGPL-2.1-or-later.
//
// Inputs: vUv (0,0 at the top left) into uImage, straight alpha. GLSL ES 1.00, so it runs on WebGL 1 and 2.
precision highp float;

varying vec2 vUv;
uniform sampler2D uImage;
/** One pixel of uImage. */
uniform vec2 uTexel;
/** The key's chroma, 0..255 levels. */
uniform vec2 uKey;
uniform float uSimilarity;
uniform float uBlend;
/** 0 = none, 1 = green, 2 = blue. */
uniform int uSpillOf;
uniform float uSpill;

vec2 chroma(vec3 c) {
  vec3 p = floor(c * 255.0 + 0.5);
  return floor(vec2(dot(p, vec3(-0.148223, -0.290993, 0.439216)), dot(p, vec3(0.439216, -0.367788, -0.071427))) + 128.5);
}

void main() {
  vec4 px = texture2D(uImage, vUv);
  float diff = 0.0;
  for (int y = -1; y <= 1; y++) {
    for (int x = -1; x <= 1; x++) {
      vec2 at = clamp(vUv + vec2(float(x), float(y)) * uTexel, uTexel * 0.5, 1.0 - uTexel * 0.5);
      vec2 d = chroma(texture2D(uImage, at).rgb) - uKey;
      diff += sqrt(dot(d, d) / 130050.0);
    }
  }
  diff /= 9.0;
  float kept = uBlend > 0.0001 ? floor(clamp((diff - uSimilarity) / uBlend, 0.0, 1.0) * 255.0 + 1e-3) / 255.0 : (diff > uSimilarity ? 1.0 : 0.0);
  vec3 c = px.rgb;
  if (uSpillOf == 1) c.g = max(c.g - max(c.g - 0.5 * (c.r + c.b), 0.0) * uSpill, 0.0);
  if (uSpillOf == 2) c.b = max(c.b - max(c.b - 0.5 * (c.r + c.g), 0.0) * uSpill, 0.0);
  gl_FragColor = vec4(c, px.a * kept);
}

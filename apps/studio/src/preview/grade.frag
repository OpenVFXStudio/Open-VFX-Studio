// The preview's colour grade and flash wash, in one fragment shader: the render's filters, in the render's order, with
// the same maths (ovs-render compose/color.rs and compose/chain.rs; spec stage 1 in Open-VFX-Studio-dev,
// docs/superpowers/specs/2026-12-17-effects-keyframes-speed-design.md). levels -> colortemperature -> huesaturation
// -> vibrance -> wheels and curves (one table) -> LUT -> all of these near one colour only -> each wash. crates/ovs-render/tests/color_parity.rs renders a chart through this file and through
// ffmpeg and compares them.
//
// Each step ports the per-pixel arithmetic of an ffmpeg 8.1 filter (LGPL-2.1-or-later), named beside it. The render
// runs them on 8-bit RGBA and each stores whole levels; the steps here work in levels (0..255) and store the same way,
// so the preview lands on the render's levels rather than between them.
//
// Inputs: vUv (0,0 at the top left) into uImage, straight alpha. Alpha passes through untouched. GLSL ES 1.00, so it
// runs on WebGL 1 and 2.
precision highp float;

varying vec2 vUv;
uniform sampler2D uImage;
// The clip's colour block at the frame: exposure in stops (-3..3), the others -1..1 with 0 neutral.
uniform float uExposure;
uniform float uContrast;
uniform float uSaturation;
uniform float uTemperature;
uniform float uVibrance;
// Four washes (flashes) in effect order: colour 0..1 and amount 0..1. More at once come as four (GradedMedia.tsx).
uniform vec3 uWashColor[4];
uniform float uWashAmount[4];
uniform int uWashes;
// The wheels and curves as one table per channel (packages/project/src/grade.ts `gradeTable`), 256x1: 1 to use it.
uniform float uTableOn;
uniform sampler2D uTable;
// The LUT: uLutSize points a side (0: none), blue slices eight in a row, each 16-bit level as a high byte in the upper
// half of the texture and a low byte in the lower half (preview/lut.ts `lutPixels`); and how much of it shows.
uniform float uLutSize;
uniform float uLutStrength;
uniform sampler2D uLut;
// The one colour all of the above is kept to (packages/project/src/pick.ts): how far each colour is from it as a table
// laid out as the LUT, uPickSize points a side (0: no such colour), and what of it counts.
uniform float uPickSize;
uniform sampler2D uPick;
uniform float uPickRange;
uniform float uPickEdge;
uniform float uPickInvert;

// How a filter stores a level: av_clip_uint8 of a float truncates, then clips (a hair over, so a level the maths
// lands on exactly is not lost to float rounding).
vec3 store(vec3 c) {
  return clamp(floor(c + 1e-3), 0.0, 255.0);
}

// A number as the render writes it into the filter text: six decimal places (compose/graph.rs `sec`).
float six(float x) {
  return floor(x * 1e6 + 0.5) * 1e-6;
}

// lrint(255 * x) of x as the render writes it (six places), as colorlevels reads a point: worked in whole numbers,
// since a point often lies near half a level and float rounding would tip it (the six places decide it).
float level6(float x) {
  float m = floor(x * 1e6 + 0.5);
  float mh = floor((m + 0.5) / 1000.0);
  float lo = (m - mh * 1000.0) * 255.0 + 500000.0;
  return floor((mh * 255.0 + floor((lo + 0.5) / 1000.0) + 0.5) / 1000.0);
}

// Exposure and contrast: one line out = a*in + b (a = (1+contrast)*2^exposure, b = 0.5*(1-(1+contrast))), clamped,
// given to `colorlevels` as black and white points cut where the line leaves 0..1, the input points on whole 8-bit
// steps (compose/color.rs `levels_for`). Then libavfilter/vf_colorlevels.c, 8-bit: the points as whole levels
// (lrint), out = (in - imin)*coeff + omin.
vec3 levels(vec3 c) {
  float a = (1.0 + uContrast) * exp2(uExposure);
  float b = 0.5 * (1.0 - (1.0 + uContrast));
  // The input points in whole levels (whole 8-bit steps already), the output points 0..1.
  float i0 = 0.0;
  float i1 = 255.0;
  float omin;
  float omax;
  if (a <= 0.0) {
    omin = clamp(b, 0.0, 1.0);
    omax = omin;
  } else if (a + b <= 0.0) {
    omin = 0.0;
    omax = 0.0;
  } else if (b >= 1.0) {
    omin = 1.0;
    omax = 1.0;
  } else {
    if (b < 0.0) i0 = ceil((-b / a) * 255.0 - 1e-4);
    if (a + b > 1.0) i1 = floor(((1.0 - b) / a) * 255.0 + 1e-4);
    if (i1 <= i0) i1 = min(i0 + 1.0, 255.0);
    omin = clamp(a * (i0 / 255.0) + b, 0.0, 1.0);
    omax = clamp(a * (i1 / 255.0) + b, 0.0, 1.0);
  }
  float o0 = level6(omin);
  float o1 = level6(omax);
  float coeff = (o1 - o0) / (i1 - i0);
  return store((c - i0) * coeff + o0);
}

// libavfilter/vf_colortemperature.c `kelvin2rgb`.
vec3 kelvin2rgb(float k) {
  float kelvin = k / 100.0;
  vec3 rgb;
  if (kelvin <= 66.0) {
    rgb.r = 1.0;
    rgb.g = clamp(0.39008157876901960784 * log(kelvin) - 0.63184144378862745098, 0.0, 1.0);
  } else {
    float t = max(kelvin - 60.0, 0.0);
    rgb.r = clamp(1.29293618606274509804 * pow(t, -0.1332047592), 0.0, 1.0);
    rgb.g = clamp(1.12989086089529411765 * pow(t, -0.0755148492), 0.0, 1.0);
  }
  if (kelvin >= 66.0) rgb.b = 1.0;
  else if (kelvin <= 19.0) rgb.b = 0.0;
  else rgb.b = clamp(0.54320678911019607843 * log(kelvin - 10.0) - 1.19625408914, 0.0, 1.0);
  return rgb;
}

// Temperature: warm (t > 0) mixes t of 3500 K, cool (t < 0) -t of 12000 K (compose/color.rs `temperature_params`).
// libavfilter/vf_colortemperature.c with pl=0 (lightness not kept): out = lerp(c, c*kelvin2rgb(K), mix).
vec3 temperature(vec3 c) {
  float k = uTemperature > 0.0 ? 3500.0 : 12000.0;
  float mixed = six(min(abs(uTemperature), 1.0));
  vec3 n = c * kelvin2rgb(k);
  return store(c + (n - c) * mixed);
}

// Saturation: libavfilter/vf_huesaturation.c at strength=100 with every colour (its integer path), hue 0 and its
// default weights .333/.334/.333: a matrix in 1/65536 steps (lrintf), each output its row's sum shifted down 16 bits.
// That is out = m + (c - m)*(1 + S), m the weighted mean.
vec3 saturation(vec3 c) {
  float sat = 1.0 + clamp(six(uSaturation), -1.0, 1.0);
  float s = 1.0 - sat;
  vec3 w = s * vec3(0.333, 0.334, 0.333);
  vec3 off = floor(w * 65536.0 + 0.5);
  vec3 diag = floor((w + sat) * 65536.0 + 0.5);
  vec3 o;
  o.r = floor((c.r * diag.r + c.g * off.g + c.b * off.b) / 65536.0);
  o.g = floor((c.r * off.r + c.g * diag.g + c.b * off.b) / 65536.0);
  o.b = floor((c.r * off.r + c.g * off.g + c.b * diag.b) / 65536.0);
  return clamp(o, 0.0, 255.0);
}

// Vibrance: libavfilter/vf_vibrance.c (8-bit packed) with its defaults: balance 1, luma coefficients
// .212656/.715158/.072186, alternate off.
vec3 vibrance(vec3 c255) {
  vec3 c = c255 * (1.0 / 255.0);
  float intensity = clamp(six(uVibrance), -2.0, 2.0);
  // alternate off: -FFSIGN(intensity), FFSIGN being 1 above 0 and -1 otherwise.
  float sg = intensity > 0.0 ? -1.0 : 1.0;
  float colorSaturation = max(c.r, max(c.g, c.b)) - min(c.r, min(c.g, c.b));
  float luma = dot(c, vec3(0.212656, 0.715158, 0.072186));
  float k = 1.0 + intensity * (1.0 - sg * colorSaturation);
  return store((luma + (c - luma) * k) * 255.0);
}

// A wash: libavfilter/vf_drawbox.c on packed RGBA without replace: (1 - alpha)*c + alpha*colour, alpha the 8-bit alpha
// libavutil/parseutils.c `av_parse_color` makes of "@amount" (255*amount, truncated). Alpha is left as it is.
vec3 wash(vec3 c, vec3 color, float amount) {
  float alpha = floor(six(clamp(amount, 0.0, 1.0)) * 255.0 + 1e-3) / 255.0;
  return store((1.0 - alpha) * c + alpha * floor(color * 255.0 + 0.5));
}

// The table: `lutrgb` with the same arithmetic (compose/grade.rs).
vec3 table(vec3 c) {
  vec3 at = (c + 0.5) / 256.0;
  return floor(vec3(texture2D(uTable, vec2(at.r, 0.5)).r, texture2D(uTable, vec2(at.g, 0.5)).g, texture2D(uTable, vec2(at.b, 0.5)).b) * 255.0 + 0.5);
}

// One point of a table of n points a side, 0..1.
vec3 lutPoint(sampler2D tex, float n, vec3 p) {
  vec2 size = vec2(n * 8.0, n * ceil(n / 8.0) * 2.0);
  vec2 at = vec2(mod(p.b, 8.0) * n + p.r + 0.5, floor(p.b / 8.0) * n + p.g + 0.5);
  vec3 hi = floor(texture2D(tex, at / size).rgb * 255.0 + 0.5);
  vec3 lo = floor(texture2D(tex, (at + vec2(0.0, size.y * 0.5)) / size).rgb * 255.0 + 0.5);
  return (hi * 256.0 + lo) / 65535.0;
}

// libavfilter/vf_lut3d.c `interp_tetrahedral`: the four corners of the cell around the colour, the channel that is
// furthest in stepped first.
vec3 through(sampler2D tex, float size, vec3 c) {
  vec3 at = c * ((size - 1.0) / 255.0);
  vec3 p = min(floor(at + 1e-5), size - 1.0);
  vec3 n = min(p + 1.0, size - 1.0);
  vec3 d = max(at - p, 0.0);
  vec3 a;
  vec3 b;
  float hi;
  float mid;
  float lo;
  if (d.r > d.g) {
    if (d.g > d.b) {
      a = vec3(n.r, p.g, p.b); b = vec3(n.r, n.g, p.b); hi = d.r; mid = d.g; lo = d.b;
    } else if (d.r > d.b) {
      a = vec3(n.r, p.g, p.b); b = vec3(n.r, p.g, n.b); hi = d.r; mid = d.b; lo = d.g;
    } else {
      a = vec3(p.r, p.g, n.b); b = vec3(n.r, p.g, n.b); hi = d.b; mid = d.r; lo = d.g;
    }
  } else {
    if (d.b > d.g) {
      a = vec3(p.r, p.g, n.b); b = vec3(p.r, n.g, n.b); hi = d.b; mid = d.g; lo = d.r;
    } else if (d.b > d.r) {
      a = vec3(p.r, n.g, p.b); b = vec3(p.r, n.g, n.b); hi = d.g; mid = d.b; lo = d.r;
    } else {
      a = vec3(p.r, n.g, p.b); b = vec3(n.r, n.g, p.b); hi = d.g; mid = d.r; lo = d.b;
    }
  }
  vec3 v = (1.0 - hi) * lutPoint(tex, size, p) + (hi - mid) * lutPoint(tex, size, a) + (mid - lo) * lutPoint(tex, size, b) + lo * lutPoint(tex, size, n);
  return clamp(floor(v * 255.0 + 0.5 + 1e-4), 0.0, 255.0);
}

// The LUT. Below full strength the picture and the LUT's are each scaled to whole levels and added.
vec3 lut(vec3 c) {
  vec3 o = through(uLut, uLutSize, c);
  float s = six(clamp(uLutStrength, 0.0, 1.0));
  if (s >= 1.0) return o;
  return min(floor(c * six(1.0 - s) + 0.5 + 1e-4) + floor(o * s + 0.5 + 1e-4), 255.0);
}

// One colour only: the graded colour over the picture's own by how near that is to the picked one: the table by
// `lut3d`, its share by `lutrgb` (pick.ts `pickLevel`, compose/pick.rs), then libavfilter/vf_maskedmerge.c in 8 bits.
vec3 picked(vec3 own, vec3 c) {
  float d = through(uPick, uPickSize, own).r;
  float far = (uPickRange + uPickEdge) * 255.0;
  float on = d <= far + 1e-3 ? 255.0 : 0.0;
  if (uPickEdge > 0.0) on = floor(clamp((far - d) / (uPickEdge * 255.0), 0.0, 1.0) * 255.0 + 0.5 + 1e-3);
  if (uPickInvert > 0.5) on = 255.0 - on;
  return own + floor((on * (c - own) + 128.0) / 256.0);
}

void main() {
  vec4 px = texture2D(uImage, vUv);
  vec3 own = floor(px.rgb * 255.0 + 0.5);
  vec3 c = own;
  // A filter the render leaves out (its value neutral) is skipped here too.
  if (uExposure != 0.0 || uContrast != 0.0) c = levels(c);
  if (uTemperature != 0.0) c = temperature(c);
  if (uSaturation != 0.0) c = saturation(c);
  if (uVibrance != 0.0) c = vibrance(c);
  if (uTableOn > 0.5) c = table(c);
  if (uLutSize > 1.5 && uLutStrength > 0.0) c = lut(c);
  if (uPickSize > 1.5) c = picked(own, c);
  for (int i = 0; i < 4; i++) {
    if (i >= uWashes) break;
    c = wash(c, uWashColor[i], uWashAmount[i]);
  }
  gl_FragColor = vec4(c / 255.0, px.a);
}

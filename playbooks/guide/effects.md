<!-- ovs-guide: {"title":"Effect pages","about":"Effects you write as HTML pages that change a clip's picture on every frame (a glow, a colour look, a distortion): the header and its settings, the shader form (ovs.shader and its uniforms) and the free form (ovs.input, ovs.output, onFrame), keys on settings, the built-in pages as examples, a page as a transition between two clips, keeping one for every project, and where errors show."} -->
# Effect pages

Use this when the user wants a clip to look different in a way the built-in looks (`shake`, `zoomPunch`, `pushIn`,
`flash`: `get_guide("keyframes-looks")`) do not give: a glow, a colour look, a glitch, film grain, a ripple, a
pixelation, an outline. An **effect page** is an HTML page that gets the clip's picture on every frame and draws the
changed picture. It goes on clips of video or images (not scenes, captions or sound). Agent-written pages need no
approval.

The loop: **find** (`list_effects`: OVS's built-in pages, kept ones, the project's), **write** (`write_effect`),
**add** (`add_effect`), **check** (`get_frame` at a few moments inside the clip), **tune** (`set_effect`,
`set_keys`), and **keep** it if the user will want it again (`keep_effect`).

## The tools

- `list_effects()` lists the pages: `builtin` (glitch, chromatic-aberration, vignette, film-grain), `kept` and
  `project`, each with `use` (what `add_effect` takes), title, about and settings. `list_effects({name: "builtin:vignette"})`
  gives a page's source: read one of the built-ins before writing your own.
- A `project` page that is an unchanged copy of a built-in or kept one carries `copyOf`, that one's `use`
  (`effects/vignette.html` with `copyOf: "builtin:vignette"`): the same page, so adding either name puts the same file
  on the clip. Once the project's copy is edited (by `write_effect` or by hand), `copyOf` goes and it is a page of
  its own. The user's Add effect list shows such a copy only under its source.
- `write_effect({path, source})` writes the page and only the page: `effects/<name>.html` (a bare name `glow` is
  `effects/glow.html`) or `effects/<name>/index.html`. Keep everything the effect needs inside that one page. The header
  is checked first. Writing a page that clips already use changes them (the preview reloads it). It answers
  `{path, version, next}`.
- `add_effect({item, effect})` with `effect` `builtin:<name>`, `kept:<id>` or `effects/<name>.html`. A built-in or kept
  page is copied into the project's `effects/` first (`builtin:vignette` becomes `effects/vignette.html`; a copy of
  other bytes under a taken name gets `-2`). `settings` (optional) sets some of the page's settings; the rest take
  the header's defaults. It answers `{effect: id, path}`.
- `set_effect({item, id, settings?, on?, index?})` changes settings (checked against the header: a number outside its
  range, a colour that is not `#rrggbb`, a choice not in its options are refused with what it takes), switches it off
  or on, and moves it in the list. A number you give replaces that setting's keys.
- `set_keys({item, property: "effects.<id>.<setting>", keys})` makes a **number** setting change over time, with keys
  in timeline seconds like every clip key (they follow the footage through trims and speed). Colour, toggle and choice
  settings do not take keys, nor do the built-in looks' settings.
- `remove_effect({item, id})` takes it off (the file stays in `effects/`).
- `keep_effect({path})` keeps a project page for every project: it shows in `list_effects` as `kept:<id>` and in the
  user's Add effect list. Only the user removes kept effects.

## The header

The page's **first line** is its header, one line of JSON in a comment:

```html
<!-- ovs-effect: {"title": "Glow", "about": "A soft light around the bright parts.", "settings": [{"name": "amount", "kind": "number", "min": 0, "max": 2, "default": 0.6, "step": 0.01, "label": "Amount"}, {"name": "tint", "kind": "color", "default": "#ffd080", "label": "Tint"}], "i18n": {"es": {"title": "Resplandor", "about": "Una luz suave alrededor de las partes brillantes.", "labels": {"amount": "Cantidad", "tint": "Tinte"}}}} -->
```

- `title` (up to 80 characters) and `about` are what the user sees in the Add effect list; `i18n` gives them (and the
  settings' labels) in other languages by tag (`ko`, `ja`, `pt-BR`): add at least the user's.
- `settings` is a list, in the order the user sees them:
  - `{"name", "kind": "number", "min", "max", "default", "step"?, "label"?}`: the only kind that takes keys;
  - `{"name", "kind": "color", "default": "#rrggbb", "label"?}`;
  - `{"name", "kind": "toggle", "default": true | false, "label"?}`;
  - `{"name", "kind": "choice", "options": ["soft", "hard"], "default": "soft", "label"?}`.
- Names are 1-40 letters, digits and `_` (not starting with a digit), each once, and become GLSL names: not starting
  `ovs_`, `gl_` or `GL_`, no `__`, and not a GLSL word or built-in (`input`, `filter`, `length`, `step`, `mix`,
  `smooth`, `sample`, `main`, ...). The refusal says which.
- `"alpha": true` says the page makes transparency of its own (a cut-out, a dissolve); leave it out otherwise.

## The shader form (write this first)

Most effects are one fragment shader: GLSL that runs on every pixel. It is the fastest form and exact in the render.

```html
<!-- ovs-effect: {"title": "Warm", "about": "Warms the colours.", "settings": [{"name": "amount", "kind": "number", "min": 0, "max": 1, "default": 0.5}]} -->
<!doctype html>
<html><head><meta charset="utf-8"></head><body>
<script>
ovs.shader({glsl: `
void main() {
  vec4 c = texture(ovs_input, ovs_uv);
  ovs_color = vec4(c.rgb * vec3(1.0 + 0.2 * amount, 1.0, 1.0 - 0.2 * amount), c.a);
}
`})
</script>
</body></html>
```

- Call `ovs.shader({glsl})` once, while the page loads. It takes `{glsl}` only: the settings come from the header,
  never from `ovs.shader`.
- The GLSL is GLSL ES 3.00 with `void main()` writing `ovs_color`. OVS puts this before it, so **leave every line of it
  out** (a `#version` line is refused, and declaring one of these names again does not compile):
  `#version 300 es`, `precision highp float;` (and `int`, `sampler2D`), `uniform sampler2D ovs_input;` (the picture),
  `uniform vec2 ovs_size;` (its size in pixels), `uniform float ovs_scale;` (pixels here per pixel of the project: see
  below), `uniform vec4 ovs_picture;` (where the clip's own picture lies in the frame: see below),
  `uniform float ovs_time;` (seconds from the clip's first frame),
  `uniform float ovs_frame;` (frames from the clip's first frame), `in vec2 ovs_uv;` (where this pixel is: (0, 0) is
  the top left, (1, 1) the bottom right), `out vec4 ovs_color;`, and one uniform per setting: a number is a `float`,
  a toggle a `bool`, a colour a `vec3` (each part 0 to 1), a choice an `int` (the index of the option).
- Colours are straight (not premultiplied) alpha: keep `c.a` unless the effect changes transparency.
- One pixel is `1.0 / ovs_size` in `ovs_uv`. Randomness must depend only on its inputs (the built-in `glitch` and
  `film-grain` hash the pixel, the band and `ovs_frame`), so a frame draws the same picture every time.
- **Lengths in pixels are the project's.** A render smaller than the project (a 4K project rendered at 720p) draws a
  page smaller, at the size the clip shows at, so it costs what the output costs; `ovs_size` is then that smaller size
  and `ovs_scale` (`ovs.scale` in the free form) the pixels there per pixel of the project, below 1 (1 in the
  preview, in `get_frame` and at full size). Multiply a length given in pixels by it: `amount * ovs_scale / ovs_size`
  in `ovs_uv` (the built-in `chromatic-aberration` does). Only a page that reads `ovs_scale`, or never works in
  pixels (no `ovs_size`, `texelFetch`, `textureSize`, `gl_FragCoord` or canvas drawing) and loads no script OVS cannot
  read with it (a single-file page's own `<script src>` or import, one from outside a folder page's folder or the
  internet, `import()` of a value, `eval`; the scene libraries are fine), is drawn smaller; any other page is drawn at
  the project's size, so it looks as it always did (the render is slower).
- **The picture may not fill the frame.** A clip of another shape than the project (a portrait clip in a landscape
  project, a 4:3 one in 16:9) lies in the middle of the frame with transparent margins around it. `ovs_picture` says
  where: x, y, width and height in `ovs_uv` ((0, 0, 1, 1) when it fills the frame). An effect that works by place in
  the picture (a vignette, an edge glow, a frame around it) reads it, so it follows the picture and not the frame:
  `vec2 p = (ovs_uv - ovs_picture.xy) / ovs_picture.zw;` is (0, 0) at the picture's top left and (1, 1) at its bottom
  right (the built-in `vignette` does). The preview and the render give the same numbers.

## The free form

When a shader cannot do it (text, shapes drawn with canvas, a library), draw into `ovs.output` yourself:

```html
<!-- ovs-effect: {"title": "Frame label", "about": "Writes the clip's time in a corner.", "settings": [{"name": "size", "kind": "number", "min": 10, "max": 120, "default": 40}]} -->
<!doctype html>
<html><head><meta charset="utf-8"></head><body>
<script>
const ctx = ovs.output.getContext('2d')
ovs.onFrame(() => {
  ctx.clearRect(0, 0, ovs.output.width, ovs.output.height)
  ctx.drawImage(ovs.input, 0, 0)
  ctx.font = `${ovs.props.size}px sans-serif`
  ctx.fillStyle = 'white'
  ctx.fillText(ovs.time.toFixed(2), 40, ovs.output.height - 40)
})
</script>
</body></html>
```

- `ovs.input` is the clip's picture at this frame (an `ImageBitmap`: `drawImage` it, or upload it to WebGL);
  `ovs.output` is the canvas OVS reads back, at the project's size (or smaller, for a page that reads `ovs.scale`: see
  the shader form) (2D, or WebGL with `preserveDrawingBuffer: true`); `ovs.props` the settings at this frame (keys
  worked out, defaults filled in); `ovs.frame` and `ovs.time` count from the clip's first frame; `ovs.sourceFrame` is
  the clip's key time there (a frame of its footage); `ovs.picture` is where the clip's own picture lies in
  `ovs.output` (`{x, y, w, h}` in its pixels; the whole canvas when the picture fills the frame). The animation kit of HTML scenes is there too
  (`get_guide("animation-kit")`), and `ovs.hold()` for something that loads (`get_guide("scenes-html")`).
- **Draw in `ovs.onFrame`.** OVS jumps the page's clock straight to each frame it needs (the render may start in the
  middle of a clip), and timers run up to that time first: a short `setInterval` with a long jump can fire more than
  100,000 times in one step, and the frame then fails. Animate from `ovs.frame` and `ovs.time`, not from timers.
- `Date.now()` and `performance.now()` do not move inside `onFrame`: never busy-wait (a loop waiting for time to pass
  never ends, and the page is stopped). Free-form steps are 8-bit, so a very faint transparent edge can move by a
  level; shader-only chains are exact.

## A pure function of its frame

The same frame, props and picture always draw the same picture: the preview and the render each ask for frames in
their own order, and a render may draw any frame alone. `Math.random` starts again from the frame number on every
frame; state kept from one frame to the next is not supported (an effect that reads other frames cannot be written).

## A transition page

A transition you write is an effect page too, with two settings OVS sets itself on every frame: a number `progress` (0 to
1, how far the transition has come) and a choice `side` (`from` or `to`). While the transition plays, the clip before the
cut goes through the page as `from` (0 in a shader) and the one after it as `to` (1), each alone; then the second picture
is laid over the first. So `to` starts transparent and ends whole, and what it leaves transparent shows `from`.

```html
<!-- ovs-effect: {"title": "Iris", "about": "The next picture opens from the middle.", "alpha": true, "settings": [{"name": "progress", "kind": "number", "min": 0, "max": 1, "default": 0.5}, {"name": "side", "kind": "choice", "options": ["from", "to"], "default": "to"}, {"name": "softness", "kind": "number", "min": 0, "max": 0.5, "default": 0.05, "label": "Softness"}], "i18n": {"es": {"title": "Iris", "about": "La imagen siguiente se abre desde el centro.", "labels": {"softness": "Suavidad"}}}} -->
<!doctype html>
<html><head><meta charset="utf-8"></head><body>
<script>
ovs.shader({glsl: `
void main() {
  vec4 c = texture(ovs_input, ovs_uv);
  if (side == 0) { ovs_color = c; return; }
  vec2 p = (ovs_uv - 0.5) * vec2(ovs_size.x / ovs_size.y, 1.0);
  float r = progress * (length(vec2(ovs_size.x / ovs_size.y, 1.0)) * 0.5 + softness);
  ovs_color = vec4(c.rgb, c.a * (1.0 - smoothstep(r - softness, r + 0.001, length(p))));
}
`})
</script>
</body></html>
```

- `write_effect` it, then `set_transition({items, kind: "effects/iris.html", lengthSec, settings: {softness: 0.1}})`. Give
  only its own settings: `progress` and `side` are refused, and there are no keys (shape the movement in the page:
  `smoothstep(0.0, 1.0, progress)`).
- Check three frames: near the start (almost all `from`), the middle, near the end (almost all `to`). `progress` is
  never quite 0 or 1, so make both ends whole pictures or the cut to the plain clip jumps.
- A page never sees both pictures at once. The clip's own effect pages come before it, its colour, crop, place and scale
  after.

### On a scene

A transition page draws clips only. Into a scene it is a dissolve; out of a scene, the scene stands as it is under the clip
that comes in. The built-in kinds do scenes too. For the page's own look between scenes, leave the cut hard and lay the first
picture over the second:

1. `save_frame` the last frame before the cut, and `add_clip` that picture on a video track above, from the cut on, as long as
   the transition.
2. `add_effect` the page on it with `side: "from"`, and `set_keys` its `progress` from 0 to 1 (here they are ordinary settings).
3. The page must leave what it takes away transparent, so the scene below shows, moving. Check three frames.

## Where it acts on the clip

The page gets the clip's picture at the size it draws (the project's, or smaller: see the shader form), fitted inside
the frame and centred (transparent around it),
with the clip's speed and mask applied. Then: the clip's effect pages in list order (each gets the one before it's
picture) → flip → crop → colour grade → the flash look → the clip's place, scale and opacity. So a page on a masked
clip works on the cut-out subject, and a crop cuts the effect's picture too.

## Check, and errors

`get_frame` at the start, the middle and the end of the clip (and where a keyed setting peaks). A page that throws,
whose shader does not compile, or that never answers fails the render and `get_frame` with an `EffectError` that names
the page and the frame; a page missing from `effects/` stops a render before it starts. The user's preview is gentler:
it shows the clip without that effect and a badge on it with the message. Fix the page with `write_effect` and look
again.

## Examples

The built-in pages are short, commented shader-form pages: read them with `list_effects({name: "builtin:vignette"})`
(darkens the picture's corners, following `ovs_picture`; a colour setting as `vec3`), `builtin:glitch` (bands shoved sideways, re-rolled `speed` times a
second), `builtin:chromatic-aberration` (red and blue pulled apart along an angle, using `ovs_size`) and
`builtin:film-grain` (noise new on every frame, a toggle as `bool`). To change a built-in for this project, `add_effect`
it (it is copied to `effects/`), then `write_effect` that path.

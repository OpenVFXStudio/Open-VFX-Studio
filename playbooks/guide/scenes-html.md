<!-- ovs-guide: {"title":"HTML scenes","about":"Writing a scene as a web page (the default): how OVS seeks it, window.ovs, libraries by name, the internet, folder scenes, data that loads, what cannot be exact."} -->
# HTML scenes

**Before the first scene of an animation, ask.** When the user asked for an animation, an intro or a clip without
saying how ("motion graphics", "with code" or "a title animation" say code; "AI video", "realistic" or "with a video
model" say a video model) and the project's style does not say, stop here: ask the user in your chat reply whether to
make it as code (a scene), with a video model, or both (the model's clip with text written as code on top), with your
suggestion and why, and wait for the answer. Words to show on screen do not decide it. Titles, lower thirds, captions
and charts the user asked for as such, and changes to a scene that exists, need no question.

A scene is a self-contained piece of motion graphics (a title, lower third, chart, caption style, 3D shot, transition)
that OVS renders frame by frame, transparent by default, so it sits on a video track above footage. Video and audio
stay on the timeline, not inside scenes. Start from the closest example (`get_scene_example`), then work in the loop:
`write_scene`, `add_scene`, `get_frame` at the start (+0.1 s), the middle and the end (−0.1 s), fix, look again. A scene
file you change with your own file tools shows too (the preview reloads it and the next render draws it again).

An HTML scene is an ordinary web page: `scenes/<name>.html`, or a folder `scenes/<name>/` with an `index.html` and its
own files (`style.css`, `main.js`, images) next to it, placed with `add_scene({src: "scenes/<name>"})`. Write each file
with `write_scene("<name>/style.css", …)`. Lay it out at the project size (`ovs.width` × `ovs.height`, usually
1920×1080); keep the page background transparent unless the scene is full-frame.

Animate the way you would on the web; OVS makes it seek by itself:
- **CSS** `@keyframes` animations and transitions, and the **Web Animations API** (`el.animate(…)`): OVS sets each to
  the frame's time. OVS drives their time, so a scene's own `playbackRate`, `reverse()`, `finish()`, `pause()` or
  `currentTime` is overridden, and `animation.finished`, `onfinish` and awaiting Motion's `animate()` never resolve in
  a scene: run what comes next from scene time (`ovs.onFrame` and the frame number), not from the end of an animation.
  Removing a class or calling `cancel()` does stop an animation.
- **JavaScript time**: `requestAnimationFrame` loops, `setTimeout`/`setInterval`, `performance.now()`, `Date.now()` run
  on the scene's clock, which OVS moves one frame at a time; `Math.random()` is seeded. So a three.js loop, anime.js
  or Motion plays the same on every render, in any order.
- **Per frame**: `ovs.onFrame((frame) => { … })` runs each time OVS shows a frame; compute everything from `frame`
  (or `ovs.time`, in seconds) with the kit (`get_guide("animation-kit")`). Use seconds × `ovs.fps` for timings, so the scene plays the same at
  any frame rate.

`window.ovs` in every HTML scene: `frame`, `time` (seconds), `fps`, `width`, `height`, `durationInFrames`, `props` (from
`add_scene(props)`; read them in `onFrame`, they can change), `onFrame(cb)`, `hold(label)` (returns a release
function: the frame waits until you call it), `asset("media/logo.png")` (a project file's URL), and the kit.

Libraries with nothing to install, imported by name in a module script: `three`, `d3`, `lottie-web`, `animejs`,
`motion`, e.g. `<script type="module">import * as THREE from 'three'</script>`. Anything else loads from a CDN over
https (`https://cdn.jsdelivr.net/npm/<package>/+esm`); `fetch` from the web needs a host that allows it (CORS), images
and fonts do not. Web fonts work (`<link href="https://fonts.googleapis.com/css2?family=…">`): the frame waits for
fonts and images. The internet is https only, and never the user's machine or local network.

<!-- example:lower-third.html -->
```html
<!doctype html>
<html>
<head>
<style>
  html, body { margin: 0; width: 100%; height: 100%; background: transparent; overflow: hidden; font-family: "Segoe UI", Arial, sans-serif }
  #lt { position: absolute; left: 120px; bottom: 140px }
  .bar { height: 8px; width: 520px; background: #e8383d; transform-origin: left; animation: grow .5s cubic-bezier(.2, .8, .2, 1) both }
  .name { margin-top: 14px; font-size: 64px; font-weight: 700; color: #fff; animation: up .5s ease-out .15s both }
  .role { font-size: 36px; color: #f1f1f1; animation: up .5s ease-out .3s both }
  @keyframes grow { from { transform: scaleX(0) } to { transform: scaleX(1) } }
  @keyframes up { from { opacity: 0; transform: translateY(24px) } to { opacity: 1; transform: none } }
</style>
</head>
<body>
<div id="lt"><div class="bar"></div><div class="name" id="name"></div><div class="role" id="role"></div></div>
<script>
  const lt = document.getElementById('lt')
  ovs.onFrame((frame) => {
    document.getElementById('name').textContent = ovs.props.name ?? 'Jamie Park'
    document.getElementById('role').textContent = ovs.props.role ?? 'Director of Photography'
    // Out in the last half second, whatever the scene's length.
    const out = ovs.interpolate(frame, [ovs.durationInFrames - ovs.fps * 0.5, ovs.durationInFrames], [0, 1])
    lt.style.opacity = String(1 - out)
  })
</script>
</body>
</html>
```

Use it: `write_scene("lower-third.html", <the code>)`, then `add_scene({ src: "scenes/lower-third.html", track: <a video
track above the footage>, startSec: 2, durationSec: 4, props: { name: "Jamie Park" } })`, then `get_frame` at 2.1 s,
4 s and 5.9 s. Tracks later in `get_timeline` draw on top; `add_track({kind: "video"})` makes one
in front of every picture and behind the captions.

What OVS cannot make exact: `<video>`/`<audio>` in a scene (use the timeline), Web Workers, and data that changes
between loads. A page that defines `window.__ovs` itself takes over seeking and gets none of the above.

**Data that loads.** Take a hold when the page starts (`const release = ovs.hold('data')`), fetch, build the scene, then
call `release()`; animate from `ovs.onFrame` (or start CSS/Web Animations) only after that. OVS waits for holds before
it shows a frame, so every frame, and every render page, starts from the same data.

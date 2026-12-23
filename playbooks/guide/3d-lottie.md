<!-- ovs-guide: {"title":"3D and Lottie","about":"three.js scenes (renderer settings, lights, a loop on the scene clock, add-ons) and Lottie animations (lottie-web, frame-exact with goToAndStop), with nothing installed."} -->
# 3D and Lottie

Both are HTML scenes (see `get_guide("scenes-html")`). Examples: `product-spin-3d.html`, `lottie-sticker.html`.

**three.js.** `<script type="module">import * as THREE from 'three'</script>`, nothing to install.
- Renderer: `new THREE.WebGLRenderer({ antialias: true, alpha: true, preserveDrawingBuffer: true })`,
  `setClearColor(0x000000, 0)` for a transparent background, `setSize(innerWidth, innerHeight)`.
- Animate in an ordinary `requestAnimationFrame` loop driven by its timestamp (`now / 1000` seconds): OVS runs it on the
  scene's clock, one frame at a time, so every render is the same. Derive motion from time, not from counting calls.
- Light it (a hemisphere light plus a key light) and use `MeshStandardMaterial`; a soft dark circle under an object
  grounds it. Keep geometry modest: every frame is drawn on the user's GPU.
- Add-ons (`OrbitControls`, loaders such as `GLTFLoader`) are not in OVS's build: load them from a CDN over https
  by their plain file URL (`https://cdn.jsdelivr.net/npm/three@0.187.0/examples/jsm/loaders/GLTFLoader.js`; not `+esm`, which
  would bring a second copy of three: the plain file imports `three`, which OVS maps to its own), or in a React scene install
  three with `install_scene_package("three", "0.187.0")` (the user is asked, unless they let agents install without asking) and import `three/addons/...`. Load a model file from the project with
  `ovs.asset("media/product.glb")` inside a hold (`ovs.hold`) that you release once it has loaded.

**Lottie.** `import lottie from 'lottie-web'`, nothing to install. Load the animation with `autoplay: false` and show
each frame exactly: `ovs.onFrame(() => anim.goToAndStop(ovs.time * 1000, false))`. Get the JSON from the project
(`fetch(ovs.asset('media/sticker.json'))` inside a hold) or put it inline. The SVG renderer is the default; it scales
cleanly to any size.

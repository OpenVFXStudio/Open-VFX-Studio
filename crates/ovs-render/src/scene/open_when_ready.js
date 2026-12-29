// Opens a scene's page only as fast as what it is made of arrives. A browser runs a page's script as soon as it reads it,
// whether the fonts and the pictures above it are there or not: a scene that measured its text or a picture as it opened
// took another font's size, or none, now and then, and kept it. In the preview that showed, in a render mostly not: the
// same page, two outcomes. Here the page is written piece by piece, and each of its scripts, and its end, waits until the
// fonts and pictures of all that stands before it are there. The preview and the render open every page through this.
function ovsOpenWhenReady(html) {
  var LONGEST = 10000 // what does not come: the page goes on without it, as a browser would
  var STUCK = 5000 // a piece that ends where no script can run (inside a template): the rest is written as it is
  var W = window, D = document, later = W.setTimeout.bind(W), end = 0, at = -1, over = false, watch = 0, opened
  W.__ovsOpened = new Promise(function (r) { opened = r })
  // Opening the page anew takes the listeners of this one away: what the studio says meanwhile is said again.
  var kept = []
  W.addEventListener('message', function (e) { if (kept) kept.push(e) })

  // Cut before every script; what a comment, a style or a text field holds is no script.
  var parts = [], from = 0, m
  var tags = /<\!--[\s\S]*?-->|<(script|style|textarea|title|template|noscript|iframe|xmp)\b[^>]*>[\s\S]*?<\/\1\s*>/gi
  while ((m = tags.exec(html))) if (/^script$/i.test(m[1] || '')) { parts.push(html.slice(from, m.index)); from = m.index }
  parts.push(html.slice(from))

  // Every letter the page holds, also one written as \uXXXX, and plain Latin: a big family comes in slices of letters.
  var letters = {}
  for (var c = 32; c < 127; c++) letters[c] = 1
  Array.from(html).forEach(function (s) { letters[s.codePointAt(0)] = 1 })
  html.replace(/\\u\{?([0-9a-f]{4,6})/gi, function (_, h) { letters[parseInt(h, 16)] = 1 })
  letters = Object.keys(letters).map(Number)
  var holds = function (range) {
    return String(range || 'U+0-10FFFF').split(',').some(function (part) {
      var r = /u\+([0-9a-f?]+)(?:-([0-9a-f]+))?/i.exec(part)
      if (!r) return true
      var a = parseInt(r[1].replace(/\?/g, '0'), 16), b = parseInt(r[2] || r[1].replace(/\?/g, 'f'), 16)
      return letters.some(function (n) { return n >= a && n <= b })
    })
  }
  // The families the page uses: named somewhere beside their own rule, or by a style sheet on an element.
  var said = html.replace(/@font-face\s*\{[^}]*\}/gi, '').toLowerCase()
  var bare = function (f) { return f.trim().replace(/^["']|["']$/g, '').toLowerCase() }
  var coming = function () {
    if (!D.documentElement) return []
    var worn = {}, wait = []
    D.querySelectorAll('*').forEach(function (el) {
      W.getComputedStyle(el).fontFamily.split(',').forEach(function (f) { worn[bare(f)] = 1 })
    })
    Array.from(D.fonts).forEach(function (f) {
      if (f.status === 'loaded' || f.status === 'error') return
      var name = bare(f.family)
      if (f.status === 'loading' || ((worn[name] || said.indexOf(name) >= 0) && holds(f.unicodeRange))) wait.push(f.load())
    })
    var comes = function (el, ok) {
      wait.push(new Promise(function (r) { el.addEventListener(ok, r, { once: true }); el.addEventListener('error', r, { once: true }) }))
    }
    Array.from(D.images).forEach(function (i) { if (!i.complete && i.loading !== 'lazy') comes(i, 'load') })
    D.querySelectorAll('video').forEach(function (v) {
      if (v.currentSrc && v.readyState < 1 && !v.error && v.networkState === 2) comes(v, 'loadedmetadata')
    })
    return wait
  }
  var ready = async function () {
    end = end || Date_now() + LONGEST
    for (var left; (left = end - Date_now()) > 0; ) {
      var wait = coming()
      if (!wait.length) return
      await Promise.race([Promise.allSettled(wait), new Promise(function (r) { later(r, left) })])
    }
  }
  // The scene's clock stands still from its first script on: this one is the real one.
  var P = W.performance, now = P.now, Date_now = function () { return now.call(P) }
  // Not from inside a script: the next piece is written once that one is over (a timer would lag in a hidden frame).
  var line = new MessageChannel()
  var soon = function (f) { line.port1.onmessage = f; line.port2.postMessage(0) }

  // By this name the render knows what the page's own markup asks for from what its scripts do (`NetWatch`).
  function ovsWrite(piece) { D.write(piece) }
  // What was said to the page before it could listen.
  var tell = function () {
    var say = kept || []
    kept = null
    say.forEach(function (e) { W.dispatchEvent(new MessageEvent('message', { data: e.data, origin: e.origin, source: e.source })) })
  }
  var close = function () { over = true; delete W.__ovsNext; D.close(); tell(); opened() }
  var write = function () {
    at++
    clearWatch()
    var mine = at
    watch = later(function () {
      if (over || at !== mine) return
      ovsWrite(parts.slice(at + 1).join(''))
      close()
    }, STUCK)
    ovsWrite(parts[at] + '<scr' + 'ipt>__ovsNext()</scr' + 'ipt>')
  }
  var stop = W.clearTimeout.bind(W), clearWatch = function () { stop(watch) }
  var next = function () {
    if (D.currentScript) D.currentScript.remove()
    if (over) return
    clearWatch()
    if (W.__ovs) tell()
    ready().then(function () { soon(at + 1 < parts.length ? write : close) })
  }
  var start = function () {
    D.open()
    W.__ovsNext = next
    write()
  }
  // A frame just put into the studio has no size for a moment: a scene that lays itself out by the window's would do so
  // for nothing by nothing.
  var sized = function () {
    if (W.innerWidth && W.innerHeight) return later(start, 0)
    var once = function () {
      if (!start) return
      var go = start
      start = null
      go()
    }
    W.addEventListener('resize', function () { if (W.innerWidth && W.innerHeight) once() })
    later(once, 1000)
  }
  if (D.readyState === 'complete') sized()
  else W.addEventListener('load', sized, { once: true })
}

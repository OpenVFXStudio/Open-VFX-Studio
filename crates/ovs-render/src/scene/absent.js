// Which of these addresses (project files that are not there) the page goes without now: a picture or a video in the page
// that still points at one, a style's picture, a font that text waits for in vain. What a scene fetches, loads outside the
// page (new Image) or puts another in the place of is its own to handle.
function ovsAbsent(pictures, fonts) {
  var used = new Set()
  var at = function (u) { try { return new URL(u, document.baseURI).href.split('#')[0] } catch (e) { return '' } }
  var walk = function (root) {
    root.querySelectorAll('*').forEach(function (el) {
      var tag = el.localName
      // One the scene hides when it fails (a hidden one drawn on a canvas throws by itself).
      if (tag === 'img' && el.getClientRects().length) used.add(at(el.currentSrc || el.src))
      if (tag === 'image' && el.href) used.add(at(el.href.baseVal))
      if (tag === 'video') {
        if (el.poster) used.add(at(el.poster))
        if (el.networkState === 3) {
          used.add(at(el.currentSrc || el.src))
          el.querySelectorAll('source').forEach(function (s) { used.add(at(s.src)) })
        }
      }
      if (el.shadowRoot) walk(el.shadowRoot)
    })
  }
  walk(document)
  performance.getEntriesByType('resource').forEach(function (r) { if (r.initiatorType === 'css') used.add(r.name.split('#')[0]) })
  var gone = pictures.filter(function (u) { return used.has(u) })
  var bare = Array.from(document.fonts).some(function (f) { return f.status === 'error' })
  return bare ? gone.concat(fonts) : gone
}

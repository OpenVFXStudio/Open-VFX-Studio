/* What a scene's or an effect's page lacks in the preview and has in a render. Its origin is opaque here (a sandbox
 * without allow-same-origin), so the browser's storage throws, and a canvas that drew a file of the project can no longer
 * be read or given to WebGL. The page gets a storage in memory, and asks for the project's pictures and videos so that
 * they may be read (the core allows it). Put first into the page by scene_page.rs; a render needs none of it. */
;(function () {
  function storage() {
    var kept = new Map()
    var api = {
      getItem: function (k) { return kept.has(String(k)) ? kept.get(String(k)) : null },
      setItem: function (k, v) { kept.set(String(k), String(v)) },
      removeItem: function (k) { kept.delete(String(k)) },
      clear: function () { kept.clear() },
      key: function (i) { var k = Array.from(kept.keys())[i]; return k === undefined ? null : k },
    }
    // A name may be used like a field too: localStorage.theme = 'dark'.
    return new Proxy(api, {
      get: function (t, k) { return k === 'length' ? kept.size : k in t ? t[k] : kept.get(k) },
      set: function (t, k, v) { kept.set(String(k), String(v)); return true },
      has: function (t, k) { return k in t || kept.has(k) },
      deleteProperty: function (t, k) { kept.delete(k); return true },
      ownKeys: function () { return Array.from(kept.keys()) },
      getOwnPropertyDescriptor: function (t, k) {
        return kept.has(k) ? { value: kept.get(k), writable: true, enumerable: true, configurable: true } : undefined
      },
    })
  }
  ;['sessionStorage', 'localStorage'].forEach(function (name) {
    try {
      if (window[name]) return
    } catch (e) { /* refused here */ }
    Object.defineProperty(window, name, { value: storage(), configurable: true })
  })

  // The project's own files (`/media/<path>`, `/media/__ovs__/<token>/<path>`), which the core answers for any page. Not
  // another site's, nor what the core keeps from pages: asked for this way, they would not show at all.
  var here = new URL(location.href).origin
  function readable(el, url) {
    if (!url || el.crossOrigin !== null) return false
    var u
    try { u = new URL(url, document.baseURI) } catch (e) { return false }
    if (u.origin !== here || !/^\/media\/(?!asset\/|source-frame$|project-picture\/)/.test(u.pathname)) return false
    el.crossOrigin = 'anonymous'
    return true
  }
  ;[HTMLImageElement, HTMLMediaElement].forEach(function (Kind) {
    var src = Object.getOwnPropertyDescriptor(Kind.prototype, 'src')
    Object.defineProperty(Kind.prototype, 'src', {
      get: src.get,
      set: function (v) { readable(this, String(v)); src.set.call(this, v) },
      enumerable: src.enumerable,
      configurable: true,
    })
    var set = Element.prototype.setAttribute
    Kind.prototype.setAttribute = function (name, v) {
      if (String(name).toLowerCase() === 'src') readable(this, String(v))
      return set.call(this, name, v)
    }
  })
  // Those written in the page: a picture loads again by itself when it is asked for in another way, a video has to be told.
  function look(el) {
    var url = el.getAttribute('src') || el.currentSrc || (el.querySelector('source') || { src: '' }).src
    if (readable(el, url) && el.load) el.load()
  }
  new MutationObserver(function (list) {
    list.forEach(function (m) {
      m.addedNodes.forEach(function (n) {
        if (n.nodeType !== 1) return
        if (n.matches('img,video,audio')) look(n)
        else if (n.localName === 'source' && n.parentNode && n.parentNode.matches('video,audio')) look(n.parentNode)
        n.querySelectorAll('img,video,audio').forEach(look)
      })
    })
  }).observe(document, { childList: true, subtree: true })
})()

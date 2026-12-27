// The name of a script or a style the page asks for that is not there, from its error event; null for any other event.
// The element of an import does not say which file: the page's failed loads do. Only names: an address may hold a token.
function ovsGone(e) {
  var t = e.target, tag = t && t.tagName
  if (e.message || (tag !== 'SCRIPT' && tag !== 'LINK')) return null
  var name = function (u) {
    var n = String(u).split('?')[0].split('/').pop()
    try { return decodeURIComponent(n) } catch (e) { return n }
  }
  var failed = performance.getEntriesByType('resource').filter(function (r) { return r.responseStatus >= 400 }).map(function (r) { return name(r.name) })
  return failed.join(', ') || name(t.src || t.href || '') || 'a script'
}

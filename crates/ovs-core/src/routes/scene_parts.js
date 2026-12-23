/* Where a scene's page has something on it now, in the page's pixels: its texts, pictures, drawings, and boxes with a
 * ground, a border or a shadow. The preview's handles lie around it, and a click there takes the scene (studio:
 * preview/inHand.ts). Put into the page by scene_page.rs. */
function ovsParts(doc, W, H) {
  var SHAPES = 'path,rect,circle,ellipse,line,polyline,polygon,text,image,use,foreignObject'
  var clear = function (c) { return !c || c === 'transparent' || c === 'none' || /^rgba\(.*,\s*0\)$/.test(c) || /\/\s*0%?\)$/.test(c) }
  var out = []
  var add = function (r) {
    var x = Math.max(0, r.left), y = Math.max(0, r.top)
    var w = Math.min(W, r.right) - x, h = Math.min(H, r.bottom) - y
    if (w > 0 && h > 0) out.push({ x: x, y: y, w: w, h: h })
  }
  var look = function (el) {
    if (el.checkVisibility && !el.checkVisibility({ opacityProperty: true, visibilityProperty: true })) return
    var css = getComputedStyle(el)
    if (el.ownerSVGElement) {
      if (el.matches(SHAPES) && !el.closest('defs,mask,clipPath,symbol,pattern,marker') && !(css.fill && clear(css.fill) && clear(css.stroke))) add(el.getBoundingClientRect())
      return
    }
    var tag = el.tagName.toLowerCase()
    if (tag === 'svg' || tag === 'script' || tag === 'style') return
    var edge = ['Top', 'Right', 'Bottom', 'Left'].some(function (s) { return parseFloat(css['border' + s + 'Width']) > 0 && !clear(css['border' + s + 'Color']) })
    if (/^(img|video|canvas|iframe)$/.test(tag) || !clear(css.backgroundColor) || !clear(css.backgroundImage) || !clear(css.boxShadow) || edge) return add(el.getBoundingClientRect())
    for (var n = el.firstChild; n; n = n.nextSibling) {
      if (n.nodeType !== 3 || !n.nodeValue.trim()) continue
      var range = doc.createRange()
      range.selectNodeContents(n)
      Array.prototype.forEach.call(range.getClientRects(), add)
    }
  }
  if (!doc.body) return out
  look(doc.documentElement)
  look(doc.body)
  Array.prototype.slice.call(doc.body.querySelectorAll('*'), 0, 4000).forEach(look)
  if (out.length <= 200) return out
  /* Particles and the like: one box around them all. */
  var end = function (k, s) { return Math.max.apply(null, out.map(function (r) { return r[k] + r[s] })) }
  var least = function (k) { return Math.min.apply(null, out.map(function (r) { return r[k] })) }
  var x = least('x'), y = least('y')
  return [{ x: x, y: y, w: end('x', 'w') - x, h: end('y', 'h') - y }]
}

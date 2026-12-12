// The Liquid Glass lens (DESIGN.md §1): one SVG filter the floating glass uses through `backdrop-filter: url(#lg-lens)`
// so what is behind it bends toward the middle near its edges, like the rim of a lens. Chromium only (the desktop app);
// elsewhere the glass is blur alone.

/** A displacement map, stretched over the glass: neutral in the middle, pulling inward near each edge. */
const MAP = [
  "<svg xmlns='http://www.w3.org/2000/svg' width='100' height='100' viewBox='0 0 100 100' preserveAspectRatio='none'>",
  "<defs><linearGradient id='x'><stop offset='0' stop-color='rgb(255,0,0)'/><stop offset='.16' stop-color='rgb(128,0,0)'/>",
  "<stop offset='.84' stop-color='rgb(128,0,0)'/><stop offset='1' stop-color='rgb(0,0,0)'/></linearGradient>",
  "<linearGradient id='y' x2='0' y2='1'><stop offset='0' stop-color='rgb(0,255,0)'/><stop offset='.3' stop-color='rgb(0,128,0)'/>",
  "<stop offset='.7' stop-color='rgb(0,128,0)'/><stop offset='1' stop-color='rgb(0,0,0)'/></linearGradient></defs>",
  "<rect width='100' height='100' fill='url(#x)'/><rect width='100' height='100' fill='url(#y)' style='mix-blend-mode:screen'/></svg>",
].join('')
const MAP_URI = `data:image/svg+xml;utf8,${encodeURIComponent(MAP)}`

export function GlassLens() {
  return (
    <svg width="0" height="0" aria-hidden="true" focusable="false" style={{ position: 'absolute' }}>
      <filter
        id="lg-lens"
        x="0"
        y="0"
        width="1"
        height="1"
        filterUnits="objectBoundingBox"
        primitiveUnits="objectBoundingBox"
        colorInterpolationFilters="sRGB"
      >
        <feImage href={MAP_URI} x="0" y="0" width="1" height="1" preserveAspectRatio="none" result="map" />
        <feDisplacementMap in="SourceGraphic" in2="map" scale="0.09" xChannelSelector="R" yChannelSelector="G" />
      </filter>
    </svg>
  )
}

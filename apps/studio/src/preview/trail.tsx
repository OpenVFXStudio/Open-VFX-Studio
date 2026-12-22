// The motion blur of a zoom in the preview: a picture averaged over its sizes while the shutter is open, as the render
// does it (ovs-render compose/trail.rs). SVG has no filter that scales, but one that moves each point by what a second
// picture says there: with a picture that runs evenly from edge to edge, that is a scaling about the middle.
import { trailSteps } from '@ovs/project/cuts'

/** Red runs from left to right and green from top to bottom, each from none to all. */
const WAY = `data:image/svg+xml,${encodeURIComponent(
  '<svg xmlns="http://www.w3.org/2000/svg" width="256" height="256" viewBox="0 0 1 1" preserveAspectRatio="none"><linearGradient id="r"><stop stop-color="#000"/><stop offset="1" stop-color="#f00"/></linearGradient><linearGradient id="g" x2="0" y2="1"><stop stop-color="#000"/><stop offset="1" stop-color="#0f0"/></linearGradient><rect width="1" height="1" fill="url(#r)"/><rect width="1" height="1" fill="url(#g)" style="mix-blend-mode:screen"/></svg>',
)}`

/** The filter `id` for a picture of `w`×`h` that grows to `trail` times its size. */
export function Trail({ id, trail, w, h }: { id: string; trail: number; w: number; h: number }) {
  const side = Math.max(w, h)
  return (
    <filter id={id} filterUnits="userSpaceOnUse" x="0" y="0" width={w} height={h} colorInterpolationFilters="sRGB">
      <feImage href={WAY} x={(w - side) / 2} y={(h - side) / 2} width={side} height={side} preserveAspectRatio="none" result="way" />
      {trailSteps(trail).flatMap((k, i) => {
        const was = i === 0 ? 'SourceGraphic' : `sum${i - 1}`
        return [
          <feDisplacementMap key={`m${i}`} in={was} in2="way" scale={side * (1 / k - 1)} xChannelSelector="R" yChannelSelector="G" result={`grown${i}`} />,
          <feComposite key={`s${i}`} in={was} in2={`grown${i}`} operator="arithmetic" k1="0" k2="0.5" k3="0.5" k4="0" result={`sum${i}`} />,
        ]
      })}
    </filter>
  )
}

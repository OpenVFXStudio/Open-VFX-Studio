// An adjustment clip on the preview's stage: a clear box over the whole picture whose backdrop goes through the clip's
// filter (adjust.ts). Its moves are in the layers beneath it already (`withAdjustments`).
import { createElement, memo, type ReactElement } from 'react'
import { useLiveValues } from '../colour/live'
import { useLut } from '../colour/lut'
import { adjustFilter, type Primitive } from './adjust'
import type { PlayerLayer } from './player'
import { useShapeMask } from './shapes'

const element = (p: Primitive, key: number): ReactElement => createElement(p.tag, { key, ...p.at }, p.inside?.map(element))

export const AdjustmentLayer = memo(function AdjustmentLayer({ layer, W, H }: { layer: Extract<PlayerLayer, { type: 'adjustment' }>; W: number; H: number }) {
  const mask = useShapeMask(layer, { w: W, h: H })
  const values = useLiveValues(layer.itemId, layer.values)
  const lut = useLut(values.grade?.lut)
  const steps = adjustFilter(values, lut?.state === 'ready' ? lut.pixels : undefined)
  if (steps.length === 0) return null
  const id = `ovs-adjust-${layer.itemId}`
  return (
    <div data-testid={`adjust-${layer.itemId}`} style={{ position: 'absolute', inset: 0, zIndex: layer.z, pointerEvents: 'none', backdropFilter: `url(#${id})`, ...mask.style }}>
      {mask.svg}
      <svg width="0" height="0" aria-hidden="true" style={{ position: 'absolute' }}>
        <filter id={id} x="0" y="0" width="100%" height="100%" colorInterpolationFilters="sRGB">
          {steps.map(element)}
        </filter>
      </svg>
    </div>
  )
})

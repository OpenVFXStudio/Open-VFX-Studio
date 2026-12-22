// A caption with a look on the preview's stage: the drawing the render shares (@ovs/scene/caption), at the project's size,
// scaled to the stage.
import { useLayoutEffect, useRef } from 'react'
import type { CaptionLook } from '@ovs/project'
import { drawCaption } from '@ovs/scene/caption'

/** `at`: where an adjustment clip above has moved the picture (its values), about the frame's middle. */
export function CaptionLayer({ id, text, look, z, W, H, stageW, at }: { id?: string; text: string; look: CaptionLook; z: number; W: number; H: number; stageW: number; at?: { x: number; y: number; scale: number } }) {
  const band = useRef<HTMLDivElement>(null)
  const as = JSON.stringify(look)
  // Drawn again when the stage gets a size: the box is fitted to the words, which takes a layout.
  const laidOut = stageW > 0
  useLayoutEffect(() => {
    if (band.current) drawCaption(band.current, text, JSON.parse(as) as CaptionLook, { width: W, height: H })
  }, [text, as, W, H, laidOut])
  const k = laidOut ? stageW / W : 1
  const s = at?.scale ?? 1
  const moved = at && (at.x !== 0 || at.y !== 0 || s !== 1) ? `translate(${(at.x + (W * (1 - s)) / 2) * k}px, ${(at.y + (H * (1 - s)) / 2) * k}px) ` : ''
  return (
    <div className="caption-frame" data-caption={id} style={{ zIndex: z, width: `${W}px`, height: `${H}px`, transform: `${moved}scale(${k * s})` }}>
      <div ref={band} />
    </div>
  )
}

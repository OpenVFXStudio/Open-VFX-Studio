// A caption on the preview's stage: the drawing the render shares (@ovs/scene/caption), at the project's size, scaled to
// the stage; one without a look (older projects) as the render writes it (@ovs/scene/caption-plain).
import { useLayoutEffect, useRef } from 'react'
import type { CaptionLook } from '@ovs/project'
import { drawCaption } from '@ovs/scene/caption'
import { drawPlain } from '@ovs/scene/caption-plain'

/** `spoken`: its words and which is being said; it is drawn again when that changes, not at every frame. `at`: where an adjustment clip above has moved the picture (its values), about the frame's middle. */
export function CaptionLayer({ id, text, look, spoken, z, W, H, stageW, at }: { id?: string; text: string; look: CaptionLook | undefined; spoken?: { words: readonly string[]; at: number } | undefined; z: number; W: number; H: number; stageW: number; at?: { x: number; y: number; scale: number } }) {
  const band = useRef<HTMLDivElement>(null)
  const as = look && JSON.stringify(look)
  const said = spoken && JSON.stringify(spoken)
  // Drawn again when the stage gets a size: the box is fitted to the words, which takes a layout.
  const laidOut = stageW > 0
  useLayoutEffect(() => {
    const frame = { width: W, height: H }
    const draw = () => {
      if (!band.current) return
      if (as === undefined) drawPlain(band.current, text, frame)
      else drawCaption(band.current, text, JSON.parse(as) as CaptionLook, frame, said ? (JSON.parse(said) as { words: string[]; at: number }) : undefined)
    }
    draw()
    // A new line is drawn before its place on the stage has it (`Placed`), where nothing has a size: again when it is there,
    // still before it is seen.
    if (band.current && !band.current.isConnected) queueMicrotask(draw)
  }, [text, as, said, W, H, laidOut])
  const k = laidOut ? stageW / W : 1
  const s = at?.scale ?? 1
  const moved = at && (at.x !== 0 || at.y !== 0 || s !== 1) ? `translate(${(at.x + (W * (1 - s)) / 2) * k}px, ${(at.y + (H * (1 - s)) / 2) * k}px) ` : ''
  return (
    <div className="caption-frame" data-caption={id} style={{ zIndex: z, width: `${W}px`, height: `${H}px`, transform: `${moved}scale(${k * s})` }}>
      <div ref={band} />
    </div>
  )
}

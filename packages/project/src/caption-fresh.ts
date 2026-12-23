// Where the words of a new caption track stand. `CaptionLook::fresh` in crates/ovs-project/src/caption_look.rs is the
// same.
import type { CaptionLook } from './schema.js'

/** How far from its place's own line the words of a fresh look stand. On a tall picture (9:16) the apps that show it lay
 *  their buttons and the title over its foot, so words at the bottom begin a fifth of the height up, not 8 %. */
export const freshDy = (place: 'top' | 'middle' | 'bottom', frame: { width: number; height: number }): number => (place !== 'bottom' || frame.height * 2 < frame.width * 3 ? 0 : -Math.round(frame.height * 0.12))

/** The look a new caption track gets. */
export function freshLook(frame: { width: number; height: number }): CaptionLook {
  const dy = freshDy('bottom', frame)
  return dy ? { dy } : {}
}

// How a hand edit changes a keyframable number (stage 1 of Open-VFX-Studio-dev
// specs/2026-12-17-effects-keyframes-speed-design.md). Pure: the Properties section goes through it, so an edit
// never flattens keys. Frames are the item's own key time (a clip's source frames, a scene's frames).
import { addKeyAt, isKeyed, removeKeyAt, setKeyAt, type Keyed } from '@ovs/project/keys'

/** A new value at key frame `f`: a plain number stays plain; a keyed one gets (or moves) its key at `f`. */
export function editKeyed(current: Keyed, f: number, v: number): Keyed {
  return isKeyed(current) ? setKeyAt(current, f, v) : v
}

/** The key diamond: takes the key at `f` away, or adds one there holding the value shown at `f`, on the curve as it is. */
export function toggleKey(current: Keyed, f: number): Keyed {
  if (isKeyed(current) && current.keys.some((k) => k.f === f)) return removeKeyAt(current, f)
  return addKeyAt(current, f)
}

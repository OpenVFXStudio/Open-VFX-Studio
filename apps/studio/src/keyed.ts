// How a hand edit changes a keyframable number (stage 1 of Open-VFX-Studio-dev
// specs/2026-12-17-effects-keyframes-speed-design.md). Pure: the Properties section and the timeline's volume slider share
// it, so neither ever flattens keys. Frames are the item's own key time (a clip's source frames, a scene's frames).
import { isKeyed, removeKeyAt, setKeyAt, valueAt, type Keyed } from '@ovs/project/keys'

/** A new value at key frame `f`: a plain number stays plain; a keyed one gets (or moves) its key at `f`. */
export function editKeyed(current: Keyed, f: number, v: number): Keyed {
  return isKeyed(current) ? setKeyAt(current, f, v) : v
}

/** The key diamond: takes the key at `f` away, or adds one there holding the value shown at `f`. */
export function toggleKey(current: Keyed, f: number): Keyed {
  if (isKeyed(current) && current.keys.some((k) => k.f === f)) return removeKeyAt(current, f)
  return setKeyAt(current, f, valueAt(current, f))
}

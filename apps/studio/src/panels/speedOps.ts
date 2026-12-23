// A clip's speed as edits. Beside the Speed rows and without them: the value graph uses it, and what a panel brings along
// leads back to the preview's tools, which use the graph.
import { isKeyed, roomAfter, withSpeed, type ClipItem, type Keyed, type Op, type Sequence } from '@ovs/project'

export const mapSpeed = (k: Keyed, f: (v: number) => number): Keyed => (isKeyed(k) ? { keys: k.keys.map((x) => ({ ...x, v: f(x.v) })) } : f(k))

/** The same speed played the other way: the value, or every key (a ramp never crosses 0). */
export const reversed = (k: Keyed): Keyed => mapSpeed(k, (v) => -v)

/**
 * The ops that put `clip` at `speed`, as the agent's `set_speed` does (ovs-tools session.rs `speed_edit`): one setItem
 * of the speed fields (`in`/`out` and linked copies follow in the engine), or, back to a plain 100 %, `speed: null` (the
 * engine ends the range it showed at the next item when that is closer, and its copies with it). Nothing when nothing
 * changes. Throws for a speed the schema refuses.
 */
export function speedOps(seq: Sequence, clip: ClipItem, speed: Keyed): Op[] {
  const next = withSpeed(clip, speed, roomAfter(seq, clip.id))
  const edit = (patch: Record<string, unknown>): Op => ({ op: 'setItem', sequence: seq.id, item: clip.id, patch, expect: clip.version }) as Op
  if (next.speed !== undefined) {
    const cut = clip.speedCut !== undefined || next.speedCut !== undefined ? { speedCut: next.speedCut ?? null } : {}
    return [edit({ speed: next.speed, speedFrom: next.speedFrom, ...cut, duration: next.duration })]
  }
  if (clip.speed === undefined) return [] // plain 100 % already
  return [edit({ speed: null })]
}

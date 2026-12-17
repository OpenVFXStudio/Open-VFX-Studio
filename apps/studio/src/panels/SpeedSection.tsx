// The Speed rows of the Properties section (stage 2 of Open-VFX-Studio-dev specs/2026-12-17-effects-keyframes-speed-design.md,
// "Clip speed"; plans/2026-12-17-clip-speed Task 14): one keyframable percentage, keys in speed frames, and Reverse under
// it. Every change is one edit (one undo): `withSpeed` with the room before the next item works out the clip's new
// length and map, and the ops engine keeps its source range and its linked copies in step.
import { useMemo } from 'react'
import { isKeyed, isReverse, itemEnd, roomAfter, withSpeed, type ClipItem, type Keyed, type Op, type Sequence } from '@ovs/project'
import { speedKeyFrame, speedTimelineFrame } from '@ovs/project/resolve'
import { useT } from '../i18n'
import { useStudio } from '../store'
import { KeyedRow } from './KeyedRow'

/** Speed as shown, 10 %..1600 % in size; the slider stops at 400 % (typed values go to 1600). */
const SPEED = { min: 10, max: 400, step: 1, factor: 100, lo: 10, hi: 1600 }

const map = (k: Keyed, f: (v: number) => number): Keyed => (isKeyed(k) ? { keys: k.keys.map((x) => ({ ...x, v: f(x.v) })) } : f(k))

/** The same speed played the other way: the value, or every key (a ramp never crosses 0). */
export const reversed = (k: Keyed): Keyed => map(k, (v) => -v)

/**
 * The ops that put `clip` at `speed`, as the agent's `set_speed` does (ovs-tools session.rs `speed_edit`): a setItem of
 * the speed fields (`in`/`out` and linked copies follow in the engine), or, back to a plain 100 %, `speed: null` and,
 * when the range it showed would now run into the next item, an end trim of the clip and of each linked copy there.
 * Nothing when nothing changes. Throws for a speed the schema refuses.
 */
export function speedOps(seq: Sequence, clip: ClipItem, speed: Keyed): Op[] {
  const next = withSpeed(clip, speed, roomAfter(seq, clip.id))
  const edit = (patch: Record<string, unknown>): Op => ({ op: 'setItem', sequence: seq.id, item: clip.id, patch, expect: clip.version }) as Op
  if (next.speed !== undefined) {
    const cut = clip.speedCut !== undefined || next.speedCut !== undefined ? { speedCut: next.speedCut ?? null } : {}
    return [edit({ speed: next.speed, speedFrom: next.speedFrom, ...cut, duration: next.duration })]
  }
  if (clip.speed === undefined) return [] // plain 100 % already
  const ops: Op[] = [edit({ speed: null })]
  const len = next.out - next.in
  if (len < clip.out - clip.in) {
    const copies = seq.tracks.flatMap((t) => t.items).filter((i) => i.type === 'clip' && i.linkedTo === clip.id)
    for (const id of [clip.id, ...copies.map((c) => c.id)]) ops.push({ op: 'trimItem', sequence: seq.id, item: id, edge: 'end', to: clip.start + len })
  }
  return ops
}

export function SpeedRows({ sequence, item, playhead, onItem, held }: { sequence: string; item: ClipItem; playhead: number; onItem: boolean; held: boolean }) {
  const m = useT()
  const speed = item.speed ?? 1
  const rev = isReverse(speed)
  // Shown as a size; the direction is the Reverse button's.
  const shown = useMemo(() => (rev ? map(speed, Math.abs) : speed), [speed, rev])
  const len = itemEnd(item) - item.start
  // The handlers read the latest sequence and clip (the room before the next item may change without this clip).
  const send = (next: (current: Keyed) => Keyed) => {
    const st = useStudio.getState()
    const seq = st.sequences.get(sequence)
    const clip = seq?.tracks.flatMap((t) => t.items).find((i) => i.id === item.id)
    if (!seq || clip?.type !== 'clip') return
    let ops: Op[]
    try {
      ops = speedOps(seq, clip, next(clip.speed ?? 1))
    } catch (e) {
      st.showToast(m.store.editFailed(e instanceof Error ? e.message : String(e)))
      return
    }
    if (ops.length > 0) void st.applyLocal(ops)
  }
  return (
    <>
      <KeyedRow
        id="speed"
        label={m.properties.speed}
        keyed={shown}
        keyFrame={speedKeyFrame(item, playhead - item.start)}
        range={{ from: speedKeyFrame(item, 0), to: speedKeyFrame(item, len - 1) }}
        onItem={onItem}
        {...SPEED}
        unit={m.properties.unit.percent}
        held={held}
        // A size edited, in the clip's own direction.
        onChange={(n) => send((current) => (isReverse(current) ? reversed(n) : n))}
        onJump={(f) => useStudio.getState().setPlayhead(speedTimelineFrame(item, f))}
        timelineOf={(f) => speedTimelineFrame(item, f)}
        playhead={playhead}
        edits={`${sequence} ${item.id} ${item.version}`}
        keyFrameNow={() => speedKeyFrame(item, useStudio.getState().playhead - item.start)}
      />
      <div className="prop-toggles">
        <button type="button" aria-pressed={rev} className={rev ? 'prop-toggle on' : 'prop-toggle'} disabled={held} onClick={() => send(reversed)}>
          {m.properties.reverse}
        </button>
      </div>
    </>
  )
}

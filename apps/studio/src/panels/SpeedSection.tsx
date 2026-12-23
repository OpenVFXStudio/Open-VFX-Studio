// The Speed rows of the Properties section (stage 2 of Open-VFX-Studio-dev specs/2026-12-17-effects-keyframes-speed-design.md,
// "Clip speed"; plans/2026-12-17-clip-speed Task 14): one keyframable percentage, keys in speed frames, and Reverse under
// it. Every change is one edit (one undo): `withSpeed` with the room before the next item works out the clip's new
// length and map, and the ops engine keeps its source range and its linked copies in step.
import { useMemo } from 'react'
import { isKeyed, isReverse, itemEnd, roomAfter, withSpeed, type ClipItem, type Keyed, type Op, type Sequence } from '@ovs/project'
import { valueAt } from '@ovs/project/keys'
import { speedKeyFrame, speedTimelineFrame } from '@ovs/project/resolve'
import { useT } from '../i18n'
import { plainRefusal } from '../errors'
import { useStudio } from '../store'
import { othersOf, spread, useChosen, type Change, type Chosen } from '../workspace/together'
import { KeyedRow } from './KeyedRow'

/** Speed as shown, 10 %..1600 % in size; the slider stops at 400 % (typed values go to 1600). */
const SPEED = { min: 10, max: 400, step: 1, factor: 100, lo: 10, hi: 1600 }

const map = (k: Keyed, f: (v: number) => number): Keyed => (isKeyed(k) ? { keys: k.keys.map((x) => ({ ...x, v: f(x.v) })) } : f(k))

/** The same speed played the other way: the value, or every key (a ramp never crosses 0). */
export const reversed = (k: Keyed): Keyed => map(k, (v) => -v)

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

/** The other chosen clips that have a speed. */
const moving = (c: Chosen): boolean => c.asset?.kind === 'video' || c.asset?.kind === 'audio'
const clipsOf = (chosen: Chosen[]): ClipItem[] => chosen.flatMap(({ item }) => (item.type === 'clip' ? [item] : []))
const size = (k: Keyed): Keyed => (isReverse(k) ? map(k, Math.abs) : k)

export function SpeedRows({ sequence, item, playhead, onItem, held }: { sequence: string; item: ClipItem; playhead: number; onItem: boolean; held: boolean }) {
  const m = useT()
  const speed = item.speed ?? 1
  const rev = isReverse(speed)
  // Shown as a size; the direction is the Reverse button's.
  const shown = useMemo(() => (rev ? map(speed, Math.abs) : speed), [speed, rev])
  const len = itemEnd(item) - item.start
  // The handlers read the latest sequence and clip (the room before the next item may change without this clip).
  const chosen = useChosen()
  const others = clipsOf(othersOf(useStudio.getState(), item.id, moving))
  const mixed = others.some((c) => Math.abs(valueAt(size(c.speed ?? 1), speedKeyFrame(c, Math.min(itemEnd(c) - c.start - 1, Math.max(0, playhead - c.start)))) - valueAt(shown, speedKeyFrame(item, playhead - item.start))) > 1e-6)
  /** `theirs`: what the lead's change makes of another chosen clip's speed. */
  const send = (next: (current: Keyed) => Keyed, theirs: (clip: ClipItem, now: Keyed, was: Keyed) => Keyed) => {
    const st = useStudio.getState()
    const seq = st.sequences.get(sequence)
    const clip = seq?.tracks.flatMap((t) => t.items).find((i) => i.id === item.id)
    if (!seq || clip?.type !== 'clip') return
    let ops: Op[]
    try {
      const was = clip.speed ?? 1
      const now = next(was)
      // Each clip keeps its start, so the room of one does not depend on another's new length.
      ops = [...speedOps(seq, clip, now), ...clipsOf(othersOf(st, clip.id, moving)).flatMap((c) => {
        const to = theirs(c, now, was)
        return to === (c.speed ?? 1) ? [] : speedOps(seq, c, to)
      })]
    } catch (e) {
      st.showToast(m.store.editFailed(plainRefusal({ code: 'Invalid', message: e instanceof Error ? e.message : String(e) }, m)))
      return
    }
    if (ops.length > 0) void st.applyLocal(ops)
  }
  /** A size edited, each clip in its own direction. */
  const resize = (n: Keyed, change: Change) => {
    const st = useStudio.getState()
    const moment = speedKeyFrame(item, st.playhead - item.start) === change.f ? st.playhead : speedTimelineFrame(item, change.f)
    send(
      (current) => (isReverse(current) ? reversed(n) : n),
      (c, _, was) => {
        const mine = c.speed ?? 1
        const at = moment >= c.start && moment < itemEnd(c) ? speedKeyFrame(c, moment - c.start) : null
        const to = spread(size(was), n, change, size(mine), at, [SPEED.lo / 100, SPEED.hi / 100])
        return isReverse(mine) ? reversed(to) : to
      },
    )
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
        mixed={mixed}
        onChange={resize}
        onJump={(f) => useStudio.getState().setPlayhead(speedTimelineFrame(item, f))}
        timelineOf={(f) => speedTimelineFrame(item, f)}
        playhead={playhead}
        edits={`${sequence} ${chosen.map((c) => `${c.item.id} ${c.item.version}`).join(' ')}`}
        keyFrameNow={() => speedKeyFrame(item, useStudio.getState().playhead - item.start)}
      />
      {/* On the rows' grid: under the slider, its label cell left empty. */}
      <div className="prop-row">
        <span className="prop-label" aria-hidden="true" />
        <div className="prop-toggles">
          <button type="button" aria-pressed={rev} className={rev ? 'prop-toggle on' : 'prop-toggle'} disabled={held} onClick={() => send(reversed, (c, now) => (isReverse(c.speed ?? 1) === isReverse(now) ? (c.speed ?? 1) : reversed(c.speed ?? 1)))}>
            {m.properties.reverse}
          </button>
        </div>
      </div>
    </>
  )
}

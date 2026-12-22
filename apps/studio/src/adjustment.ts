// Making an adjustment clip: on the first free video track above the pictures of its time (the rule a blur area goes by),
// or on a new track there. The agent's add_adjustment does the same (crates/ovs-tools/src/session.rs).
import { itemEnd, newId, type Item, type Op } from '@ovs/project'
import { blurTrack } from './blur'
import { t } from './i18n'
import { agentBusy, useStudio } from './store'
import { newTrackOps } from './timeline/trackEdits'

/** How long one is that covers no chosen clip. */
const ALONE_SEC = 5

/** Over the chosen clips' time; with none chosen, from `at` on. Chosen when made, so its settings show at once. */
export function addAdjustment(at?: number): void {
  const s = useStudio.getState()
  const seq = s.currentSequence ? s.sequences.get(s.currentSequence) : undefined
  if (!seq || !s.project || agentBusy(s)) return
  const chosen: Item[] = at === undefined ? seq.tracks.flatMap((tr) => (tr.kind === 'video' ? tr.items.filter((i) => s.selection.includes(i.id)) : [])) : []
  const start = chosen.length ? Math.min(...chosen.map((i) => i.start)) : Math.max(0, Math.round(at ?? s.playhead))
  const end = chosen.length ? Math.max(...chosen.map(itemEnd)) : start + Math.round(ALONE_SEC * s.project.fps)
  const ops: Op[] = []
  let track = blurTrack(seq.tracks, start, end)
  if (!track) {
    track = newId('t')
    ops.push(...newTrackOps(seq.id, seq.tracks, { kind: 'video', name: t().timeline.adjustmentTrack, id: track }))
  }
  const id = newId('i')
  ops.push({ op: 'addItem', sequence: seq.id, track, item: { id, type: 'adjustment', start, duration: end - start } } as Op)
  void s.applyLocal(ops)
  s.setSelection([id])
}

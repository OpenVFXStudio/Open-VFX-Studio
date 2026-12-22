// How the panels of words/ change the project: a plan made on the sequence as it is now, applied as one edit.
import type { Plan, Sequence } from '@ovs/project'
import { agentBusy, useStudio } from '../store'
import { applyPlan } from '../timeline/act'
import type { EditName } from '../timeline/editNames'
import { linesOf, type Line } from './lines'

export const sequenceNow = (): Sequence | undefined => {
  const s = useStudio.getState()
  return s.currentSequence ? s.sequences.get(s.currentSequence) : undefined
}

/** The line as it is now: an edit made meanwhile moved or changed it. */
export const lineNow = (seq: Sequence, id: string): Line | undefined => linesOf(seq.tracks, null).find((l) => l.id === id)

/** False: nothing was done (nothing to do, an agent is at work, or the reason was told). */
export function edit(plan: (seq: Sequence) => Plan | null, name?: EditName): boolean {
  const seq = sequenceNow()
  if (!seq || agentBusy(useStudio.getState())) return false
  const p = plan(seq)
  return p !== null && applyPlan(seq, p, 'place', name)
}

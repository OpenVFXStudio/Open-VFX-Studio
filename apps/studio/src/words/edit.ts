// How the panels of words/ change the project: a plan made on the sequence as it is now, applied as one edit.
import type { Plan, Sequence } from '@ovs/project'
import { useStudio } from '../store'
import { applyPlan } from '../timeline/act'
import type { EditName } from '../timeline/editNames'
import { linesOf, type Line } from './lines'

export const sequenceNow = (): Sequence | undefined => {
  const s = useStudio.getState()
  return s.currentSequence ? s.sequences.get(s.currentSequence) : undefined
}

/** The line as it is now: an edit made meanwhile moved or changed it. */
export const lineNow = (seq: Sequence, id: string): Line | undefined => linesOf(seq.tracks, null).find((l) => l.id === id)

/** False: nothing was done: there was nothing to do, or the reason was told. */
export function edit(plan: (seq: Sequence) => Plan | null, name?: EditName): boolean {
  const seq = sequenceNow()
  const p = seq ? plan(seq) : null
  if (!seq || !p || useStudio.getState().refusedNow()) return false
  return applyPlan(seq, p, 'place', name)
}

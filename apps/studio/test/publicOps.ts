// What the core takes from outside (crates/ovs-core/src/service.rs, check_public_ops). applyOps itself takes more: it also
// runs undo, so an edit that only its result was checked of can still be refused by the core.
import type { Op } from '@ovs/project'

export const INTERNAL_OPS = ['restoreItems', 'removeComment', 'removeAsset', 'removeSequence']
export const PLACE_FIELDS = ['index', 'after', 'before']

/** Why the core would refuse `ops`, or null. */
export function refused(ops: readonly Op[]): string | null {
  for (const [i, op] of ops.entries()) {
    if (INTERNAL_OPS.includes(op.op)) return `op ${i} (${op.op}) is internal`
    const field = PLACE_FIELDS.find((f) => f in op && (f === 'index' ? op.op !== 'moveTrack' : op.op === 'addTrack' || op.op === 'moveTrack'))
    const undoOnly = (op.op === 'setProject' || op.op === 'setSequence') && ['asIs', 'durations'].find((f) => f in op)
    if (undoOnly) return `op ${i} (${op.op}): the ${undoOnly} field is internal`
    if (op.op === 'addSequence' && 'main' in op) return `op ${i} (addSequence): the main field is internal`
    if (field) return `op ${i} (${op.op}): the ${field} field is internal`
  }
  return null
}

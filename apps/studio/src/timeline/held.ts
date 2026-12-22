// A key held down: all that it does until it is let go is one edit.
import type { Op } from '@ovs/project'
import { useStudio } from '../store'

const MODIFIERS = ['Shift', 'Control', 'Alt', 'Meta']
let waiting: (() => void) | null = null
function over(e: Event): void {
  if (e instanceof KeyboardEvent && MODIFIERS.includes(e.key)) return
  window.removeEventListener('keyup', over, true)
  window.removeEventListener('blur', over)
  const done = waiting
  waiting = null
  done?.()
}
/** Runs `done` once the key held down now is let go, or the window loses it. One at a time: the last asked for. */
export function whenLetGo(done: () => void): void {
  waiting = done
  window.addEventListener('keyup', over, true)
  window.addEventListener('blur', over)
}

type SetItem = Extract<Op, { op: 'setItem' }>
const isBlock = (v: unknown): v is object => typeof v === 'object' && v !== null && !Array.isArray(v)
/** What two edits of an item give one after the other: the later value counts, inside a block (colour, transform) too. */
function both(a: object, b: object): object {
  const out: Record<string, unknown> = { ...a }
  for (const [k, v] of Object.entries(b)) out[k] = isBlock(v) && isBlock(out[k]) && !('keys' in v) ? { ...(out[k] as object), ...v } : v
  return out
}

let steps: SetItem | null = null
/** One more step of a control that a held key moves: `ops` is the edit of an item as it is shown now (values, not
 *  differences). `what`: which control. The steps are sent as one edit once the key is let go. */
export function holdStep(what: string, ops: readonly Op[], name?: string): void {
  const op = ops[0]
  if (op?.op !== 'setItem') return
  useStudio.getState().holdLocal(
    `${what} ${op.sequence} ${op.item}`,
    (all, going) => {
      const patch = going && steps ? (both(steps.patch, op.patch) as SetItem['patch']) : op.patch
      const was = all.get(op.sequence)?.tracks.flatMap((t) => t.items).find((i) => i.id === op.item)
      steps = { ...op, patch, ...(was ? { expect: was.version } : {}) }
      return [steps]
    },
    name,
  )
  whenLetGo(() => void useStudio.getState().sendHeld())
}

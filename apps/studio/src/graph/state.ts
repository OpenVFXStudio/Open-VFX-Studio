// What the keyframe graph remembers: whether it is open, which keys are chosen on which clip, and the copied keys. And
// the edits that the graph, the timeline's diamonds, the clip menu and the keys all make on keys.
import { create } from 'zustand'
import type { Asset, Curve, Item, Op, Sequence } from '@ovs/project'
import { itemEnd } from '@ovs/project'
import { plainRefusal } from '../errors'
import { t } from '../i18n'
import { readKept, writeKept } from '../kept'
import { agentBusy, useStudio, type StudioState } from '../store'
import { EDIT_NAMES } from '../timeline/editNames'
import { copyKeys, pasteKeys, pickedCount, present, setCurve, type KeyClip, type Picked, type Planned } from './plan'
import { changeOps, linesOf, partsOf, type EffectWords, type KeyedItem, type Line } from './values'

const OPEN_KEY = 'ovs.graph.open'

export interface GraphState {
  open: boolean
  /** The clip whose keys are picked, and those keys. */
  item: string | null
  picked: Picked
  clipboard: KeyClip | null
}
export const useGraph = create<GraphState>(() => ({ open: readKept(OPEN_KEY) === '1', item: null, picked: {}, clipboard: null }))

/** Opens or closes the graph under the timeline. */
export function toggleGraph(): void {
  const open = !useGraph.getState().open
  writeKept(OPEN_KEY, open ? '1' : '0')
  useGraph.setState({ open })
}

export interface Found {
  seq: Sequence
  item: KeyedItem
  asset: Asset | undefined
  locked: boolean
}
/** The clip or scene with id `id` in the sequence shown (default: the first chosen one). */
export function keyedItem(s: Pick<StudioState, 'project' | 'sequences' | 'currentSequence' | 'selection'>, id: string | undefined = s.selection[0]): Found | null {
  const seq = s.currentSequence ? s.sequences.get(s.currentSequence) : undefined
  if (!seq || id === undefined) return null
  for (const track of seq.tracks) {
    const item: Item | undefined = track.items.find((i) => i.id === id)
    if (item) return item.type === 'clip' || item.type === 'scene' || item.type === 'adjustment' ? { seq, item, asset: item.type === 'clip' ? s.project?.assets[item.asset] : undefined, locked: track.locked === true } : null
  }
  return null
}
export function linesNow(f: Found, words?: EffectWords): Line[] {
  const parts = partsOf(f.item, f.asset)
  return parts ? linesOf(f.item, parts, t(), words) : []
}

/** Applies a plan as one edit (one undo step) and picks what it leaves picked. False: nothing changed. */
export function applyKeys(f: Found, plan: Planned): boolean {
  const s = useStudio.getState()
  if (agentBusy(s) || !plan.changes.size) return false
  if (f.locked) {
    s.showToast(t().graph.locked)
    return false
  }
  let ops: Op[]
  try {
    ops = changeOps(f.seq, f.item, plan.changes)
  } catch (e) {
    const m = t()
    s.showToast(m.store.editFailed(plainRefusal({ code: 'Invalid', message: e instanceof Error ? e.message : String(e) }, m)))
    return false
  }
  if (!ops.length) return false
  void s.applyLocal(ops, EDIT_NAMES.keys)
  pickKeys(f.item.id, plan.picked)
  return true
}
export const pickKeys = (item: string, picked: Picked): void => useGraph.setState({ item, picked })
/** The picked keys of `item` that are still there. */
export const picksOf = (g: Pick<GraphState, 'item' | 'picked'>, item: string, lines: readonly Line[]): Picked => (g.item === item ? present(lines, g.picked) : {})

/** The timeline frame a paste starts at: the playhead when it is on the clip, else as far after the clip's start as the
 *  first key was copied from. */
export function pasteAt(item: Item, playhead: number, clip: KeyClip): number {
  return playhead >= item.start && playhead < itemEnd(item) ? playhead : item.start + Math.max(0, clip.from)
}

const hasKeys = (s: StudioState): boolean => {
  const f = keyedItem(s)
  return f !== null && linesNow(f).some((l) => typeof l.keyed !== 'number')
}
export const canCopyKeys = hasKeys
/** The keys picked in the graph; with none picked, every key of the first chosen clip. */
export function copyKeysNow(): boolean {
  const f = keyedItem(useStudio.getState())
  if (!f) return false
  const lines = linesNow(f)
  const picked = picksOf(useGraph.getState(), f.item.id, lines)
  const clipboard = copyKeys(lines, f.item.start, pickedCount(picked) ? picked : undefined)
  if (clipboard) useGraph.setState({ clipboard })
  return clipboard !== null
}
export const canPasteKeys = (s: StudioState): boolean => useGraph.getState().clipboard !== null && s.project !== null && !agentBusy(s) && keyedItem(s) !== null
/** The copied keys on every chosen clip that has such values, as one edit. */
export function pasteKeysNow(): void {
  const s = useStudio.getState()
  const { clipboard } = useGraph.getState()
  if (!clipboard || agentBusy(s)) return
  const ops: Op[] = []
  let first: { id: string; picked: Picked } | null = null
  let locked = false
  for (const id of s.selection) {
    const f = keyedItem(s, id)
    if (!f) continue
    if (f.locked) {
      locked = true
      continue
    }
    const plan = pasteKeys(linesNow(f), clipboard, pasteAt(f.item, s.playhead, clipboard))
    try {
      ops.push(...changeOps(f.seq, f.item, plan.changes))
    } catch {
      continue
    }
    if (plan.changes.size) first ??= { id, picked: plan.picked }
  }
  if (!ops.length) return s.showToast(locked ? t().graph.locked : t().graph.pasteNothing)
  void s.applyLocal(ops, EDIT_NAMES.keys)
  if (first) pickKeys(first.id, first.picked)
}

/** A named curve on the picked keys' segments, or on the one under the playhead. */
export function curveNow(f: Found, lines: readonly Line[], picked: Picked, curve: Curve): void {
  const { playhead } = useStudio.getState()
  applyKeys(f, setCurve(lines, picked, curve, (l) => l.key(playhead)))
}

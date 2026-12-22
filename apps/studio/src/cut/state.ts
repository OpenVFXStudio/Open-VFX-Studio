// What the cutting-out tools of the preview are doing: picking a key's colour off a clip's picture, or drawing and
// changing a mask's shapes. One at a time, for one item; a tool ends when another item is chosen.
import { create } from 'zustand'
import type { Chroma, Op, Shape } from '@ovs/project'
import { CHROMA_DEFAULTS } from '@ovs/project/chroma'
import type { ShapeAt } from '@ovs/project/values'
import { keyedItem, type Found } from '../graph/state'
import { t } from '../i18n'
import { useStudio, type StudioState } from '../store'
import { shapesOp, type ShapeKind } from './shapes'

/** `for` 'grade': the colour a clip's grade is kept to (colour/OneColour.tsx), not its key's. */
export type CutTool = { kind: 'pick'; item: string; for?: 'grade' } | { kind: 'draw'; item: string; shape: ShapeKind }

export interface CutState {
  tool: CutTool | null
  /** The chosen shape of the chosen item: its handles show on the preview while its section is open. */
  chosen: { item: string; shape: string } | null
  /** An item's shapes as a drag would leave them: the preview shows these until it ends. */
  draft: { item: string; shapes: ShapeAt[] } | null
  /** The last press was on the chosen shape in the picture, or drew it: Delete means the shape, not its clip. */
  inHand: boolean
}
export const useCut = create<CutState>(() => ({ tool: null, chosen: null, draft: null, inHand: false }))

export const setTool = (tool: CutTool | null): void => useCut.setState({ tool, draft: null })
export const chooseShape = (item: string, shape: string | null): void => useCut.setState({ chosen: shape === null ? null : { item, shape }, draft: null })

/** The chosen clip when it has a picture to cut out (a key is for clips alone). */
export function cutItem(s: Pick<StudioState, 'project' | 'sequences' | 'currentSequence' | 'selection'>): Found | null {
  const f = keyedItem(s)
  if (!f || (f.item.type === 'clip' && (!f.asset || f.asset.kind === 'audio'))) return null
  return f
}

/** Whether an edit of this item may go now; says why when it may not. */
function open(f: Found): boolean {
  const s = useStudio.getState()
  if (s.refusedNow()) return false
  if (f.locked) s.showToast(t().cut.locked)
  return !f.locked
}

/** Gives an item these masks, as one edit. */
export function setShapes(f: Found, shapes: readonly Shape[]): void {
  if (open(f)) void useStudio.getState().applyLocal([shapesOp(f.seq, f.item, shapes)])
}

/** Keeps the clip's grade to a colour, as one edit. */
export function setPick(f: Found, pick: string): void {
  if (f.item.type === 'scene' || !open(f)) return
  void useStudio.getState().applyLocal([{ op: 'setItem', sequence: f.seq.id, item: f.item.id, patch: { color: { pick } }, expect: f.item.version } as Op])
}

/** Changes (or makes, or with null takes away) a clip's key, as one edit. */
export function setChroma(f: Found, to: Partial<Chroma> | null): void {
  if (f.item.type !== 'clip' || !open(f)) return
  const chroma = to && { color: '#00ff00', ...CHROMA_DEFAULTS, ...f.item.chroma, ...to }
  void useStudio.getState().applyLocal([{ op: 'setItem', sequence: f.seq.id, item: f.item.id, patch: { chroma }, expect: f.item.version }])
}

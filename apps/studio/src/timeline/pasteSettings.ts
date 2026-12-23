// Paste settings: what a copied clip has put on the chosen ones (the plan is @ovs/project's settings.ts). The dialog
// (PasteDialog.tsx) asks which parts; its ticks are kept for the next time.
import { create } from 'zustand'
import { hasKeys, pasteSettings, settingsFrom, settingsOf, SETTINGS, takes, type AssetOf, type Sequence, type Setting, type SettingsFrom } from '@ovs/project'
import { readKept, writeKept } from '../kept'
import { useStudio, type StudioState } from '../store'
import { applyPlan, canEdit, sequenceShown } from './act'
import { editIds, placed } from './edits'

/** A row of the dialog: a part of the settings, or whether the keys come along. */
export type Tick = Setting | 'keys'
/** In the order they are shown: speed last, since it alone changes how long a clip is. */
export const TICKS: readonly Tick[] = [...SETTINGS.filter((s) => s !== 'speed'), 'keys', 'speed']

export const usePasteSettings = create<{ open: boolean }>(() => ({ open: false }))
export const openPasteSettings = (): void => {
  if (canPasteSettings(useStudio.getState())) usePasteSettings.setState({ open: true })
}
export const closePasteSettings = (): void => usePasteSettings.setState({ open: false })

const KEPT = 'ovs.pasteSettings'
/** The ticks as they were left: all but Speed at first. */
export function keptTicks(): Set<Tick> {
  const kept = readKept(KEPT)
  return new Set(kept === null || kept === '' ? TICKS.filter((t) => t !== 'speed') : TICKS.filter((t) => kept.split(' ').includes(t)))
}
/** None ticked is kept as a word of its own: an empty value reads as nothing kept. */
export const keepTicks = (ticks: ReadonlySet<Tick>): void => writeKept(KEPT, [...ticks].join(' ') || 'none')

type Pasting = { seq: Sequence; from: SettingsFrom[]; to: string[]; asset: AssetOf }
function pasting(s: StudioState): Pasting | null {
  const seq = sequenceShown(s)
  if (!seq || !s.clipboard || !canEdit(s)) return null
  const to = editIds(seq, s.selection, s.linking)
  return to.length ? { seq, from: settingsFrom(s.clipboard, s.clipboardAt), to, asset: (id) => s.project?.assets[id] } : null
}

/** What can be pasted now: the parts the copied clip has something of and one of the chosen can take, and Keyframes when
 *  one of these (of the ticked ones) has any. */
export function pasteable(s: StudioState, ticked?: ReadonlySet<Tick>): Set<Tick> {
  const p = pasting(s)
  if (!p) return new Set()
  const targets = placed(p.seq, p.to)
  const has = settingsOf(p.from, p.asset)
  const parts = SETTINGS.filter((part) => has[part] && targets.some((t) => takes(t.item, t.track.kind, part, p.asset)))
  const keyed = parts.some((part) => (ticked?.has(part) ?? true) && hasKeys(has[part]!.item, [part]))
  return new Set<Tick>([...parts, ...(keyed ? (['keys'] as const) : [])])
}
export const canPasteSettings = (s: StudioState): boolean => pasteable(s).size > 0

/** Puts the ticked parts on the chosen clips, in one undo step. */
export function pasteTicked(ticks: ReadonlySet<Tick>): void {
  const s = useStudio.getState()
  const p = pasting(s)
  if (!p) return
  const can = pasteable(s)
  const what = SETTINGS.filter((part) => ticks.has(part) && can.has(part))
  applyPlan(p.seq, pasteSettings(p.seq, p.from, p.to, { what, keys: ticks.has('keys'), asset: p.asset }), 'place', 'pasteSettings')
}

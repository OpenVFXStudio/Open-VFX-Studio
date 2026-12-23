// Exchange a clip's file (the plan is @ovs/project's replace.ts): from the clip's menu, a file's menu in Media and an Alt
// drop. A file that is too short asks (ExchangeDialog.tsx); what was made for the old file is taken off and said.
import { create } from 'zustand'
import { fitsClip, markedPart, replaceClip, type Asset, type ClipItem, type Sequence, type Track } from '@ovs/project'
import { api } from '../api'
import { hasPickers, pick } from '../desktop'
import { plainError } from '../errors'
import { t } from '../i18n'
import { HUMAN, useStudio, type StudioState } from '../store'
import { applyPlan, canEdit, note, sequenceShown } from './act'
import { placed } from './edits'

export interface TooShort {
  item: string
  asset: string
  need: number
  have: number
  slow: boolean
}
/** What the dialog asks about; null: it is closed. */
export const useExchange = create<{ short: TooShort | null }>(() => ({ short: null }))
export const closeExchange = (): void => useExchange.setState({ short: null })

type On = { item: ClipItem; track: Track }
/** The one clip that is chosen, with what is linked to it: its picture first. Empty when several things are. */
function chosen(s: StudioState, seq: Sequence): On[] {
  const all = placed(seq, s.selection)
  const own = all.filter((p): p is On & { index: number } => p.item.type === 'clip' && !(p.item.linkedTo !== undefined && s.selection.includes(p.item.linkedTo)))
  const copies = all.length - own.length
  if (!own.length || all.some((p) => p.item.type !== 'clip') || copies > own.length) return []
  const link = own[0]!.item.link
  if (own.length > 1 && (link === undefined || own.some((p) => p.item.link !== link))) return []
  return [...own].sort((a, b) => Number(b.track.kind === 'video') - Number(a.track.kind === 'video'))
}

/** Which of `on` takes the file: null when none can show or play it. */
const taker = (s: StudioState, on: readonly On[], file: Asset): string | null => on.find((p) => fitsClip(p.track.kind, file, s.project?.assets[p.item.asset]))?.item.id ?? null

/** Whether that clip can show or play the file. */
export const canTake = (s: StudioState, item: ClipItem, track: Track, file: Asset): boolean => !file.missing && taker(s, [{ item, track }], file) !== null

/** Whether a file can be picked for the chosen clip (the desktop's picker; in a browser it is taken from Media). */
export const canExchange = (s: StudioState): boolean => {
  const seq = sequenceShown(s)
  return hasPickers() && canEdit(s) && !!seq && chosen(s, seq).length > 0
}
/** The chosen clip `asset` can go in, or null. */
export function clipFor(s: StudioState, asset: Asset): string | null {
  const seq = sequenceShown(s)
  return seq && canEdit(s) && !asset.missing ? taker(s, chosen(s, seq), asset) : null
}

/** Puts `asset` in the clip, one undo step. Too short a file: the dialog asks, unless `short` says what to do. */
export function exchange(item: string, asset: string, short?: 'cut' | 'slow'): void {
  const s = useStudio.getState()
  const seq = sequenceShown(s)
  const file = s.project?.assets[asset]
  if (!seq || !file || !canEdit(s)) return
  // From where its marked part begins.
  const from = markedPart(file.marks, s.project!.fps, file.durationFrames)?.in
  const plan = replaceClip(seq, item, file, { assets: (id) => s.project?.assets[id], linked: s.linking, ...(from === undefined ? {} : { from }), ...(short ? { short } : {}) })
  const m = t().pasted.exchange
  const on = placed(seq, [item])[0]
  if (plan.unfit) return note(on?.track.kind === 'video' ? m.noPicture : m.noSound)
  if (plan.short) return useExchange.setState({ short: { item, asset, ...plan.short } })
  if (!applyPlan(seq, plan, 'place', 'exchange')) return
  const said = [
    ...(plan.taken.length ? [m.takenOff(plan.taken.map((x) => m.taken[x]))] : []),
    ...(plan.paths ? [m.path] : []),
    ...(plan.stayed.length && on?.track.kind === 'video' ? [m.soundStays] : []),
  ]
  if (said.length) note(said.join(' '))
}

/** Replace with…: a file is picked, brought into the project and put in the chosen clip's place. */
export async function exchangeWithFile(): Promise<void> {
  const s = useStudio.getState()
  const seq = sequenceShown(s)
  const on = seq ? chosen(s, seq) : []
  if (!on.length) return
  const [path] = await pick({ kind: 'importMedia', lang: s.lang })
  if (path) await bringIn(path, on.map((p) => p.item.id))
}

/** Brings a file into the project and puts it in the first of `items` that can take it. */
export async function bringIn(path: string, items: readonly string[]): Promise<void> {
  try {
    const { assets } = await api.post<{ assets: Asset[] }>('/api/import', { paths: [path], actor: HUMAN })
    const file = assets[0]
    if (!file) return
    // Its file is known here first: when the live update has not brought it yet, ask for the project.
    if (!useStudio.getState().project?.assets[file.id]) await useStudio.getState().resync()
    const s = useStudio.getState()
    const seq = sequenceShown(s)
    const on = seq ? placed(seq, items).filter((p): p is On & { index: number } => p.item.type === 'clip') : []
    const first = items.find((id) => on.some((p) => p.item.id === id))
    const to = taker(s, items.flatMap((id) => on.find((p) => p.item.id === id) ?? []), file) ?? first
    if (to) exchange(to, file.id)
  } catch (err) {
    note(plainError(err, t()))
  }
}

// The timeline's menus: a clip's (what the commands do to the selection, then its asset's recipe card) and an empty
// place's. Their entries are commands of the table (commands.ts).
import { useT, type Messages } from '../i18n'
import { assetName } from '../media'
import { showProperties } from '../panels/showProperties'
import { recipeMenu } from '../recipes'
import { sequenceNameOf, useStudio, type StudioState } from '../store'
import { ContextMenu, type MenuAt, type MenuItem } from '../ui/ContextMenu'
import { applyPlan, canEdit, gapPlan, markerAt, paste, sequenceShown } from './act'
import { command, shortcutOf, type CommandId } from './commands'
import { addAdjustment } from '../adjustment'
import { CutMenu } from './CutMenu'
import { itemLabel } from './draw'

/** What a menu was opened on: a clip, or an empty place of a track (null: beside the tracks) at a frame. */
export type MenuOn = { at: MenuAt } & ({ item: string } | { cut: string } | { track: string | null; frame: number })

const entry = (id: CommandId, s: StudioState, m: Messages, more: Partial<MenuItem> = {}): MenuItem => {
  const c = command(id)
  const keys = shortcutOf(id)
  return { id, label: c.title(m), disabled: !c.enabled(s) || (c.idle?.(s) ?? false), run: () => c.run?.(), ...(keys ? { shortcut: keys } : {}), ...more }
}

export function TimelineMenu({ on, onClose }: { on: MenuOn; onClose(): void }) {
  const m = useT()
  // As it is when the menu opens and whenever the project changes under it.
  const s = useStudio()
  const seq = sequenceShown(s)
  if (!seq) return null
  if ('cut' in on) return <CutMenu from={on.cut} at={on.at} onClose={onClose} />
  if ('item' in on) {
    const track = seq.tracks.find((t) => t.items.some((i) => i.id === on.item))
    const item = track?.items.find((i) => i.id === on.item)
    if (!item) return null
    const asset = item.type === 'clip' ? s.project?.assets[item.asset] : undefined
    const recipe = asset ? recipeMenu(asset, m) : null
    const nameOf = (id: string) => {
      const a = s.project?.assets[id]
      return a ? assetName(a) : id
    }
    const items: MenuItem[] = [
      entry('split', s, m),
      ...(item.type === 'clip' ? [entry('freezeFrame', s, m), entry('saveFrame', s, m)] : []),
      entry('cut', s, m, { separatorBefore: true }),
      entry('copy', s, m),
      ...(command('pasteSettings').enabled(s) ? [entry('pasteSettings', s, m)] : []),
      entry('duplicate', s, m),
      ...(item.type === 'clip' || item.type === 'scene' ? [entry('adjustment', s, m)] : []),
      ...(command('copyKeys').enabled(s) || command('pasteKeys').enabled(s) ? [entry('copyKeys', s, m, { separatorBefore: true }), entry('pasteKeys', s, m)] : []),
      entry('delete', s, m, { separatorBefore: true }),
      entry('deleteClose', s, m),
      // Only what this kind of thing can do.
      ...(item.type === 'clip'
        ? [
            ...(command('exchange').enabled(s) ? [entry('exchange', s, m, { separatorBefore: true })] : []),
            entry('detach', s, m, { separatorBefore: !command('exchange').enabled(s) }),
            ...(item.link !== undefined && !command('link').enabled(s) ? [entry('unlink', s, m)] : [entry('link', s, m)]),
            ...(command('resync').enabled(s) ? [entry('resync', s, m)] : []),
            ...(asset?.hasAudio ? [entry('pauses', s, m, { separatorBefore: true })] : []),
          ]
        : []),
      ...(item.type === 'clip' || item.type === 'scene' || item.type === 'adjustment'
        ? [
            ...(item.type === 'clip' ? [{ id: 'speed', label: m.timeline.speed, separatorBefore: true, run: () => showProperties('speed') }] : []),
            { id: 'properties', label: m.timeline.properties, separatorBefore: item.type !== 'clip', run: () => showProperties() },
          ]
        : []),
      ...(recipe && recipe.why === null ? recipe.items.map((i, k) => ({ ...i, separatorBefore: k === 0 })) : []),
    ]
    return <ContextMenu at={on.at} label={m.timeline.clipMenu(itemLabel(item, m.timeline.blurKind, nameOf, sequenceNameOf))} items={items} onClose={onClose} />
  }
  const free = canEdit(s)
  const gap = on.track === null || !free ? null : gapPlan(seq, on.track, Math.round(on.frame))
  const keys = shortcutOf('selectAll')
  const items: MenuItem[] = [
    { id: 'paste', label: m.timeline.pasteHere, disabled: !free || !s.clipboard, run: () => paste(Math.max(0, Math.round(on.frame)), on.track) },
    { id: 'closeGap', label: m.timeline.closeGap, disabled: !gap || (!gap.ops.length && !gap.stopped), run: () => gap && applyPlan(seq, gap, 'gap', 'closeGap', (x) => gapPlan(x, on.track!, Math.round(on.frame))) },
    { id: 'marker', label: m.timeline.markHere, disabled: !free, separatorBefore: true, run: () => markerAt(on.frame) },
    { id: 'adjustment', label: m.timeline.adjustmentHere, disabled: !free, run: () => addAdjustment(on.frame) },
    entry('selectAll', s, m, { separatorBefore: true, ...(keys ? { shortcut: keys } : {}) }),
  ]
  return <ContextMenu at={on.at} label={m.timeline.placeMenu} items={items} onClose={onClose} />
}

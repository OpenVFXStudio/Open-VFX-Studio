// The menu of a cut: a right-click on one, on its transition, or the menu key with a transition chosen. The kinds are the
// choices (picking one puts it there, or changes the one there); then what is done with the one that is there.
import { useT } from '../i18n'
import { TRANSITION_KINDS } from '@ovs/project'
import { isCutKind } from '@ovs/project/cuts'
import { showProperties } from '../panels/showProperties'
import { useStudio } from '../store'
import { ContextMenu, type MenuAt, type MenuItem } from '../ui/ContextMenu'
import { canEdit, sequenceShown } from './act'
import { shortcutOf } from './commands'
import { useCutPages } from './cutPages'
import { defaultCut, jointsOf, putCut, removeCut, setDefaultCut } from './cuts'

export function CutMenu({ from, at, onClose }: { from: string; at: MenuAt; onClose(): void }) {
  const m = useT()
  const s = useStudio()
  const { pages, title } = useCutPages()
  const joint = sequenceShown(s)?.tracks.flatMap(jointsOf).find((j) => j.from.id === from)
  if (!joint) return null
  const free = canEdit(s) && !joint.track.locked
  const usual = defaultCut()
  const on = joint.on
  // A right-click on one of several chosen transitions means them all.
  const all = s.cuts.includes(from) ? sequenceShown(s)!.tracks.flatMap(jointsOf).filter((j) => s.cuts.includes(j.from.id)) : [joint]
  const sound = joint.track.kind === 'audio'
  const kinds: MenuItem[] = (sound ? ['dissolve'] : [...TRANSITION_KINDS, ...pages.map((p) => p.use)]).map((kind, i) => {
    const keys = usual.kind === kind ? shortcutOf('transition') : undefined
    return {
      id: kind,
      label: sound ? m.cuts.soundOne : title(kind),
      checked: on?.kind === kind,
      disabled: !free,
      ...(i === 0 && !sound ? { heading: m.cuts.one } : {}),
      ...(keys && !on ? { shortcut: keys } : {}),
      run: () => putCut(usual.kind === kind ? usual : { kind }, all),
    }
  })
  const del = shortcutOf('delete')
  const items: MenuItem[] = [
    ...kinds,
    ...(on
      ? [
          { id: 'settings', label: m.cuts.openSettings, separatorBefore: true, run: () => showProperties() },
          ...(sound || !isCutKind(on.kind) ? [] : [{ id: 'default', label: m.cuts.asDefault, checked: usual.kind === on.kind, toggles: true as const, run: () => setDefaultCut({ kind: on.kind, ...(on.settings ? { settings: on.settings } : {}) }) }]),
          { id: 'remove', label: m.cuts.remove, separatorBefore: true, disabled: !free, ...(del ? { shortcut: del } : {}), run: () => removeCut(all.map((j) => j.from.id)) },
        ]
      : []),
  ]
  return <ContextMenu at={at} label={m.cuts.menu} items={items} onClose={onClose} />
}

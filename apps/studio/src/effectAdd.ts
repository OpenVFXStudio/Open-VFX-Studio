// Putting an effect on clips, from the inspector's Add effect or the library: the effect is asked of the core once, then
// every clip gets it after the effects it has, all in one edit (one undo step).
import { itemEnd, newId, type ClipEffect, type ClipItem, type Op, type PageEffect, type PresetEffect, type SettingValue } from '@ovs/project'
import { itemKeyFrame } from '@ovs/project/resolve'
import type { EffectHeader, SettingSpec } from '@ovs/scene/effect-protocol'
import type { AgentRequest } from './agentRequest'
import { api } from './api'
import { refreshEffectCatalog, type EffectCard } from './effectCatalog'
import { plainError } from './errors'
import { t } from './i18n'
import { assetName } from './media'
import { sequenceShown } from './timeline/act'
import { HUMAN, useStudio } from './store'

/** The selected clips that show a picture (effects are for those). */
export function pictureClips(): ClipItem[] {
  const st = useStudio.getState()
  const items = sequenceShown(st)?.tracks.flatMap((tr) => tr.items) ?? []
  return items.filter((i): i is ClipItem => i.type === 'clip' && st.selection.includes(i.id) && (st.project?.assets[i.asset]?.kind ?? 'audio') !== 'audio')
}

function settingsOf(specs: readonly SettingSpec[]): Record<string, SettingValue> {
  return Object.fromEntries(specs.map((s) => [s.name, s.default]))
}

/** The playhead's place on a clip; off the clip, its nearest end. */
const onClip = (item: ClipItem): number => Math.min(itemEnd(item) - 1, Math.max(item.start, useStudio.getState().playhead))

/** The key time of a clip at the playhead. */
const keyTimeOf = (item: ClipItem): number => itemKeyFrame(item, onClip(item) - item.start)

/** What Make with agent asks for: a new effect for `clip`, or one for no clip yet. */
export function effectRequest(clip: ClipItem | undefined, what: string): AgentRequest {
  const st = useStudio.getState()
  const m = t().effects
  if (!clip) return { text: m.describeAny + what, at: st.playhead, itemIds: [] }
  const asset = st.project?.assets[clip.asset]
  return { text: m.describeDraft(asset ? assetName(asset) : clip.asset) + what, at: onClip(clip), itemIds: [clip.id] }
}

/** A preset by its kind, or a page by its card, on the clips selected. */
export async function addEffectToSelected(what: PresetEffect['effect'] | EffectCard): Promise<void> {
  const st = useStudio.getState()
  const m = t().effects
  const ids = pictureClips().map((c) => c.id)
  if (ids.length === 0) return st.showToast(m.selectFirst)
  const sequence = st.currentSequence!
  let made: (item: ClipItem) => Omit<ClipEffect, 'id'> | undefined
  try {
    if (typeof what === 'string') {
      const fps = st.project!.fps
      const answers = new Map<string, Pick<PresetEffect, 'settings' | 'channels'>>()
      for (const c of pictureClips()) answers.set(c.id, await api.post('/api/presets/channels', { effect: what, at: keyTimeOf(c), fps }))
      made = (item) => {
        const a = answers.get(item.id)
        return a && ({ effect: what, on: true, settings: a.settings, channels: a.channels } as Omit<PresetEffect, 'id'>)
      }
    } else {
      const a = await api.post<{ path: string; header: EffectHeader }>('/api/effects/use', { use: what.use, actor: HUMAN })
      // Its card is read before it shows, so the inspector has its settings at once.
      await refreshEffectCatalog()
      made = () => ({ effect: a.path as PageEffect['effect'], on: true, settings: settingsOf(a.header.settings) })
    }
  } catch (e) {
    return useStudio.getState().showToast(m.addFailed(plainError(e, t())))
  }
  // The clips as they are now: the answer may have come after another edit.
  const now = useStudio.getState().sequences.get(sequence)?.tracks.flatMap((tr) => tr.items) ?? []
  const ops = now.flatMap((i): Op[] => {
    const fx = i.type === 'clip' && ids.includes(i.id) ? made(i) : undefined
    return i.type === 'clip' && fx ? [{ op: 'setItem', sequence, item: i.id, patch: { effects: [...(i.effects ?? []), { ...fx, id: newId('fx') }] }, expect: i.version } as Op] : []
  })
  if (ops.length) await useStudio.getState().applyLocal(ops)
}

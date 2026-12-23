// A picture out of the video, and a clip that stands still (Open-VFX-Studio-dev specs/2026-12-23-frames.md). The core makes
// both; here is which clip is meant and what shows once it is done.
import { itemEnd, type ClipItem } from '@ovs/project'
import { api } from '../api'
import { plainError } from '../errors'
import { t } from '../i18n'
import { HUMAN, useStudio, type StudioState } from '../store'
import { openLibrary } from '../workspace/state'
import { canEdit, note, sequenceShown } from './act'

/** The video clip at the playhead that would stand still: the chosen one, else the one in front. */
export function clipToHold(s: StudioState): ClipItem | undefined {
  const seq = sequenceShown(s)
  if (!seq || !canEdit(s)) return undefined
  const at = Math.round(s.playhead)
  const there = seq.tracks.flatMap((x) =>
    x.kind !== 'video' || x.locked ? [] : x.items.flatMap((i) => (i.type === 'clip' && i.start <= at && at < itemEnd(i) && s.project?.assets[i.asset]?.kind === 'video' ? [{ clip: i, hidden: x.muted }] : [])),
  )
  if (s.selection.length) return there.find((p) => s.selection.includes(p.clip.id))?.clip
  return there.filter((p) => !p.hidden).at(-1)?.clip
}

let working = false
/** One at a time: the picture takes a moment, and a second press would be made on what the first one changes. */
async function once(work: () => Promise<void>): Promise<void> {
  if (working) return
  working = true
  try {
    await work()
  } catch (err) {
    useStudio.getState().showToast(plainError(err, t()))
  } finally {
    working = false
  }
}

export const saveFrame = (): Promise<void> =>
  once(async () => {
    // The edit of a key still held down goes first: the core makes the picture.
    await useStudio.getState().sendHeld()
    const s = useStudio.getState()
    if (!canEdit(s) || !s.currentSequence) return
    const r = await api.post<{ name: string }>('/api/frames/save', { sequence: s.currentSequence, at: Math.round(s.playhead), actor: HUMAN })
    openLibrary('media')
    note(t().subtitles.saved(r.name))
  })

export const freezeFrame = (): Promise<void> =>
  once(async () => {
    await useStudio.getState().sendHeld()
    const s = useStudio.getState()
    const clip = clipToHold(s)
    if (!clip || !s.currentSequence) return
    const r = await api.post<{ item: string }>('/api/frames/hold', { sequence: s.currentSequence, item: clip.id, expect: clip.version, at: Math.round(s.playhead), actor: HUMAN })
    const now = useStudio.getState()
    if (now.currentSequence === s.currentSequence) now.setSelection([r.item])
  })

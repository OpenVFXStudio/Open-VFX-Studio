// "Picture quality" in the Effects tab: the clip's picture drawn larger by a model (vfx/upscale.rs in the core), to a size
// chosen by what the clip needs or as so many times its own.
import { useEffect, useState } from 'react'
import type { ClipItem } from '@ovs/project'
import { api } from '../api'
import { useT } from '../i18n'
import { NeedsModelMark } from '../needs/NeedsModel'
import type { Need } from '../needs/state'
import { HUMAN, useStudio } from '../store'
import { takenOff } from '../takenOff'
import { JobModel, type JobModels } from './JobModel'

const SIZES = ['project', '2x', '4x'] as const
type Size = (typeof SIZES)[number]
/** How large the clip can be made: width and height, or null where that size is not offered. */
type Can = { sizes: Record<Size, [number, number] | null>; seeThrough: boolean }

export function UpscaleSection({ clip, models, held, onModel, run }: { clip: ClipItem; models: JobModels['upscale-video']; held: boolean; onModel: (id: string) => void; run: (fn: () => Promise<unknown>, need: Need) => void }) {
  const m = useT()
  const sequence = useStudio((s) => s.currentSequence)
  const [can, setCan] = useState<Can | null>(null)
  const [asked, setAsked] = useState<Size>('project')
  useEffect(() => {
    let live = true
    api.get<Can>(`/api/vfx/upscale?sequence=${encodeURIComponent(sequence ?? '')}&item=${encodeURIComponent(clip.id)}`).then(
      (r) => live && setCan(r),
      () => live && setCan(null),
    )
    return () => {
      live = false
    }
  }, [sequence, clip.id, clip.version])

  const w = m.vfx.upscale
  const need: Need = { tool: w.go, job: 'upscale-video' }
  const offered = SIZES.filter((s) => can?.sizes?.[s])
  const size = offered.includes(asked) ? asked : offered[0]
  const start = async () => {
    const r = await api.post<{ kind?: string }>('/api/vfx/upscale', { item: clip.id, sequence, size, actor: HUMAN })
    // Made before: the clip shows it already.
    const said = r.kind ? m.vfx.started : takenOff(r, m)
    if (said) useStudio.getState().showToast(said)
  }
  return (
    <section aria-label={w.title}>
      <h3>{w.title}</h3>
      <div className="vfx-row">
        <select className="prop-select" aria-label={w.size} value={size ?? ''} disabled={held || !size} onChange={(e) => setAsked(e.target.value as Size)}>
          {offered.map((s) => (
            <option key={s} value={s}>
              {`${s === 'project' ? w.project : s} · ${can!.sizes[s]!.join(' x ')}`}
            </option>
          ))}
        </select>
        <button type="button" disabled={held || !size} onClick={() => run(start, need)}>
          {w.go}
        </button>
        <NeedsModelMark need={need} />
      </div>
      <JobModel tool={w.go} models={models} held={held} onPick={onModel} />
      <p className="muted">{!can || size ? (can && !can.sizes.project ? `${w.enough} ${w.hint}` : w.hint) : can.seeThrough ? w.seeThrough : w.tooLarge}</p>
    </section>
  )
}

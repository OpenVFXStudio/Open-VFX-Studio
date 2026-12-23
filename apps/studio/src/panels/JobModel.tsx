// Which installed model does a VFX tool's job (GET /api/vfx/models): its name, or a choice when several can. The choice is
// the person's, for every project (settings.json, jobModels).
import { useEffect, useState } from 'react'
import { api } from '../api'
import { plainError } from '../errors'
import { useT } from '../i18n'
import { useModelsAt } from '../needs/state'
import { useStudio } from '../store'

type Model = { id: string; name: string }
/** The jobs' installed models, the one that would do it first. */
export type JobModels = Partial<Record<'remove-object' | 'cut-out' | 'upscale-video' | 'frames-between', Model[]>>

export function useJobModels(): [JobModels, (job: keyof JobModels, model: string) => void] {
  const m = useT()
  const at = useModelsAt()
  const [models, set] = useState<JobModels>({})
  const take = (r: { jobs?: JobModels }) => set(r.jobs ?? {})
  useEffect(() => {
    let live = true
    api.get<{ jobs?: JobModels }>('/api/vfx/models').then(
      (r) => live && take(r),
      () => live && set({}),
    )
    return () => {
      live = false
    }
  }, [at])
  const pick = (job: keyof JobModels, model: string) => void api.post<{ jobs?: JobModels }>('/api/vfx/models', { job, model }).then(take, (e) => useStudio.getState().showToast(plainError(e, m)))
  return [models, pick]
}

export function JobModel({ tool, models, held, onPick }: { tool: string; models: Model[] | undefined; held: boolean; onPick: (id: string) => void }) {
  const m = useT()
  const now = models?.[0]
  if (!now) return null
  if (models.length === 1) return <p className="muted">{m.vfx.modelIs(now.name)}</p>
  // In a fixed order: the list from the core begins with the one in use.
  const names = [...models].sort((a, b) => a.name.localeCompare(b.name))
  return (
    <label className="vfx-row">
      <span>{m.vfx.model}</span>
      <select className="prop-select" aria-label={`${tool}: ${m.vfx.model}`} value={now.id} disabled={held} onChange={(e) => onPick(e.target.value)}>
        {names.map((n) => (
          <option key={n.id} value={n.id}>
            {n.name}
          </option>
        ))}
      </select>
    </label>
  )
}

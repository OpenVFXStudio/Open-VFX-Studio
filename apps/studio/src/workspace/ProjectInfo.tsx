// What the inspector shows with nothing selected: the project's own settings, and what is in it.
import { useMemo } from 'react'
import { itemEnd } from '@ovs/project'
import { canReveal, reveal } from '../desktop'
import { useT } from '../i18n'
import { useStudio } from '../store'
import { ProjectSettings } from './ProjectSettings'
import { timeCode } from '../timeline/time'

export function ProjectInfo() {
  const m = useT()
  const project = useStudio((s) => s.project)
  const dir = useStudio((s) => s.dir)
  const seq = useStudio((s) => (s.currentSequence ? s.sequences.get(s.currentSequence) : undefined))
  const made = useMemo(() => {
    const items = seq?.tracks.flatMap((t) => t.items) ?? []
    return { items: items.length, tracks: seq?.tracks.length ?? 0, end: items.reduce((e, i) => Math.max(e, itemEnd(i)), 0) }
  }, [seq])
  if (!project) return null
  const files = Object.values(project.assets).filter((a) => a.role !== 'mask').length
  const rows: [string, string][] = [
    [m.workspace.projectName, project.name],
    [m.workspace.length, timeCode(made.end, project.fps)],
    [m.workspace.contents, m.workspace.contentsOf(made.tracks, made.items)],
    [m.workspace.files, String(files)],
  ]
  return (
    <div className="props-panel project-info">
      <ProjectSettings />
      <dl>
        {rows.map(([k, v]) => (
          <div key={k}>
            <dt>{k}</dt>
            <dd title={v}>{v}</dd>
          </div>
        ))}
        {dir && (
          <div>
            <dt>{m.workspace.folder}</dt>
            <dd className="is-path" title={dir}>
              {dir}
            </dd>
          </div>
        )}
      </dl>
      {dir && canReveal() && (
        <button type="button" onClick={() => void reveal(`${dir}${dir.includes('/') ? '/' : '\\'}project.json`)}>
          {m.projectSettings.openFolder}
        </button>
      )}
      <p className="muted">{m.workspace.selectHint}</p>
    </div>
  )
}

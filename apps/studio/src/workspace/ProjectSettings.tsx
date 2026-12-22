// The project's size and frame rate, in the inspector while nothing is selected.
import { nothingPlaced } from '@ovs/project'
import { useEffect, useState, type FormEvent } from 'react'
import { useT } from '../i18n'
import { agentBusy, useStudio } from '../store'
import { changeProject, inShape, pixels, RATES, SHAPES, shapeOf } from './projectSize'

export function ProjectSettings() {
  const m = useT().projectSettings
  const width = useStudio((s) => s.project?.width ?? 0)
  const height = useStudio((s) => s.project?.height ?? 0)
  const fps = useStudio((s) => s.project?.fps ?? 0)
  const empty = useStudio((s) => nothingPlaced(s.sequences.values()))
  const held = useStudio(agentBusy)
  const [typed, setTyped] = useState({ width: String(width), height: String(height) })
  const [busy, setBusy] = useState(false)
  // Another size (undo, an agent, a shape chosen here) shows in the fields.
  useEffect(() => setTyped({ width: String(width), height: String(height) }), [width, height])

  const change = async (patch: Parameters<typeof changeProject>[0]) => {
    setBusy(true)
    await changeProject(patch)
    setBusy(false)
  }
  const [w, h] = [pixels(typed.width), pixels(typed.height)]
  const other = typed.width.trim() !== String(width) || typed.height.trim() !== String(height)
  const ready = other && w !== null && h !== null && (w !== width || h !== height)
  const submit = (e: FormEvent) => {
    e.preventDefault()
    if (ready && !busy) void change({ width: w, height: h })
  }
  const shape = shapeOf({ width, height })
  const off = busy || held
  const rates = RATES.includes(fps) ? RATES : [...RATES, fps].sort((a, b) => a - b)

  return (
    <div className="project-settings">
      <form className="ps-size" onSubmit={submit} aria-labelledby="ps-size-label">
        <span id="ps-size-label" className="ps-label">
          {m.size}
        </span>
        <div className="ps-shapes" role="group" aria-labelledby="ps-size-label">
          {SHAPES.map((s) => (
            <button key={s.id} type="button" aria-pressed={shape === s} disabled={off} title={m.shapes[s.id]} aria-label={`${s.id}, ${m.shapes[s.id]}`} onClick={() => shape !== s && void change(inShape(s, { width, height }))}>
              <i style={{ aspectRatio: `${s.w} / ${s.h}`, ...(s.w >= s.h ? { width: 16 } : { height: 16 }) }} />
              {s.id}
            </button>
          ))}
        </div>
        <div
          className="ps-numbers"
          onKeyDown={(e) => {
            if (e.key !== 'Escape' || !other) return
            e.stopPropagation()
            setTyped({ width: String(width), height: String(height) })
          }}
        >
          <input inputMode="numeric" aria-label={m.width} value={typed.width} disabled={off} aria-invalid={w === null} onChange={(e) => setTyped({ ...typed, width: e.target.value })} onFocus={(e) => e.target.select()} />
          <span aria-hidden="true">×</span>
          <input inputMode="numeric" aria-label={m.height} value={typed.height} disabled={off} aria-invalid={h === null} onChange={(e) => setTyped({ ...typed, height: e.target.value })} onFocus={(e) => e.target.select()} />
          {other && (
            <button type="submit" disabled={!ready || off}>
              {m.apply}
            </button>
          )}
        </div>
        <p className="muted">{w === null || h === null ? m.range : m.sizeHint}</p>
      </form>
      <div className="ps-rate">
        <label className="ps-label" htmlFor="ps-fps">
          {m.frameRate}
        </label>
        <select id="ps-fps" value={fps} disabled={off || !empty} aria-describedby={empty ? undefined : 'ps-fps-why'} onChange={(e) => void change({ fps: Number(e.target.value) })}>
          {rates.map((r) => (
            <option key={r} value={r}>
              {m.fps(Math.round(r * 1000) / 1000)}
            </option>
          ))}
        </select>
        {!empty && (
          <p id="ps-fps-why" className="muted">
            {m.rateFixed}
          </p>
        )}
      </div>
    </div>
  )
}

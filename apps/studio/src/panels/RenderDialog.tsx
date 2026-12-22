// Render options (Open-VFX-Studio-dev specs/2026-12-12-render-dialog-design.md): the output's size in the project's shape,
// a quality and where to save, then Render. The last size and quality are kept on this computer.
import { useRef, useState, type FormEvent } from 'react'
import { useFocusBack } from '../ui/Leave'
import { api } from '../api'
import { plainError } from '../errors'
import { suggestedRenderPath } from '../actions'
import { hasPickers, pick } from '../desktop'
import { t as words, useT } from '../i18n'
import { useStudio } from '../store'
import { trackCalled } from '../timeline/rows'

type Quality = 'standard' | 'high' | 'small'
/** A size is the output's short side; 0 is the project's own size. */
type Size = 0 | 720 | 1440 | 2160
const SIZES: Size[] = [720, 0, 1440, 2160]
const QUALITIES: Quality[] = ['standard', 'high', 'small']
export const RENDER_OPTIONS_KEY = 'ovs.renderOptions'

/** Width × height of a short side `short` in the shape `w` × `h` (both even). */
export function sizeIn(short: number, w: number, h: number): [number, number] {
  const even = (n: number) => Math.round(n / 2) * 2
  const long = even((short * Math.max(w, h)) / Math.min(w, h))
  return h > w ? [even(short), long] : [long, even(short)]
}

function remembered(): { size: Size; quality: Quality } {
  try {
    const v = JSON.parse(localStorage.getItem(RENDER_OPTIONS_KEY) ?? '{}') as { size?: number; quality?: string }
    return {
      size: SIZES.includes(v.size as Size) ? (v.size as Size) : 0,
      quality: QUALITIES.includes(v.quality as Quality) ? (v.quality as Quality) : 'standard',
    }
  } catch {
    return { size: 0, quality: 'standard' }
  }
}

export function RenderDialog({ onClose }: { onClose: () => void }) {
  const m = useT()
  const r = m.renderDialog
  const lang = useStudio((s) => s.lang)
  const project = useStudio((s) => s.project)
  const dir = useStudio((s) => s.dir)
  const tracks = useStudio((s) => (s.project ? s.sequences.get(s.project.mainSequence)?.tracks : undefined))
  // Solo is kept in the project and holds in the render, so a track left on solo is said here.
  const solo = tracks?.some((t) => t.solo) ? tracks.flatMap((t, i) => (t.solo && !t.muted ? [trackCalled(tracks, i)] : [])) : null
  const [size, setSize] = useState<Size>(() => remembered().size)
  const [quality, setQuality] = useState<Quality>(() => remembered().quality)
  const [path, setPath] = useState(() => suggestedRenderPath(dir, project?.name) ?? '')
  const [busy, setBusy] = useState(false)
  const ref = useRef<HTMLDivElement>(null)
  useFocusBack(ref, () => ref.current?.querySelector<HTMLButtonElement>('button[type=submit]'))
  const [pw, ph] = [project?.width ?? 1920, project?.height ?? 1080]
  const projectShort = Math.min(pw, ph)
  // A fixed size equal to the project's own is shown once, as the project's.
  const sizes = SIZES.filter((s) => s === 0 || s !== projectShort)

  const choose = async () => {
    const [p] = await pick({ kind: 'renderTo', lang, ...(path.trim() ? { defaultPath: path.trim() } : {}) })
    if (p) setPath(p)
  }
  const submit = async (e: FormEvent) => {
    e.preventDefault()
    if (!path.trim() || busy) return
    setBusy(true)
    localStorage.setItem(RENDER_OPTIONS_KEY, JSON.stringify({ size, quality }))
    try {
      await api.post('/api/render', { outFile: path.trim(), ...(size ? { size } : {}), quality })
      useStudio.getState().setTab('jobs')
      onClose()
    } catch (err) {
      useStudio.getState().showToast(plainError(err, words()))
    } finally {
      setBusy(false)
    }
  }

  return (
    <div className="dialog-backdrop" onClick={onClose}>
      <div
        ref={ref}
        role="dialog"
        aria-modal="true"
        aria-labelledby="render-title"
        tabIndex={-1}
        className="dialog new-project render-dialog"
        onClick={(e) => e.stopPropagation()}
        onKeyDown={(e) => {
          if (e.key !== 'Escape') return
          e.stopPropagation()
          onClose()
        }}
      >
        <h2 id="render-title">{r.title}</h2>
        <form onSubmit={(e) => void submit(e)}>
          <div className="dialog-body scroll-area np-fields">
            {/* Short fixed sets: radio pills, every option visible, one click (DESIGN.md §5). */}
            <span id="render-size" className="np-label">{r.size}</span>
            <div role="radiogroup" aria-labelledby="render-size" className="gen-pills np-pills">
              {sizes.map((s) => {
                const [w, h] = s === 0 ? [pw, ph] : sizeIn(s, pw, ph)
                return (
                  <label key={s} className={size === s ? 'gen-pill on' : 'gen-pill'}>
                    <input type="radio" name="render-size" value={s} checked={size === s} onChange={() => setSize(s)} />
                    {`${s === 0 ? r.project : r.short[s]} · ${w}×${h}`}
                  </label>
                )
              })}
            </div>
            <span id="render-quality" className="np-label">{r.quality}</span>
            <div role="radiogroup" aria-labelledby="render-quality" className="gen-pills np-pills">
              {QUALITIES.map((q) => (
                <label key={q} className={quality === q ? 'gen-pill on' : 'gen-pill'}>
                  <input type="radio" name="render-quality" value={q} checked={quality === q} onChange={() => setQuality(q)} />
                  {r.qualities[q]}
                </label>
              ))}
            </div>
            <label htmlFor="render-path">{r.saveTo}</label>
            <div className="np-row">
              <input id="render-path" value={path} onChange={(e) => setPath(e.target.value)} />
              {hasPickers() && (
                <button type="button" onClick={() => void choose()}>
                  {r.choose}
                </button>
              )}
            </div>
            {solo && <p className="render-solo">{r.solo(solo)}</p>}
          </div>
          <div className="np-actions">
            <button type="button" onClick={onClose}>
              {r.cancel}
            </button>
            <button type="submit" className="primary" disabled={!path.trim() || busy}>
              {r.render}
            </button>
          </div>
        </form>
      </div>
    </div>
  )
}

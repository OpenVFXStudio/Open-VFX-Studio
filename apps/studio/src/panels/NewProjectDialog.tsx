// New project: name, folder (typed, or the system folder picker in the desktop app), format and frame rate. It opens
// filled in: a free name, and a folder of that name where the person's projects are.
import { useEffect, useRef, useState, type FormEvent } from 'react'
import { useFocusBack } from '../ui/Leave'
import { createProject } from '../actions'
import { baseName, hasPickers, pick } from '../desktop'
import { useT } from '../i18n'
import { DEFAULT_FPS, suggestProject } from '../newProject'
import { useStudio } from '../store'
import { useStylesList } from '../styles'
import { Backdrop } from '../ui/Backdrop'

type Format = 'landscape' | 'vertical' | 'square' | 'uhd' | 'custom'

/** Width × height of each preset (Custom takes what the user types). */
const SIZES: Record<Exclude<Format, 'custom'>, [number, number]> = {
  landscape: [1920, 1080],
  vertical: [1080, 1920],
  square: [1080, 1080],
  uhd: [3840, 2160],
}
const FORMATS: Format[] = ['landscape', 'vertical', 'square', 'uhd', 'custom']
const RATES = [24, 25, 30, 50, 60]

/** A typed size: a whole number of pixels from 16 to 8192, else null. */
const pixels = (v: string): number | null => {
  const n = Number(v)
  return Number.isInteger(n) && n >= 16 && n <= 8192 ? n : null
}

export function NewProjectDialog({ onClose }: { onClose: () => void }) {
  const m = useT()
  const lang = useStudio((s) => s.lang)
  const [name, setName] = useState(m.newProject.untitled)
  const [named, setNamed] = useState(false)
  const [dir, setDir] = useState('')
  /** The person said a folder; until then it follows the name. */
  const [placed, setPlaced] = useState(false)
  const [format, setFormat] = useState<Format>('landscape')
  const [width, setWidth] = useState('1920')
  const [height, setHeight] = useState('1080')
  const [fps, setFps] = useState(DEFAULT_FPS)
  const [busy, setBusy] = useState(false)
  const [style, setStyle] = useState('')
  const styles = useStylesList()?.styles ?? []
  const ref = useRef<HTMLDivElement>(null)
  useFocusBack(ref, () => ref.current?.querySelector<HTMLInputElement>('input'))

  useEffect(() => ref.current?.querySelector<HTMLInputElement>('#np-name')?.select(), [])
  useEffect(() => {
    if (placed || !name.trim()) return
    let here = true
    // After a pause in the typing.
    const wait = setTimeout(() => {
      suggestProject(name.trim())
        .then((s) => {
          if (!here || !s.dir) return
          setDir(s.dir)
          if (!named) setName(s.name)
        })
        .catch(() => {})
    }, named ? 150 : 0)
    return () => {
      here = false
      clearTimeout(wait)
    }
  }, [name, named, placed])

  /** A new folder also names the project, until the user types a name of their own. */
  const takeDir = (d: string) => {
    setDir(d)
    setPlaced(true)
    if (!named) setName(baseName(d.trim()))
  }
  const choose = async () => {
    const [d] = await pick({ kind: 'newProject', lang })
    if (d) takeDir(d)
  }
  const size: [number, number] | null =
    format === 'custom' ? (pixels(width) !== null && pixels(height) !== null ? [pixels(width)!, pixels(height)!] : null) : SIZES[format]
  const ready = (dir.trim() !== '' || !placed) && name.trim() !== '' && size !== null && !busy

  const submit = async (e: FormEvent) => {
    e.preventDefault()
    if (!ready || !size) return
    setBusy(true)
    const ok = await createProject({ ...(placed ? { dir: dir.trim() } : {}), name: name.trim(), fps, width: size[0], height: size[1], ...(style && styles.some((s) => s.id === style) ? { style } : {}) })
    setBusy(false)
    if (ok) onClose()
  }

  return (
    <Backdrop onClose={onClose}>
      <div
        ref={ref}
        role="dialog"
        aria-modal="true"
        aria-labelledby="new-project-title"
        tabIndex={-1}
        className="dialog new-project"
        onClick={(e) => e.stopPropagation()}
        onKeyDown={(e) => {
          if (e.key !== 'Escape') return
          e.stopPropagation()
          onClose()
        }}
      >
        <h2 id="new-project-title">{m.newProject.title}</h2>
        <form onSubmit={(e) => void submit(e)}>
          <div className="dialog-body scroll-area np-fields">
            <label htmlFor="np-name">{m.newProject.name}</label>
            <input
              id="np-name"
              value={name}
              onChange={(e) => {
                setName(e.target.value)
                setNamed(true)
              }}
            />
            <label htmlFor="np-dir">{m.newProject.folder}</label>
            <div className="np-row">
              <input id="np-dir" value={dir} placeholder={m.newProject.folderHint} onChange={(e) => takeDir(e.target.value)} />
              {hasPickers() && (
                <button type="button" onClick={() => void choose()}>
                  {m.newProject.choose}
                </button>
              )}
            </div>
            {/* Short fixed sets: radio pills, every option visible, one click (DESIGN.md §5). */}
            <span id="np-format" className="np-label">{m.newProject.format}</span>
            <div role="radiogroup" aria-labelledby="np-format" className="gen-pills np-pills">
              {FORMATS.map((f) => (
                <label key={f} className={format === f ? 'gen-pill on' : 'gen-pill'}>
                  <input type="radio" name="np-format" value={f} checked={format === f} onChange={() => setFormat(f)} />
                  {m.newProject[f]}
                </label>
              ))}
            </div>
            {format === 'custom' && (
              <div className="np-row np-size">
                <label htmlFor="np-width">{m.newProject.width}</label>
                <input id="np-width" inputMode="numeric" value={width} aria-invalid={pixels(width) === null} onChange={(e) => setWidth(e.target.value)} />
                <span aria-hidden="true">×</span>
                <label htmlFor="np-height">{m.newProject.height}</label>
                <input id="np-height" inputMode="numeric" value={height} aria-invalid={pixels(height) === null} onChange={(e) => setHeight(e.target.value)} />
              </div>
            )}
            <span id="np-fps" className="np-label">{m.newProject.frameRate}</span>
            <div role="radiogroup" aria-labelledby="np-fps" className="gen-pills np-pills">
              {RATES.map((r) => (
                <label key={r} className={fps === r ? 'gen-pill on' : 'gen-pill'}>
                  <input type="radio" name="np-fps" value={r} checked={fps === r} onChange={() => setFps(r)} />
                  {m.newProject.fps(r)}
                </label>
              ))}
            </div>
            {/* The user's own list is open-ended: a select (DESIGN.md §5). With no styles saved there is nothing to choose. */}
            {styles.length > 0 && (
              <>
                <label htmlFor="np-style">{m.styles.forProject.field}</label>
                <select id="np-style" value={style} onChange={(e) => setStyle(e.target.value)}>
                  <option value="">{m.styles.forProject.none}</option>
                  {styles.map((s) => (
                    <option key={s.id} value={s.id}>
                      {s.name}
                    </option>
                  ))}
                </select>
              </>
            )}
          </div>
          <div className="np-actions">
            <button type="button" onClick={onClose}>
              {m.newProject.cancel}
            </button>
            <button type="submit" className="primary" disabled={!ready}>
              {m.newProject.create}
            </button>
          </div>
        </form>
      </div>
    </Backdrop>
  )
}

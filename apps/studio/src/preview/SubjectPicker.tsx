// The Select tool (VFX): click the subject (Alt-click leaves a part out) or drag a box on the preview; the mask of
// what is picked shows over the clip at once (SAM kept loaded by the core); "Track through the clip" follows it.
// The tool opens at once and takes the clicks alone (the review tools step aside); while SAM loads a click is kept.
// Over the clip it shows the very frame SAM picks on, placed as the clip is, so what is clicked is what is picked.
import { useEffect, useRef, useState, type MouseEvent as ReactMouseEvent } from 'react'
import { getMediaToken } from '../api'
import { useT } from '../i18n'
import { useStudio } from '../store'
import { clipValuesAt } from '@ovs/project/values'
import { clipLength } from '@ovs/project/timemap'
import { clipPoint, cancelPick, pickAt, trackPick, type PickPoint, type PickTarget } from '../vfx'
import { placeStyle } from './player'
import { shownSize } from '../shownSize'
import { takesEscape } from './toolEscape'

const r4 = (n: number) => Math.round(Math.min(1, Math.max(0, n)) * 1e4) / 1e4
const pct = (n: number) => `${Math.round(n * 1e6) / 1e4}%`
const mediaSrc = (path: string, mt: string) => `/media/${path.split('/').map(encodeURIComponent).join('/')}?mt=${encodeURIComponent(mt)}`

export function SubjectPicker() {
  const pick = useStudio((s) => s.vfxPick)
  const project = useStudio((s) => s.project)
  const seq = useStudio((s) => (s.currentSequence ? s.sequences.get(s.currentSequence) : undefined))
  const ref = useRef<HTMLDivElement>(null)
  const from = useRef<{ x: number; y: number } | null>(null)
  const [points, setPoints] = useState<PickPoint[]>([])
  const [target, setTarget] = useState<PickTarget | null>(null)
  const [off, setOff] = useState(false)
  const [frameSize, setFrameSize] = useState<{ w: number; h: number } | null>(null)
  const [mt, setMt] = useState<string | null>(null)
  const m = useT()

  useEffect(() => {
    void getMediaToken().then(setMt).catch(() => undefined)
    const onKey = (e: KeyboardEvent) => {
      if (useStudio.getState().vfxPick && takesEscape(e)) void cancelPick()
    }
    window.addEventListener('keydown', onKey, true)
    return () => window.removeEventListener('keydown', onKey, true)
  }, [])

  // Each pick starts clean: the clicks of the last one (maybe on another clip) are not sent again. The same start
  // going from loading to ready keeps the click made meanwhile.
  const key = pick ? (pick.attempt ?? pick.session) : null
  useEffect(() => {
    setPoints([])
    setTarget(null)
    setOff(false)
    setFrameSize(null)
  }, [key])

  if (!pick || !project) return null
  const clip = seq?.tracks.flatMap((t) => t.items).find((i) => i.id === pick.item)
  const placed = clip && clip.type === 'clip' ? clip : undefined
  const asset = placed ? project.assets[placed.asset] : undefined
  const W = project.width
  const H = project.height
  // The picture's shape: the frame SAM got once it has loaded (a phone video's turn is in it), else the file's.
  const file = shownSize(asset)
  const aw = frameSize?.w ?? file?.w ?? W
  const ah = frameSize?.h ?? file?.h ?? H
  // Where the clip is on the frame it picks on (its values there, at the frame the core takes: clamped to the clip),
  // with its flips: the frame shown is placed as the preview draws the clip and where a click lands, as the core's
  // vfx::geometry maps it, so what is clicked is what is picked. Shown whole (no fade) and unblended.
  const frame = placed ? Math.min(Math.max(Math.round(pick.atSec * project.fps), placed.start), placed.start + clipLength(placed) - 1) : 0
  const v = placed ? clipValuesAt(placed, frame) : null
  const flips = { ...(placed?.transform.flipX ? { flipX: true } : {}), ...(placed?.transform.flipY ? { flipY: true } : {}) }
  const at4 = v ? { ...v, opacity: 1, ...flips } : null
  const place = at4 ? placeStyle(at4, flips, { w: aw, h: ah }, W, H) : null

  // A steadied clip shows its frames moved.
  const s = pick.steadied
  const moved = s ? { transform: `translate(${s.x * 100}%, ${s.y * 100}%) rotate(${s.turn}rad) scale(${s.size})` } : undefined

  const at = (e: { clientX: number; clientY: number }) => {
    const r = ref.current!.getBoundingClientRect()
    return { x: r4((e.clientX - r.left) / (r.width || 1)), y: r4((e.clientY - r.top) / (r.height || 1)) }
  }
  const down = (e: ReactMouseEvent) => {
    if (e.button === 0) from.current = at(e)
  }
  const up = (e: ReactMouseEvent) => {
    const a = from.current
    from.current = null
    if (!a) return
    const b = at(e)
    let t: PickTarget
    if (Math.abs(b.x - a.x) < 0.005 && Math.abs(b.y - a.y) < 0.005) {
      // A click off the clip's picture would be refused by the core: say so here, at once.
      if (at4 && !clipPoint(b, at4, W, H, aw, ah)) {
        setOff(true)
        return
      }
      const next = [...points, { x: b.x, y: b.y, keep: !e.altKey }]
      setPoints(next)
      t = { points: next }
    } else {
      setPoints([])
      t = { box: { x: Math.min(a.x, b.x), y: Math.min(a.y, b.y), w: r4(Math.abs(b.x - a.x)), h: r4(Math.abs(b.y - a.y)) } }
    }
    setOff(false)
    setTarget(t)
    void pickAt(t)
  }
  const loading = !pick.session
  const hint = loading ? (pick.queued ? m.vfx.loadingKept : m.vfx.loading) : off ? m.vfx.offClip : m.vfx.pickHint
  return (
    <div ref={ref} data-testid="subject-picker" className={`subject-picker${loading ? ' loading' : ''}`} onMouseDown={down} onMouseUp={up}>
      {place && mt && (pick.frame || pick.mask) && (
        <div className="subject-place" style={place.box}>
          {/* The flip goes on an inner box, as in the preview: the frame and mask are the source's own way round. */}
          <div style={place.inner}>
            {pick.frame && (
              <img
                data-testid="subject-frame"
                className="subject-frame"
                style={moved}
                alt=""
                draggable={false}
                src={mediaSrc(pick.frame, mt)}
                onLoad={(e) => {
                  const i = e.currentTarget
                  if (i.naturalWidth && i.naturalHeight) setFrameSize({ w: i.naturalWidth, h: i.naturalHeight })
                }}
              />
            )}
            {pick.mask && <img data-testid="subject-mask" className="subject-mask" style={moved} alt="" draggable={false} src={mediaSrc(pick.mask, mt)} />}
          </div>
        </div>
      )}
      <div className="subject-bar" onMouseDown={(e) => e.stopPropagation()} onMouseUp={(e) => e.stopPropagation()}>
        <span className={loading ? 'sweep' : undefined} role="status">
          {hint}
        </span>
        <button type="button" className="primary" title={m.vfx.trackHint} disabled={!target || loading} onClick={() => target && void trackPick(target)}>
          {m.vfx.track}
        </button>
        <button type="button" onClick={() => void cancelPick()}>
          {m.vfx.cancel}
        </button>
      </div>
    </div>
  )
}

/** The found object the VFX tab points at (hovered in its list, else chosen): its box and number on the preview. */
export function FoundBox() {
  const show = useStudio((s) => s.vfxShow)
  const picking = useStudio((s) => s.vfxPick !== null)
  if (!show || picking) return null
  const b = show.box
  return (
    <div data-testid="found-box" className="found-box" aria-hidden="true" style={{ left: pct(b.x), top: pct(b.y), width: pct(b.w), height: pct(b.h) }}>
      <span>{show.n}</span>
    </div>
  )
}

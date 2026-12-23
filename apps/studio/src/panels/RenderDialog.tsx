// Render options (Open-VFX-Studio-dev specs/2026-12-12-render-dialog-design.md): the output's size in the project's shape,
// a quality and where to save, then Render; with an in / out range on the timeline, also the whole video or that range.
// The last size and quality are kept on this computer. Since stage 6 of the pro editor also where the video goes (a place
// with its own shape), its format, and how many exports are on their way (the Jobs panel has them).
import { useEffect, useRef, useState, type FormEvent } from 'react'
import { useFocusBack } from '../ui/Leave'
import { api } from '../api'
import { plainError } from '../errors'
import { suggestedRenderPath } from '../actions'
import { severalNamed } from '../timeline/timelines'
import { hasPickers, pick } from '../desktop'
import { t as words, useT } from '../i18n'
import { useStudio } from '../store'
import { CopyChapters } from '../timeline/CopyChapters'
import { contentEnd } from '../timeline/hitTest'
import { playSpan } from '../timeline/marks'
import { trackCalled } from '../timeline/rows'
import { openLibrary } from '../workspace/state'
import { barsIn, FORMATS, hasPicture, hasQuality, PLACE_SHAPE, PLACE_SIZE, PLACES, roughBytes, sizeOf, takesAlpha, withExt, type Format, type Place, type Quality } from './exportFormats'
import { useJobs } from './jobParts'
import { Backdrop } from '../ui/Backdrop'
import '../styles/media.css'
import { timeCode } from '../timeline/time'

/** A size is the output's short side; 0 is the project's own size. */
type Size = 0 | 360 | 480 | 720 | 1440 | 2160
const SIZES: Size[] = [720, 0, 1440, 2160]
/** A GIF at a video's size is too big to send to anyone. */
const GIF_SIZES: Size[] = [360, 480, 720, 0]
const QUALITIES: Quality[] = ['standard', 'high', 'small']
export const RENDER_OPTIONS_KEY = 'ovs.renderOptions'

/** Width × height of a short side `short` in the shape `w` × `h` (both even, an odd one a pixel more), as the core
 * makes it (`ovs_render::sized`): the project's own short side gives the project's size. */
export function sizeIn(short: number, w: number, h: number): [number, number] {
  const even = (n: number) => n + (n % 2)
  const long = even(Math.round((short * Math.max(w, h)) / Math.min(w, h)))
  return h > w ? [even(short), long] : [long, even(short)]
}

/** `12.5s`, `1m02.5s`, `1h02m03s`, as the core writes a time in a file's name (`ovs_render::part_file`). */
function nameTime(frame: number, fps: number): string {
  const c = Math.round((frame / fps) * 100)
  const [h, min, s] = [Math.floor(c / 360_000), Math.floor(c / 6000) % 60, Math.floor(c / 100) % 60]
  const part = c % 100 ? `.${String(c % 100).padStart(2, '0')}`.replace(/0$/, '') : ''
  const two = (n: number) => String(n).padStart(2, '0')
  if (h) return `${h}h${two(min)}m${two(s)}${part}s`
  return min ? `${min}m${two(s)}${part}s` : `${s}${part}s`
}
/** `out.mp4` → `out-part-12.5s-20s.mp4`: the name of a file that holds only frames `from` to `to` of the video. */
export function partFile(path: string, from: number, to: number, fps: number): string {
  const mark = `-part-${nameTime(from, fps)}-${nameTime(to, fps)}`
  return path.replace(/(\.[^./\\]*)?$/, (ext) => mark + ext)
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
  const tracks = useStudio((s) => s.sequences.get(s.currentSequence ?? '')?.tracks)
  // Solo is kept in the project and holds in the render, so a track left on solo is said here.
  const solo = tracks?.some((t) => t.solo) ? tracks.flatMap((t, i) => (t.solo && !t.muted ? [trackCalled(tracks, i)] : [])) : null
  // The in / out range, when it holds some of the video.
  const range = useStudio((s) => s.range)
  // The timeline that is open is the one exported: with several, the file's name says which.
  const timeline = useStudio(severalNamed)
  const sequence = useStudio((s) => s.currentSequence)
  const markers = useStudio((s) => (s.currentSequence ? s.sequences.get(s.currentSequence)?.markers : undefined))
  const end = contentEnd((tracks ?? []).filter((t) => !t.muted))
  const span = playSpan(range, end)
  const part = range && range.in < end && (span.from > 0 || span.to < end) ? span : null
  const [onlyPart, setOnlyPart] = useState(false)
  const chosen = onlyPart ? part : null
  // The range that was chosen is gone (the video now ends before it, or it was taken off): never the whole video instead
  // without a word. A range that has come to hold the whole video is the whole video.
  const gone = onlyPart && !part && !(range && range.in < end)
  const [size, setSize] = useState<Size>(() => remembered().size)
  const [quality, setQuality] = useState<Quality>(() => remembered().quality)
  // The suggested name says when the file is a part; one the user gave stays as it is.
  const [given, setPath] = useState<string | null>(null)
  const fps = project?.fps ?? 30
  const [place, setPlace] = useState<Place>('project')
  const [format, setFormat] = useState<Format>('h264')
  // H.265 only once the core says that this PC's graphics card can make it.
  const [formats, setFormats] = useState<Format[]>(() => FORMATS.filter((f) => f !== 'h265'))
  useEffect(() => {
    let open = true
    api
      .get<{ formats?: string[] }>('/api/render/formats')
      .then((r) => open && r.formats && setFormats(FORMATS.filter((f) => r.formats!.includes(f))))
      .catch(() => {})
    return () => {
      open = false
    }
  }, [])
  const [alphaOn, setAlpha] = useState(false)
  const alpha = alphaOn && takesAlpha(format)
  const spoken = tracks?.some((t) => t.kind === 'caption' && t.items.length > 0) ?? false
  const [subtitlesOn, setSubtitles] = useState(false)
  const subtitles = subtitlesOn && spoken
  const suggested = withExt(suggestedRenderPath(dir, project?.name, timeline) ?? '', format)
  // Lined up for several places, each file says which it is for.
  const forPlace = place !== 'project' && hasPicture(format) ? suggested.replace(/(\.[^./\\]*)$/, `-${place}$1`) : suggested
  const path = given ?? (chosen && suggested ? partFile(forPlace, chosen.from, chosen.to, fps) : forPlace)
  const [busy, setBusy] = useState(false)
  const ref = useRef<HTMLDivElement>(null)
  useFocusBack(ref, () => ref.current?.querySelector<HTMLButtonElement>('button[type=submit]'))
  const [pw, ph] = [project?.width ?? 1920, project?.height ?? 1080]
  const projectShort = Math.min(pw, ph)
  // A fixed size equal to the project's own is shown once, as the project's.
  const [gifSize, setGifSize] = useState<Size>(480)
  const isGif = format === 'gif'
  const sizes = isGif ? GIF_SIZES.filter((s) => s < projectShort) : SIZES.filter((s) => s === 0 || s !== projectShort)
  const shownSize = isGif ? (sizes.includes(gifSize) ? gifSize : 0) : size
  const [outW, outH] = place === 'project' ? sizeIn(shownSize || projectShort, pw, ph) : PLACE_SIZE[place]
  const frames = chosen ? chosen.to - chosen.from : end
  const about = sizeOf({ format, quality, alpha, width: outW, height: outH, fps, seconds: frames / fps })
  const bars = hasPicture(format) ? barsIn(place, pw, ph) : null

  const clock = (frame: number) => timeCode(frame, fps)

  const choose = async () => {
    const [p] = await pick({ kind: 'renderTo', lang, ...(format === 'h264' ? {} : { format }), ...(path.trim() ? { defaultPath: path.trim() } : {}) })
    if (p) setPath(p)
  }
  const changeFormat = (f: Format) => {
    setFormat(f)
    if (given !== null) setPath(withExt(given, f))
  }
  /** Starts it (it waits its turn while others are made); `stay`: the dialog stays, for the next one. */
  const start = async (stay: boolean) => {
    if (!path.trim() || busy || gone) return
    setBusy(true)
    localStorage.setItem(RENDER_OPTIONS_KEY, JSON.stringify({ size, quality }))
    try {
      await api.post('/api/render', {
        outFile: path.trim(),
        ...(timeline ? { sequence } : {}),
        ...(!hasPicture(format) ? {} : place === 'project' ? { size: shownSize || projectShort } : { preset: place }),
        ...(hasQuality(format) ? { quality } : {}),
        ...(format === 'h264' ? {} : { format }),
        ...(alpha ? { alpha } : {}),
        ...(subtitles ? { subtitles } : {}),
        ...(chosen ? { range: { in: chosen.from, out: chosen.to } } : {}),
      })
      if (stay) return
      openLibrary('jobs')
      onClose()
    } catch (err) {
      useStudio.getState().showToast(plainError(err, words()))
    } finally {
      setBusy(false)
    }
  }

  return (
    <Backdrop onClose={onClose}>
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
        <form
          onSubmit={(e: FormEvent) => {
            e.preventDefault()
            void start(false)
          }}
        >
          <div className="dialog-body scroll-area np-fields">
            {/* Short fixed sets: radio pills, every option visible, one click (DESIGN.md §5). */}
            {(part || gone) && (
              <>
                <span id="render-range" className="np-label">{r.range}</span>
                <div role="radiogroup" aria-labelledby="render-range" className="gen-pills np-pills">
                  {[false, true].map((only) => (
                    <label key={String(only)} className={onlyPart === only ? 'gen-pill on' : 'gen-pill'}>
                      <input type="radio" name="render-range" checked={onlyPart === only} onChange={() => setOnlyPart(only)} />
                      {only ? (part ? `${r.selected} · ${clock(part.from)}–${clock(part.to)}` : r.selected) : r.whole}
                    </label>
                  ))}
                </div>
                {gone && (
                  <p className="render-gone" role="alert">
                    {r.rangeGone}
                  </p>
                )}
              </>
            )}
            <span id="render-format" className="np-label">{r.format}</span>
            <div role="radiogroup" aria-labelledby="render-format" aria-describedby="render-format-note" className="gen-pills np-pills">
              {formats.map((f) => (
                <label key={f} className={format === f ? 'gen-pill on' : 'gen-pill'}>
                  <input type="radio" name="render-format" value={f} checked={format === f} onChange={() => changeFormat(f)} />
                  {r.formats[f]}
                </label>
              ))}
            </div>
            <p id="render-format-note" className="export-note">
              {r.formatNote[format]}
            </p>
            {hasPicture(format) && (
              <>
                <span id="render-place" className="np-label">{r.place}</span>
                <div role="radiogroup" aria-labelledby="render-place" className="gen-pills np-pills">
                  {PLACES.map((x) => (
                    <label key={x} className={place === x ? 'gen-pill on' : 'gen-pill'}>
                      <input type="radio" name="render-place" value={x} checked={place === x} onChange={() => setPlace(x)} />
                      {r.places[x]}
                    </label>
                  ))}
                </div>
                {place === 'project' ? (
                  <>
                    <span id="render-size" className="np-label">{r.size}</span>
                    <div role="radiogroup" aria-labelledby="render-size" className="gen-pills np-pills">
                      {sizes.map((s) => {
                        const [w, h] = sizeIn(s || projectShort, pw, ph)
                        return (
                          <label key={s} className={shownSize === s ? 'gen-pill on' : 'gen-pill'}>
                            <input type="radio" name="render-size" value={s} checked={shownSize === s} onChange={() => (isGif ? setGifSize(s) : setSize(s))} />
                            {`${s === 0 ? r.project : r.short[s]} · ${w}×${h}`}
                          </label>
                        )
                      })}
                    </div>
                  </>
                ) : (
                  <p className="export-note">
                    {r.placeSize(outW, outH, PLACE_SHAPE[place])}
                    {bars && ` ${r.bars[bars]} ${r.noBars(PLACE_SHAPE[place])}`}
                  </p>
                )}
              </>
            )}
            {hasQuality(format) && (
              <>
                <span id="render-quality" className="np-label">{r.quality}</span>
                <div role="radiogroup" aria-labelledby="render-quality" className="gen-pills np-pills">
                  {QUALITIES.map((q) => (
                    <label key={q} className={quality === q ? 'gen-pill on' : 'gen-pill'}>
                      <input type="radio" name="render-quality" value={q} checked={quality === q} onChange={() => setQuality(q)} />
                      {r.qualities[q]}
                    </label>
                  ))}
                </div>
              </>
            )}
            {takesAlpha(format) && (
              <label className="export-check">
                <input type="checkbox" checked={alphaOn} onChange={(e) => setAlpha(e.target.checked)} />
                {r.alpha}
              </label>
            )}
            {spoken && (
              <label className="export-check">
                <input type="checkbox" checked={subtitlesOn} onChange={(e) => setSubtitles(e.target.checked)} />
                {m.subtitles.beside}
              </label>
            )}
            <label htmlFor="render-path">{r.saveTo}</label>
            <div className="np-row">
              <input id="render-path" value={path} onChange={(e) => setPath(e.target.value)} />
              {hasPickers() && (
                <button type="button" onClick={() => void choose()}>
                  {r.choose}
                </button>
              )}
            </div>
            {about && <p className="export-note">{about.most ? r.sizeMost(roughBytes(about.bytes)) : r.sizeAbout(roughBytes(about.bytes))}</p>}
            {solo && format !== 'gif' && <p className="render-solo">{r.solo(solo)}</p>}
            {markers && hasPicture(format) && !gone && <CopyChapters markers={markers} fps={fps} from={chosen?.from ?? 0} to={chosen?.to ?? end} />}
            <ExportsLine onOpen={onClose} />
          </div>
          <div className="np-actions">
            <button type="button" onClick={onClose}>
              {r.cancel}
            </button>
            <button type="button" disabled={!path.trim() || busy || gone} onClick={() => void start(true)}>
              {r.addToQueue}
            </button>
            <button type="submit" className="primary" disabled={!path.trim() || busy || gone}>
              {r.render}
            </button>
          </div>
        </form>
      </div>
    </Backdrop>
  )
}

/** One line about the exports that run and wait; it opens Jobs, where they are. Nothing without any. */
function ExportsLine({ onOpen }: { onOpen: () => void }) {
  const m = useT()
  const exports = useJobs().filter((j) => j.kind === 'render')
  const count = (state: string) => exports.filter((j) => j.state === state).length
  const line = m.jobs.exports(count('running'), count('queued'))
  if (!line) return null
  return (
    <button
      type="button"
      className="exports-line"
      onClick={() => {
        openLibrary('jobs')
        onOpen()
      }}
    >
      {line}
      <svg width="12" height="12" viewBox="0 0 12 12" aria-hidden="true">
        <path d="M4.5 2.5 8 6l-3.5 3.5" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" />
      </svg>
    </button>
  )
}

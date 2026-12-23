// A file of the project in the viewer, in place of the timeline: its picture and sound, its own time, the part of it that is
// marked, and Insert and Overwrite. The timeline's own preview waits behind it (preview/Preview.tsx), with its keys: Space,
// J K L and the arrows are the file's while it is here (act.ts `sourceKey`).
import { useEffect, useRef, useState, type KeyboardEvent, type PointerEvent, type RefObject } from 'react'
import { markedPart, type Asset } from '@ovs/project'
import { assetUrl } from '../api'
import { useT } from '../i18n'
import { displayName, partOf } from '../media'
import { ASSET_DRAG_TYPE, ASSETS_DRAG_TYPE } from '../panels/MediaPanel'
import { SEEK_INTO_FRAME } from '../preview/player'
import { usePreviewPrefs } from '../preview/prefs'
import { Icon, PreviewVolume } from '../preview/Preview'
import { onEveryTick } from '../preview/ticker'
import { useStudio } from '../store'
import { command, tooltip, withKey, type CommandId } from '../timeline/commands'
import { carry } from '../timeline/incoming'
import { useAssetImages } from '../timeline/useAssetImages'
import { loudest } from '../timeline/wave'
import { Video } from '../ui/Video'
import { useOrbBeside } from '../workspace/orbRoom'
import { closeSource, flipSide, hasTime, leaveSource, moveMark, pauseSource, seekSource, stepSource, toggleSource } from './act'
import { hasBoth, useSource } from './shown'
import '../styles/source.css'
import { timeCode } from '../timeline/time'

/** `moved`: what changed the viewer's place in the window. */
export function SourceViewer({ mt, moved }: { mt: string | null; moved: unknown }) {
  const id = useSource((s) => s.asset)
  const asset = useStudio((s) => (id === null ? undefined : s.project?.assets[id]))
  // The timeline touched, or come to with the keys: that is what the viewer is for again.
  useEffect(() => {
    if (id === null) return
    const back = (e: Event) => e.target instanceof Element && e.target.closest('.timeline-wrap') && closeSource()
    document.addEventListener('pointerdown', back, true)
    document.addEventListener('focusin', back)
    return () => {
      document.removeEventListener('pointerdown', back, true)
      document.removeEventListener('focusin', back)
    }
  }, [id])
  return asset ? <ShownFile key={asset.id} asset={asset} mt={mt} moved={moved} /> : null
}

function ShownFile({ asset, mt, moved }: { asset: Asset; mt: string | null; moved: unknown }) {
  const m = useT()
  const fps = useStudio((s) => s.project?.fps ?? 30)
  const { at, rate, picture, sound } = useSource()
  const bar = useOrbBeside<HTMLDivElement>(moved)
  const { images, changed: _drawAgain } = useAssetImages()
  const timed = hasTime(asset)
  const peaks = asset.kind === 'image' ? undefined : images(asset.id)?.peaks
  const url = mt && assetUrl(asset.id, asset.proxy ? 'proxy' : 'original', mt)
  const time = (f: number) => timeCode(f, fps)
  const line = timed && <PlaceBar asset={asset} fps={fps} peaks={peaks} at={at} time={time} />
  return (
    <div className="source-viewer" data-testid="source-viewer">
      <div className="viewer-head source-head">
        <button type="button" className="source-back" title={withKey(m.media.source.back, 'escape')} onClick={leaveSource}>
          <Icon d="M15 5l-7 7 7 7" />
          {m.media.source.timeline}
        </button>
        <span className="source-name" title={asset.path}>
          {displayName(asset)}
        </span>
      </div>
      <div
        className={`preview-area source-area${asset.kind === 'audio' ? ' is-sound' : ''}`}
        // As from the library: onto the timeline.
        draggable={asset.kind !== 'audio'}
        onDragStart={(e) => {
          e.dataTransfer.setData(ASSET_DRAG_TYPE, asset.id)
          e.dataTransfer.setData(ASSETS_DRAG_TYPE, JSON.stringify([asset.id]))
          carry({ kind: 'assets', ids: [asset.id] })
          e.dataTransfer.effectAllowed = 'copy'
        }}
      >
        {url && (timed ? <Player asset={asset} url={url} fps={fps} /> : <img src={url} alt="" draggable={false} />)}
        {asset.kind === 'audio' && line}
      </div>
      {asset.kind !== 'audio' && line}
      <div ref={bar} className="transport source-transport">
        <div className="transport-time">
          {timed && (
            <>
              <span data-testid="source-time" className="timecode">
                {time(at).split(' (')[0]}
                <span className="timecode-frame">{` (${time(at).split(' (')[1]}`}</span>
                {rate !== 0 && rate !== 1 ? ` ${rate}x` : ''}
              </span>
              <span className="timecode-total">/ {time(asset.durationFrames).split(' (')[0]}</span>
            </>
          )}
        </div>
        <div role="group" aria-label={m.preview.playback} className="transport-group">
          {timed && (
            <>
              <Do id="sourceIn" d="M9 5H6v14h3M11 12h8" />
              <button className="icon step" aria-label={m.preview.previousFrame} title={withKey(m.preview.previousFrame, 'arrowleft')} onClick={() => stepSource(-1)}>
                <Icon d="M15 6l-7 6 7 6" />
              </button>
              <button className="icon play" aria-label={rate === 0 ? m.preview.play : m.preview.pause} title={withKey(rate === 0 ? m.preview.play : m.preview.pause, 'space')} onClick={toggleSource}>
                <Icon d={rate === 0 ? 'M8 5.5v13l11-6.5z' : 'M8 5h3v14H8zM13 5h3v14h-3z'} filled />
              </button>
              <button className="icon step" aria-label={m.preview.nextFrame} title={withKey(m.preview.nextFrame, 'arrowright')} onClick={() => stepSource(1)}>
                <Icon d="M9 6l7 6-7 6" />
              </button>
              <Do id="sourceOut" d="M15 5h3v14h-3M5 12h8" />
            </>
          )}
        </div>
        <div className="source-put">
          {hasBoth(asset) && (
            <div role="group" aria-label={m.media.source.take} className="transport-group source-sides">
              <button className="icon" aria-label={m.media.source.picture} title={m.media.source.picture} aria-pressed={picture} onClick={() => flipSide('picture')}>
                <Icon d="M4 5h16v14H4zM4 16l5-5 4 4 3-3 4 4" />
              </button>
              <button className="icon" aria-label={m.media.source.sound} title={m.media.source.sound} aria-pressed={sound} onClick={() => flipSide('sound')}>
                <Icon d="M4 10v4M8 7v10M12 4v16M16 8v8M20 10v4" />
              </button>
            </div>
          )}
          <Do id="insert" d="M5 5v14M19 5v14M12 5v9M8.5 10.5L12 14l3.5-3.5" named />
          <Do id="overwrite" d="M4 15h16v5H4zM12 3v8M8.5 7.5L12 11l3.5-3.5" named />
          {asset.kind !== 'image' && <PreviewVolume />}
        </div>
      </div>
    </div>
  )
}

/** One of the file's commands as a button (`named`: with its name, while there is room). */
function Do({ id, d, named = false }: { id: CommandId; d: string; named?: boolean }) {
  const m = useT()
  const enabled = useStudio((s) => command(id).enabled(s))
  const name = command(id).title(m)
  return (
    <button type="button" className={named ? 'source-do' : 'icon'} aria-label={name} title={tooltip(id, m)} disabled={!enabled} onClick={() => command(id).run?.()}>
      <Icon d={d} />
      {named && <span>{name}</span>}
    </button>
  )
}

/** The file's own <video> (a sound file's too, unseen): it plays by its own clock, and the place follows it. */
function Player({ asset, url, fps }: { asset: Asset; url: string; fps: number }) {
  const m = useT()
  const el = useRef<HTMLVideoElement>(null)
  const { rate, seeks } = useSource()
  const { volume, muted } = usePreviewPrefs()
  const [failed, setFailed] = useState(false)
  const goTo = (frame: number) => {
    if (el.current) el.current.currentTime = frame / fps + SEEK_INTO_FRAME
  }
  useEffect(() => setFailed(false), [url])
  useEffect(() => {
    if (el.current) Object.assign(el.current, { volume, muted })
  }, [volume, muted])
  // Also when another file takes its place (its small copy was made).
  useEffect(() => goTo(useSource.getState().at), [seeks, url])
  useEffect(() => {
    const v = el.current
    if (!v || rate === 0) return
    const last = asset.durationFrames - 1
    if (rate > 0) {
      v.playbackRate = rate
      v.play().catch((e: unknown) => {
        // Paused before it began: no failure.
        if ((e as { name?: string })?.name !== 'AbortError') pauseSource()
      })
    }
    let before = performance.now()
    let back = useSource.getState().at
    const end = onEveryTick((now) => {
      if (rate > 0) {
        useSource.setState({ at: Math.min(last, Math.floor(v.currentTime * fps + 1e-3)) })
        if (v.ended) seekSource(last)
        return
      }
      // Backwards from picture to picture, as fast as they come; silent.
      back = Math.max(0, back - (Math.max(0, now - before) / 1000) * fps * -rate)
      before = now
      if (back === 0) return seekSource(0)
      if (v.seeking) return
      useSource.setState({ at: Math.floor(back) })
      goTo(Math.floor(back))
    })
    return () => {
      end()
      v.pause()
    }
  }, [rate, url, fps, asset.durationFrames])
  return (
    <>
      <Video ref={el} src={url} playsInline preload="auto" onError={() => setFailed(true)} onLoadedMetadata={() => goTo(useSource.getState().at)} hidden={asset.kind === 'audio' || failed} />
      {failed && <p className="muted">{m.media.source.cannotPlay}</p>}
    </>
  )
}

/** The whole file as a line: its sound, the marked part, and the place in it. A press anywhere goes there. */
function PlaceBar({ asset, fps, peaks, at, time }: { asset: Asset; fps: number; peaks: number[] | undefined; at: number; time(f: number): string }) {
  const m = useT()
  const box = useRef<HTMLDivElement>(null)
  const length = asset.durationFrames
  const held = useStudio((s) => !command('sourceIn').enabled(s))
  /** A mark in the hand. */
  const [drag, setDrag] = useState<{ end: 'in' | 'out'; at: number } | null>(null)
  const stored = markedPart(asset.marks, fps, length)
  const whole = partOf(asset, fps)
  const part = drag ? { ...whole, [drag.end]: drag.at } : stored
  const pct = (f: number) => `${(f / length) * 100}%`
  const frameOf = (e: { clientX: number }): number => {
    const r = box.current!.getBoundingClientRect()
    return r.width ? ((e.clientX - r.left) / r.width) * length : 0
  }
  const seek = (e: PointerEvent) => {
    if (e.type === 'pointerdown') {
      if (e.button !== 0) return
      e.currentTarget.setPointerCapture?.(e.pointerId)
    } else if (!(e.buttons & 1) || drag) return
    seekSource(Math.floor(frameOf(e)))
  }
  const grip = (end: 'in' | 'out') => {
    const now = part![end]
    const name = command(end === 'in' ? 'sourceIn' : 'sourceOut').title(m)
    const clamp = (f: number) => (end === 'in' ? Math.max(0, Math.min(whole.out - 1, f)) : Math.max(whole.in + 1, Math.min(length, f)))
    const show = (f: number) => seekSource(end === 'in' ? f : f - 1)
    return (
      <div
        className={`source-grip ${end}`}
        role="slider"
        tabIndex={0}
        aria-label={name}
        title={`${name} · ${time(now)}`}
        aria-valuemin={end === 'in' ? 0 : whole.in + 1}
        aria-valuemax={end === 'in' ? whole.out - 1 : length}
        aria-valuenow={now}
        aria-valuetext={time(now)}
        style={{ left: pct(now) }}
        onPointerDown={(e) => {
          e.stopPropagation()
          if (e.button !== 0 || held) return
          e.currentTarget.setPointerCapture?.(e.pointerId)
          setDrag({ end, at: now })
          // The place pressed on the bar is that mark: I or O next is from there.
          show(now)
        }}
        onPointerMove={(e) => {
          if (drag?.end !== end) return
          e.stopPropagation()
          const to = clamp(Math.round(frameOf(e)))
          setDrag({ end, at: to })
          show(to)
        }}
        onPointerUp={() => {
          if (drag?.end !== end) return
          if (drag.at !== whole[end]) moveMark(asset, end, drag.at)
          setDrag(null)
        }}
        onPointerCancel={() => setDrag(null)}
        onKeyDown={(e: KeyboardEvent) => {
          const step = e.key === 'ArrowLeft' || e.key === 'ArrowDown' ? -1 : e.key === 'ArrowRight' || e.key === 'ArrowUp' ? 1 : 0
          if (!step || held || e.ctrlKey || e.altKey || e.metaKey) return
          e.preventDefault()
          e.stopPropagation()
          const to = clamp(now + step * (e.shiftKey ? 10 : 1))
          if (to === now) return
          moveMark(asset, end, to, true)
          show(to)
        }}
      />
    )
  }
  return (
    <div
      ref={box}
      className="source-line"
      data-testid="source-line"
      role="slider"
      tabIndex={0}
      aria-label={m.media.source.place}
      aria-valuemin={0}
      aria-valuemax={length - 1}
      aria-valuenow={at}
      aria-valuetext={time(at)}
      onPointerDown={seek}
      onPointerMove={seek}
    >
      {peaks && <Wave of={box} peaks={peaks} seconds={length / fps} />}
      {part && (
        <>
          <i className="source-off" style={{ left: 0, width: pct(part.in) }} />
          <i className="source-part" data-testid="source-part" style={{ left: pct(part.in), width: pct(part.out - part.in) }} />
          <i className="source-off" style={{ left: pct(part.out), right: 0 }} />
        </>
      )}
      <i className="source-at" style={{ left: pct(at) }} />
      {part && grip('in')}
      {part && grip('out')}
    </div>
  )
}

const PEAKS_PER_SEC = 100
/** The file's sound over the whole width of `of`. */
function Wave({ of, peaks, seconds }: { of: RefObject<HTMLElement>; peaks: number[]; seconds: number }) {
  const canvas = useRef<HTMLCanvasElement>(null)
  const theme = useStudio((s) => s.resolvedTheme)
  useEffect(() => {
    const paint = () => {
      const [c, box] = [canvas.current, of.current]
      const ctx = c?.getContext('2d')
      if (!c || !box || !ctx) return
      const dpr = window.devicePixelRatio || 1
      const [w, h] = [Math.round(box.clientWidth * dpr), Math.round(box.clientHeight * dpr)]
      c.width = w
      c.height = h
      ctx.fillStyle = getComputedStyle(c).color
      for (let x = 0; x < w; x++) {
        const [i0, i1] = [(x / w) * seconds * PEAKS_PER_SEC, ((x + 1) / w) * seconds * PEAKS_PER_SEC]
        const half = Math.max(0.5, loudest(peaks, Math.floor(i0), Math.max(Math.floor(i0) + 1, Math.ceil(i1))) * (h / 2 - 2))
        ctx.fillRect(x, h / 2 - half, 1, 2 * half)
      }
    }
    paint()
    if (typeof ResizeObserver === 'undefined' || !of.current) return
    const ro = new ResizeObserver(paint)
    ro.observe(of.current)
    return () => ro.disconnect()
  }, [of, peaks, seconds, theme])
  return <canvas ref={canvas} aria-hidden="true" />
}

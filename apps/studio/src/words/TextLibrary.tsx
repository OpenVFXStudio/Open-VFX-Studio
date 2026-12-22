// The text library: a tile for each text template, showing its own scene, still until the pointer (or the focus) is on it.
// A tile is dragged to the timeline, or added at the playhead with a double click, Enter or its plus. Takes no props.
import { useEffect, useRef, useState } from 'react'
import { getMediaToken } from '../api'
import { useT } from '../i18n'
import { agentBusy, useStudio } from '../store'
import { Icon } from './Icon'
import { addText, oneAtATime, restFrame, startProps, templates, TEXT_DRAG_TYPE, type Template } from './templates'
import '../styles/words.css'

export function TextLibrary() {
  const m = useT().words.texts
  const project = useStudio((s) => s.project)
  const [list, setList] = useState<Template[] | null>(null)
  const [failed, setFailed] = useState(false)
  const [mt, setMt] = useState<string | null>(null)
  useEffect(() => {
    let live = true
    templates().then((l) => live && setList(l), () => live && setFailed(true))
    getMediaToken().then((t) => live && setMt(t), () => undefined)
    return () => void (live = false)
  }, [])
  if (!project) return null
  if (failed) return <p className="words-note">{m.failed}</p>
  return (
    <div className="words-tiles" data-tall={project.height > project.width || undefined}>
      {list?.map((t) => <Tile key={t.name} t={t} mt={mt} W={project.width} H={project.height} fps={project.fps} />)}
      {list && <p className="words-note">{m.hint}</p>}
    </div>
  )
}

function Tile({ t, mt, W, H, fps }: { t: Template; mt: string | null; W: number; H: number; fps: number }) {
  const m = useT().words.texts
  const lang = useStudio((s) => s.lang)
  const held = useStudio(agentBusy)
  const [play, setPlay] = useState(false)
  const name = (lang === 'ko' && t.ko?.title) || t.title
  return (
    <div className="words-tile" onPointerEnter={() => setPlay(true)} onPointerLeave={() => setPlay(false)}>
      <button
        type="button"
        aria-label={name}
        draggable={!held}
        onDragStart={(e) => {
          e.dataTransfer.setData(TEXT_DRAG_TYPE, t.name)
          e.dataTransfer.effectAllowed = 'copy'
        }}
        onFocus={(e) => e.currentTarget.matches(':focus-visible') && setPlay(true)}
        onBlur={() => setPlay(false)}
        onDoubleClick={() => void addText(t.name)}
        onKeyDown={(e) => {
          if (e.key !== 'Enter') return
          e.preventDefault()
          void addText(t.name)
        }}
      >
        <span className="words-tile-picture" style={{ aspectRatio: `${W} / ${H}` }}>
          {mt && <ScenePicture key={`${lang} ${mt}`} t={t} mt={mt} W={W} H={H} fps={fps} lang={lang} play={play} />}
        </span>
        <span className="words-tile-name">{name}</span>
      </button>
      <button type="button" className="words-icon small words-tile-add" aria-label={m.add(name)} title={m.addHint} disabled={held} onClick={() => void addText(t.name)}>
        <Icon name="plus" />
      </button>
    </div>
  )
}

/** The template's page at the project's size, scaled to the tile: at rest where all of it is in, else played round. */
function ScenePicture({ t, mt, W, H, fps, lang, play }: { t: Template; mt: string; W: number; H: number; fps: number; lang: string; play: boolean }) {
  const frame = useRef<HTMLIFrameElement>(null)
  const [width, setWidth] = useState(0)
  const [ready, setReady] = useState(false)
  const length = Math.max(1, Math.round((t.durationSec ?? 4) * fps))
  const props = startProps(t, lang)
  const src = `/media/__ovs__/${encodeURIComponent(mt)}/__examples__/${encodeURIComponent(t.name)}?scene=1&duration=${length}&props=${encodeURIComponent(JSON.stringify(props))}`
  useEffect(() => {
    const box = frame.current?.parentElement
    if (!box || typeof ResizeObserver === 'undefined') return
    const ro = new ResizeObserver(() => setWidth(box.clientWidth))
    ro.observe(box)
    return () => ro.disconnect()
  }, [])
  const [page] = useState(() => oneAtATime((f) => frame.current?.contentWindow?.postMessage({ type: 'ovs:seek', id: t.name, frame: f }, '*')))
  useEffect(() => {
    const drawn = (e: MessageEvent) => {
      if (e.source === frame.current?.contentWindow && (e.data as { type?: string } | null)?.type === 'ovs:seeked') page.done()
    }
    window.addEventListener('message', drawn)
    return () => window.removeEventListener('message', drawn)
  }, [page])
  useEffect(() => {
    if (!ready) return
    page.want(restFrame(length))
    if (!play) return
    let from: number | null = null
    let last = -1
    let next = requestAnimationFrame(function tick(now) {
      from ??= now
      const f = Math.floor(((now - from) / 1000) * fps) % length
      if (f !== last) page.want((last = f))
      next = requestAnimationFrame(tick)
    })
    return () => cancelAnimationFrame(next)
  }, [ready, play, length, fps, page])
  return <iframe ref={frame} title={t.title} src={src} tabIndex={-1} aria-hidden="true" sandbox="allow-scripts" onLoad={() => setReady(true)} style={{ width: W, height: H, transform: `scale(${width / W || 0})` }} />
}

// The text library: a tile for each text template, showing its own scene, still until the pointer (or the focus) is on it.
// A tile is dragged to the timeline, or added at the playhead with a double click, Enter or its plus. Takes no props.
import { useEffect, useRef, useState, type CSSProperties } from 'react'
import { getMediaToken } from '../api'
import { textWords } from '../cardWords'
import { useT, type Lang } from '../i18n'
import { agentBusy, useStudio } from '../store'
import { useSizeQuery } from '../timeline/frame'
import { lessMotion } from '../ui/motion'
import { Icon } from './Icon'
import { carry } from '../timeline/incoming'
import { addText, oneAtATime, restFrame, templates, TEXT_DRAG_TYPE, TEXT_SECONDS, type Template } from './templates'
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
  const start = () => setPlay(!lessMotion())
  const name = textWords(t, t.name, lang).title
  return (
    <div className="words-tile" onPointerEnter={start} onPointerLeave={() => setPlay(false)}>
      <button
        type="button"
        aria-label={name}
        draggable={!held}
        onDragStart={(e) => {
          e.dataTransfer.setData(TEXT_DRAG_TYPE, t.name)
          carry({ kind: 'text', name: t.name, seconds: t.durationSec ?? TEXT_SECONDS })
          e.dataTransfer.effectAllowed = 'copy'
        }}
        onFocus={(e) => e.currentTarget.matches(':focus-visible') && start()}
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

/** The template at the project's size, scaled to the tile: at rest where all of it is in. While it plays, a page of its
 *  own lies over that one, a fresh one for each round, for a scene's page goes only forward. */
function ScenePicture({ t, mt, W, H, fps, lang, play }: { t: Template; mt: string; W: number; H: number; fps: number; lang: Lang; play: boolean }) {
  const box = useRef<HTMLSpanElement>(null)
  const [width, setWidth] = useState(0)
  const [round, setRound] = useState(0)
  const [over, setOver] = useState(false)
  const length = Math.max(1, Math.round((t.durationSec ?? 4) * fps))
  const size = useSizeQuery()
  const src = `/media/__ovs__/${encodeURIComponent(mt)}/__examples__/${encodeURIComponent(t.name)}?scene=1&duration=${length}${size}&props=${encodeURIComponent(JSON.stringify(textWords(t, t.name, lang).props()))}`
  useEffect(() => {
    if (!box.current || typeof ResizeObserver === 'undefined') return
    const ro = new ResizeObserver(([e]) => setWidth(e!.contentRect.width))
    ro.observe(box.current)
    return () => ro.disconnect()
  }, [])
  useEffect(() => {
    if (!play) setOver(false)
  }, [play])
  const page = { name: t.name, title: t.title, src, length, fps, style: { width: W, height: H, transform: `scale(${width / W || 0})` } }
  return (
    <span ref={box} className="words-tile-pages" data-over={(play && over) || undefined}>
      <Page {...page} />
      {play && <Page key={round} {...page} onDrawn={() => setOver(true)} onEnd={() => setRound((r) => r + 1)} />}
    </span>
  )
}

/** One page of a template: at its resting frame, or with `onEnd` played once from the start. */
function Page({ name, title, src, length, fps, style, onDrawn, onEnd }: { name: string; title: string; src: string; length: number; fps: number; style: CSSProperties; onDrawn?(): void; onEnd?(): void }) {
  const frame = useRef<HTMLIFrameElement>(null)
  const [ready, setReady] = useState(false)
  const [page] = useState(() => oneAtATime((f) => frame.current?.contentWindow?.postMessage({ type: 'ovs:seek', id: name, frame: f }, '*')))
  const told = useRef({ onDrawn, onEnd })
  told.current = { onDrawn, onEnd }
  const plays = onEnd !== undefined
  useEffect(() => {
    const drawn = (e: MessageEvent) => {
      if (e.source !== frame.current?.contentWindow || (e.data as { type?: string } | null)?.type !== 'ovs:seeked') return
      told.current.onDrawn?.()
      page.done()
    }
    window.addEventListener('message', drawn)
    return () => window.removeEventListener('message', drawn)
  }, [page])
  useEffect(() => {
    if (!ready) return
    if (!plays) return page.want(restFrame(length))
    let from: number | null = null
    let next = requestAnimationFrame(function tick(now) {
      from ??= now
      const f = Math.floor(((now - from) / 1000) * fps)
      if (f >= length) return told.current.onEnd?.()
      page.want(f)
      next = requestAnimationFrame(tick)
    })
    return () => cancelAnimationFrame(next)
  }, [ready, plays, length, fps, page])
  return <iframe ref={frame} title={title} src={src} tabIndex={-1} aria-hidden="true" sandbox="allow-scripts" onLoad={() => setReady(true)} style={style} />
}

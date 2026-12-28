// Draw-and-comment overlay on top of the preview. Tools: Select (pick an item), Box, Pen, Comment (click).
// Geometry is normalized to the preview frame (0..1) so a comment survives any preview size.
import { useEffect, useRef, useState, type MouseEvent as ReactMouseEvent } from 'react'
import { createPortal } from 'react-dom'
import { api } from '../api'
import { plainError } from '../errors'
import { t, useT } from '../i18n'
import { HUMAN, useStudio } from '../store'
import { layersAt, type Bounds, type PlayerLayer } from './player'
import { usePreviewPrefs, type Tool } from './prefs'

export type Pt = { x: number; y: number }
export type Region = { x: number; y: number; w: number; h: number }
export type { Tool } from './prefs'

const TOOLS: Tool[] = ['select', 'box', 'pen', 'comment']
/** Each tool's icon (24-unit strokes, like the transport's). */
const TOOL_ICON: Record<Tool, string> = {
  select: 'M6 3.5l12 7.2-5.4 1.4 3.2 5.6-2.2 1.3-3.2-5.6-4.4 3.6z',
  box: 'M4.5 6.5h15v11h-15z',
  pen: 'M4 20l1.2-4.6L15.6 5a2 2 0 0 1 2.8 0l.6.6a2 2 0 0 1 0 2.8L8.6 18.8zM13.8 6.8l3.4 3.4',
  comment: 'M5 5h14a1 1 0 0 1 1 1v9a1 1 0 0 1-1 1h-8l-4.5 3.5V16H5a1 1 0 0 1-1-1V6a1 1 0 0 1 1-1z',
}

/**
 * The review tools, as icons in the playback bar (outside the picture, so they never cover it, and with no band kept
 * over it). They fold to the one in use; folding is remembered. Folded tools stay in place, slid shut and out of reach,
 * so the group's width moves rather than snaps.
 */
export function ReviewTools() {
  const m = useT()
  const { tool, setTool, toolsOpen, setToolsOpen } = usePreviewPrefs()
  const fold = toolsOpen ? m.overlay.hideTools : m.overlay.showTools
  return (
    <div className={`transport-group review-tools${toolsOpen ? '' : ' folded'}`} role="toolbar" aria-label={m.overlay.toolbar}>
      {TOOLS.map((id) => {
        const off = !toolsOpen && id !== tool
        return (
          <button
            key={id}
            className="icon"
            data-testid={`tool-${id}`}
            aria-label={m.overlay.tool[id]}
            title={m.overlay.tool[id]}
            aria-pressed={tool === id}
            data-off={off || undefined}
            aria-hidden={off || undefined}
            ref={(el) => el?.toggleAttribute('inert', off)}
            onClick={() => setTool(id)}
          >
            <svg viewBox="0 0 24 24" aria-hidden="true">
              <path d={TOOL_ICON[id]} />
            </svg>
          </button>
        )
      })}
      <button className="icon tools-fold" aria-expanded={toolsOpen} aria-label={fold} title={fold} onClick={() => setToolsOpen(!toolsOpen)}>
        <svg viewBox="0 0 24 24" aria-hidden="true">
          <path d={toolsOpen ? 'M15 6l-6 6 6 6' : 'M9 6l6 6-6 6'} />
        </svg>
      </button>
    </div>
  )
}

const clamp01 = (n: number) => Math.min(1, Math.max(0, n))
const r4 = (n: number) => Math.round(n * 1e4) / 1e4

/** Two corner points (preview pixels) -> normalized region, any drag direction, clamped to the frame. */
/** A click, not a drag: the comment is about one point of the picture. */
const isPoint = (r: Region) => r.w === 0 && r.h === 0

/** A point mark: a light dot over a dark edge (DESIGN.md: marks show on white and on black). The picture's 0..1 box is
 * stretched, so a circle would not stay round: the dot is a zero-length line whose round, unscaled caps make a disc. */
const pin = (r: Region, className: string, key: string) => [
  <line key={`${key}-h`} x1={r.x} y1={r.y} x2={r.x} y2={r.y} className="pin-halo" vectorEffect="non-scaling-stroke" />,
  <line key={key} x1={r.x} y1={r.y} x2={r.x} y2={r.y} className={className} vectorEffect="non-scaling-stroke" />,
]

export function normalizeBox(a: Pt, b: Pt, width: number, height: number): Region {
  const x0 = clamp01(Math.min(a.x, b.x) / width)
  const x1 = clamp01(Math.max(a.x, b.x) / width)
  const y0 = clamp01(Math.min(a.y, b.y) / height)
  const y1 = clamp01(Math.max(a.y, b.y) / height)
  return { x: r4(x0), y: r4(y0), w: r4(x1 - x0), h: r4(y1 - y0) }
}

/** Pen stroke -> SVG path in normalized (0..1) coordinates: "M0.1 0.1 L0.3 0.3 ...". */
export function pathFromPoints(pts: Pt[], width: number, height: number): string {
  return pts.map((p, i) => `${i === 0 ? 'M' : 'L'}${r4(clamp01(p.x / width))} ${r4(clamp01(p.y / height))}`).join(' ')
}

export function regionOfPoints(pts: Pt[], width: number, height: number): Region {
  const xs = pts.map((p) => p.x)
  const ys = pts.map((p) => p.y)
  return normalizeBox({ x: Math.min(...xs), y: Math.min(...ys) }, { x: Math.max(...xs), y: Math.max(...ys) }, width, height)
}

const hits = (b: Bounds | null, r: Region): boolean => b === null || (b.x <= r.x + r.w && r.x <= b.x + b.w && b.y <= r.y + r.h && r.y <= b.y + b.h)

/** Ids of the (visible) items under the region at this frame. No region, or a layer with no bounds, = whole frame. */
export function itemsUnder(region: Region | null, layers: PlayerLayer[]): string[] {
  const ids = layers.filter((l) => l.type !== 'audio' && (region === null || hits(l.bounds, region))).map((l) => l.itemId)
  return [...new Set(ids)]
}

/** `at`: the frame it was drawn on, wherever the playhead is by the time it is sent. */
type Draft = { region: Region; drawing: string | null; at: number }

export function Overlay() {
  const playhead = useStudio((s) => s.playhead)
  const sequence = useStudio((s) => s.currentSequence)
  const comments = useStudio((s) => s.comments)
  const ref = useRef<HTMLDivElement>(null)
  const tool = usePreviewPrefs((s) => s.tool)
  // Select subject (VFX) takes the picture's clicks alone while it is open.
  const picking = useStudio((s) => s.vfxPick !== null)
  const [live, setLive] = useState<{ a: Pt; pts: Pt[]; at: number } | null>(null)
  const [draft, setDraft] = useState<Draft | null>(null)
  const [text, setText] = useState('')
  const [busy, setBusy] = useState(false)
  const m = useT()

  const size = () => {
    const r = ref.current?.getBoundingClientRect()
    return { left: r?.left ?? 0, top: r?.top ?? 0, w: r?.width || 1, h: r?.height || 1 }
  }
  const pt = (e: ReactMouseEvent): Pt => {
    const s = size()
    return { x: e.clientX - s.left, y: e.clientY - s.top }
  }

  const down = (e: ReactMouseEvent) => {
    if (draft || picking || e.button !== 0) return
    // Select is on the things themselves (OnPicture.tsx).
    if (tool === 'select') return
    const p = pt(e)
    setLive({ a: p, pts: [p], at: playhead })
  }
  const move = (e: ReactMouseEvent) => {
    if (!live) return
    const p = pt(e)
    setLive({ ...live, pts: tool === 'pen' ? [...live.pts, p] : [live.pts[0]!, p] })
  }
  const up = (e: { clientX: number; clientY: number }) => {
    if (!live) return
    const s = size()
    const r = ref.current?.getBoundingClientRect()
    const end = { x: e.clientX - (r?.left ?? 0), y: e.clientY - (r?.top ?? 0) }
    if (tool === 'pen' && live.pts.length > 1) {
      const pts = [...live.pts, end]
      setDraft({ region: regionOfPoints(pts, s.w, s.h), drawing: pathFromPoints(pts, s.w, s.h), at: live.at })
    } else if (tool === 'box') {
      setDraft({ region: normalizeBox(live.a, end, s.w, s.h), drawing: null, at: live.at })
    } else {
      setDraft({ region: normalizeBox(end, end, s.w, s.h), drawing: null, at: live.at }) // click = point
    }
    setLive(null)
  }

  // A drag that is released outside the overlay must still finish.
  const upRef = useRef(up)
  upRef.current = up
  const dragging = live !== null
  useEffect(() => {
    if (!dragging) return
    const f = (e: MouseEvent) => upRef.current(e)
    window.addEventListener('mouseup', f)
    return () => window.removeEventListener('mouseup', f)
  }, [dragging])

  const cancel = () => {
    setDraft(null)
    setLive(null)
    setText('')
  }
  // Another tool drops what was being drawn; a preview that opens starts with Select.
  useEffect(() => cancel(), [tool])
  // Select subject drops a half-made comment: the picture's clicks are its own.
  useEffect(() => {
    if (picking) cancel()
  }, [picking])
  useEffect(() => usePreviewPrefs.getState().setTool('select'), [])

  const submit = async () => {
    if (!draft || !sequence || busy) return
    setBusy(true)
    try {
      await api.post('/api/comments', {
        sequence,
        actor: HUMAN,
        captureFrame: true,
        comment: { at: draft.at, text, region: draft.region, drawing: draft.drawing, itemIds: itemsUnder(draft.region, layersAt(draft.at)) },
      })
      cancel()
      await useStudio.getState().refreshSide()
    } catch (e) {
      useStudio.getState().showToast(t().overlay.failed(plainError(e, t())))
    } finally {
      setBusy(false)
    }
  }

  const liveRegion = (() => {
    if (!live || live.pts.length < 2 || tool === 'pen') return null
    const s = size()
    return normalizeBox(live.pts[0]!, live.pts.at(-1)!, s.w, s.h)
  })()
  const shown = draft?.region ?? liveRegion
  const penPath = live && tool === 'pen' ? pathFromPoints(live.pts, size().w, size().h) : draft?.drawing
  const here = comments.filter((c) => c.at === playhead && c.status !== 'resolved' && c.region && c.sequence === sequence)

  // In the viewer, not in the picture: an upright one can be narrower than the box, and cuts off what stands out of it.
  const inViewer = (form: JSX.Element) => {
    const viewer = ref.current?.closest('.preview-area')
    return viewer ? createPortal(form, viewer) : form
  }

  return (
    <>
      <div ref={ref} data-testid="overlay" className={`overlay tool-${tool}`} onMouseDown={down} onMouseMove={move}>
        <svg viewBox="0 0 1 1" preserveAspectRatio="none" className="overlay-svg">
          {/* Each mark is drawn twice: a dark edge under a light line, so it shows on white and on black. */}
          {here.flatMap((c) =>
            isPoint(c.region!)
              ? pin(c.region!, 'saved-pin', c.id)
              : [
                  <rect key={`${c.id}-h`} x={c.region!.x} y={c.region!.y} width={c.region!.w} height={c.region!.h} className="mark-halo" fill="none" vectorEffect="non-scaling-stroke" />,
                  <rect key={c.id} x={c.region!.x} y={c.region!.y} width={c.region!.w} height={c.region!.h} className="saved-region" vectorEffect="non-scaling-stroke" />,
                ],
          )}
          {shown && isPoint(shown) && !penPath && pin(shown, 'draft-pin', 'draft')}
          {shown && !isPoint(shown) && <rect x={shown.x} y={shown.y} width={shown.w} height={shown.h} className="mark-halo" fill="none" vectorEffect="non-scaling-stroke" />}
          {shown && !isPoint(shown) && <rect x={shown.x} y={shown.y} width={shown.w} height={shown.h} className="draft-region" vectorEffect="non-scaling-stroke" />}
          {penPath && <path d={penPath} className="mark-halo" fill="none" vectorEffect="non-scaling-stroke" />}
          {penPath && <path d={penPath} className="draft-pen" fill="none" vectorEffect="non-scaling-stroke" />}
        </svg>
      </div>
      {draft && inViewer(
        <form
          data-testid="comment-form"
          className="comment-form"
          onSubmit={(e) => {
            e.preventDefault()
            void submit()
          }}
          onKeyDown={(e) => {
            if (e.key === 'Escape') {
              e.stopPropagation()
              cancel()
            }
          }}
        >
          <textarea
            autoFocus
            aria-label={m.overlay.comment}
            data-testid="comment-text"
            placeholder={m.overlay.placeholder}
            value={text}
            onChange={(e) => setText(e.target.value)}
            onKeyDown={(e) => {
              // Enter adds (like the agent's message box); Shift+Enter is a new line; never while a Korean syllable is
              // still being composed.
              if (e.key === 'Enter' && !e.shiftKey && !e.nativeEvent.isComposing) {
                e.preventDefault()
                void submit()
              }
            }}
          />
          <div className="comment-form-actions">
            <button type="button" onClick={cancel}>{m.overlay.cancel}</button>
            <button type="submit" data-testid="comment-submit" disabled={busy} className="primary">{m.overlay.add}</button>
          </div>
        </form>,
      )}
    </>
  )
}

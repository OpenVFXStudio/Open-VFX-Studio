// The timeline: a column of track headers (TrackHeaders.tsx) beside a canvas (draw.ts) of the same rows (rows.ts). This
// file holds what the pointer, the keys and drops do on the canvas; each edit is one batch of ops (applyLocal).
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { itemEnd, type Track } from '@ovs/project'
import { api } from '../api'
import { useT } from '../i18n'
import { agentBusy, HUMAN, useStudio } from '../store'
import { DARK_PALETTE, draw, drawGhost, paletteFrom, speedTag } from './draw'
import { contentEnd, frameAt, hitTest, RULER_H, rowY, trackAtY, xOf, type Hit } from './hitTest'
import { droppedPaths, hasFiles, importDropped } from '../dropFiles'
import { canDropOn, deleteOps, DragSession, planDrag, redoLast, splitOps, undoLast } from './interactions'
import { assetName } from '../media'
import { addAsset, ASSET_DRAG_TYPE } from '../panels/MediaPanel'
import { AssetMenu } from '../panels/AssetMenu'
import { isMenuKey, type MenuAt } from '../ui/ContextMenu'
import { Leave } from '../ui/Leave'
import { Playhead, TimeCode } from './Playhead'
import { rowOfTrack } from './rows'
import { RulerMarks } from './RulerMarks'
import { forgetText } from './text'
import { TrackHeaders } from './TrackHeaders'
import { useAssetImages } from './useAssetImages'
import { useRows } from './useRows'
import { useTimelineView } from './useTimelineView'

const DRAG_THRESHOLD_PX = 3

type Drag = { hit: Hit; x0: number; y0: number; dx: number; dy: number; active: boolean; session: DragSession | null }

const nameOf = (assetId: string): string => {
  const a = useStudio.getState().project?.assets[assetId]
  return a ? assetName(a) : assetId
}

export function Timeline() {
  const project = useStudio((s) => s.project)
  const sequences = useStudio((s) => s.sequences)
  const currentSequence = useStudio((s) => s.currentSequence)
  const selection = useStudio((s) => s.selection)
  // Dark / light mode: the canvas reads the page's tokens again whenever the theme changes.
  const resolvedTheme = useStudio((s) => s.resolvedTheme)
  const m = useT()
  const palette = useMemo(() => {
    void resolvedTheme
    if (typeof getComputedStyle !== 'function') return DARK_PALETTE
    const css = getComputedStyle(document.documentElement)
    return paletteFrom((t) => css.getPropertyValue(t))
  }, [resolvedTheme])
  const fps = project?.fps ?? 30
  const sequence = currentSequence ? sequences.get(currentSequence) : undefined
  const seq = sequence?.id ?? ''
  const tracks: readonly Track[] = useMemo(() => sequence?.tracks ?? [], [sequence])

  const wrap = useRef<HTMLDivElement>(null)
  const { rows, size: rowSize, setSize: setRowSize, setOpen, setDragHeight } = useRows(tracks, project?.id ?? '')
  const tv = useTimelineView(project && sequence ? `${project.id}|${sequence.id}` : null, tracks, rows, fps)
  const { view, size, canvas } = tv
  const { images, changed } = useAssetImages()

  const drag = useRef<Drag | null>(null)
  const [redrawTick, setRedrawTick] = useState(0)
  const redraw = useCallback(() => setRedrawTick((n) => n + 1), [])
  const { blurKind, speedRamp } = m.timeline
  const latest = useRef({ view, tracks, rows, size, fps, selection, palette, blurKind, speedRamp })
  latest.current = { view, tracks, rows, size, fps, selection, palette, blurKind, speedRamp }

  // Paint (coalesced to one per animation frame).
  const raf = useRef(0)
  useEffect(() => {
    cancelAnimationFrame(raf.current)
    raf.current = requestAnimationFrame(() => {
      const el = canvas.current
      const ctx = el?.getContext('2d')
      if (!el || !ctx) return
      const { view, tracks, rows, size, palette, ...o } = latest.current
      const [w, h] = [Math.round(size.w * size.dpr), Math.round(size.h * size.dpr)]
      if (el.width !== w) el.width = w
      if (el.height !== h) el.height = h
      ctx.setTransform(size.dpr, 0, 0, size.dpr, 0, 0)
      draw(ctx, view, tracks, rows, { width: size.w, height: size.h, dpr: size.dpr, images, assetName: nameOf, palette, ...o })
      const d = drag.current
      if (!d?.active) return
      const { item, zone, trackIndex } = d.hit
      const body = zone === 'body'
      const to = body ? dropTrack(d, d.y0 + d.dy) : undefined
      const row = rowOfTrack(rows, to ?? trackIndex)
      if (!row) return
      // A clip never starts before frame 0: its outline stops there too.
      const zero = xOf(view, 0)
      const l = xOf(view, item.start) + (zone === 'endEdge' ? 0 : d.dx)
      const r = xOf(view, itemEnd(item)) + (zone === 'startEdge' ? 0 : d.dx)
      const back = body ? Math.max(0, zero - l) : 0
      drawGhost(ctx, view, row, l + back, r + back, { width: size.w, height: size.h, palette })
    })
    return () => cancelAnimationFrame(raf.current)
  }, [view, tracks, rows, size, fps, selection, palette, blurKind, speedRamp, images, changed, redrawTick, canvas])

  // Names are measured in the font they are drawn in: once it has loaded, they are measured again.
  useEffect(() => {
    void document.fonts?.ready.then(() => {
      forgetText()
      redraw()
    })
  }, [redraw])

  // Never leave a lock behind.
  useEffect(
    () => () => {
      drag.current?.session?.end()
      drag.current = null
    },
    [],
  )

  const local = (e: { clientX: number; clientY: number }) => {
    const r = canvas.current!.getBoundingClientRect()
    return { x: e.clientX - r.left, y: e.clientY - r.top }
  }

  /** The other track (its index) a clip dragged to canvas pixel `y` would land on; undefined: it stays on its own. */
  function dropTrack(d: Drag, y: number): number | undefined {
    const { view, rows, tracks } = latest.current
    const i = trackAtY(view, rows, y)
    const t = i === null ? undefined : tracks[i]
    return i !== null && t && i !== d.hit.trackIndex && !t.locked && canDropOn(d.hit.item, t.kind) ? i : undefined
  }

  const cancelDrag = () => {
    drag.current?.session?.end()
    drag.current = null
    redraw()
  }

  // (The press itself moves the focus to the timeline, the nearest thing around the canvas that takes it.)
  const onPointerDown = (e: React.PointerEvent) => {
    const { x, y } = local(e)
    const st = useStudio.getState()
    if (y < RULER_H) {
      if (e.button === 0) st.setPlayhead(frameAt(view, x))
      return
    }
    const hit = hitTest(view, rows, tracks, x, y)
    // A closed group's row shows its tracks together: a click there goes to that time.
    if (e.button === 0 && !e.shiftKey && (hit ? hit.folded : rows.some((r) => r.kind === 'group' && !r.open && y >= rowY(view, r) && y < rowY(view, r) + r.height))) st.setPlayhead(frameAt(view, x))
    if (!hit) return st.setSelection([])
    const id = hit.item.id
    if (e.shiftKey) st.setSelection(st.selection.includes(id) ? st.selection.filter((s) => s !== id) : [...st.selection, id])
    else if (!st.selection.includes(id)) st.setSelection([id])
    // While an agent works, and on a locked track or a closed group, clips can be selected but not moved; a right-click
    // selects and opens the menu.
    if (agentBusy(st) || e.button !== 0 || hit.folded || hit.track.locked) return
    drag.current = { hit, x0: x, y0: y, dx: 0, dy: 0, active: false, session: null }
    try {
      canvas.current?.setPointerCapture?.(e.pointerId)
    } catch {
      /* not capturable */
    }
  }

  const onPointerMove = (e: React.PointerEvent) => {
    const { x, y } = local(e)
    const d = drag.current
    if (!d) {
      const h = y >= RULER_H ? hitTest(view, rows, tracks, x, y) : null
      if (canvas.current) canvas.current.style.cursor = !h || h.folded || h.track.locked ? 'default' : h.zone === 'body' ? 'grab' : 'ew-resize'
      return
    }
    d.dx = x - d.x0
    d.dy = y - d.y0
    if (!d.active && Math.abs(d.dx) + Math.abs(d.dy) >= DRAG_THRESHOLD_PX) {
      d.active = true
      const session = new DragSession(api, d.hit.item.id, HUMAN, (m) => {
        useStudio.getState().showToast(m)
        if (drag.current?.session === session) cancelDrag()
      })
      d.session = session
      void session.start()
    }
    if (d.active) redraw()
  }

  const onPointerUp = async (e: React.PointerEvent) => {
    const d = drag.current
    drag.current = null
    if (!d?.active) return
    const st = useStudio.getState()
    const to = d.hit.zone === 'body' ? dropTrack(d, local(e).y) : undefined
    // Trims outward stop at the source's edges (a speed clip's through its map), so the drag needs the source's length.
    const source = d.hit.item.type === 'clip' ? st.project?.assets[d.hit.item.asset] : undefined
    const sourceFrames = source && source.kind !== 'image' ? { sourceFrames: source.durationFrames } : {}
    const op = planDrag({ sequence: seq, item: d.hit.item, zone: d.hit.zone, dxPx: d.dx, framesPerPx: view.framesPerPx, ...(to !== undefined ? { targetTrack: tracks[to]!.id } : {}), ...sourceFrames })
    try {
      if (op) await st.applyLocal([op])
    } finally {
      d.session?.end()
      redraw()
    }
  }

  // A clip's context menu (its asset's recipe card): a right-click on it, or Shift+F10 / the menu key on the selection.
  const [menu, setMenu] = useState<{ asset: string; at: MenuAt } | null>(null)
  const onContextMenu = (e: React.MouseEvent) => {
    e.preventDefault()
    const { x, y } = local(e)
    const hit = y >= RULER_H ? hitTest(view, rows, tracks, x, y) : null
    if (!hit || hit.item.type !== 'clip') return
    const st = useStudio.getState()
    if (!st.selection.includes(hit.item.id)) st.setSelection([hit.item.id])
    setMenu({ asset: hit.item.asset, at: { x: e.clientX, y: e.clientY, back: wrap.current } })
  }
  const menuFromKeys = (): boolean => {
    const st = useStudio.getState()
    const ti = tracks.findIndex((t) => t.items.some((i) => i.type === 'clip' && st.selection.includes(i.id)))
    const clip = ti >= 0 ? tracks[ti]!.items.find((i) => i.type === 'clip' && st.selection.includes(i.id)) : undefined
    const row = ti >= 0 ? rowOfTrack(rows, ti) : null
    if (clip?.type !== 'clip' || !row || !canvas.current) return false
    const r = canvas.current.getBoundingClientRect()
    const x = Math.min(Math.max(xOf(view, clip.start) + 12, 0), size.w - 12)
    const y = Math.min(Math.max(rowY(view, row) + row.height / 2, RULER_H), size.h)
    setMenu({ asset: clip.asset, at: { x: r.left + x, y: r.top + y, back: wrap.current } })
    return true
  }
  const menuAsset = menu ? project?.assets[menu.asset] : undefined

  /** An edit of the selection: what is on a locked track stays as it is, and is said when nothing else was selected. */
  const editSelection = (make: (open: readonly Track[]) => ReturnType<typeof deleteOps>): boolean => {
    const st = useStudio.getState()
    const ops = make(tracks.filter((t) => !t.locked))
    if (ops.length) void st.applyLocal(ops)
    else {
      const held = tracks.find((t) => t.locked && t.items.some((i) => st.selection.includes(i.id)))
      if (held && make(tracks).length) st.showToast(m.timeline.trackLocked(held.name))
    }
    return ops.length > 0
  }

  const onKeyDown = (e: React.KeyboardEvent) => {
    if ((e.target as HTMLElement).tagName === 'INPUT') return
    if (isMenuKey(e) && menuFromKeys()) return e.preventDefault()
    const st = useStudio.getState()
    const key = e.key.toLowerCase()
    if (e.key === 'Escape') return cancelDrag()
    if (agentBusy(st)) return
    if ((e.ctrlKey || e.metaKey) && key === 'z') {
      e.preventDefault()
      void (e.shiftKey ? redoLast : undoLast)(api, st.showToast).catch((err) => st.showToast(String(err)))
    } else if (key === 's' && !e.ctrlKey && !e.metaKey) {
      editSelection((open) => splitOps(seq, open, st.selection, st.playhead))
    } else if (e.key === 'Delete' || e.key === 'Backspace') {
      e.preventDefault()
      if (editSelection((open) => deleteOps(seq, open, st.selection))) st.setSelection([])
    }
  }

  // Media dragged from the Media tab, or files from the system's file manager, land at the pointer: that frame, that
  // track (or the nearest one that fits).
  const [dropping, setDropping] = useState(false)
  const onDrop = (e: React.DragEvent) => {
    setDropping(false)
    const files = hasFiles(e.dataTransfer)
    if (files) e.preventDefault()
    const id = files ? '' : e.dataTransfer.getData(ASSET_DRAG_TYPE)
    const st = useStudio.getState()
    if ((!files && !id) || agentBusy(st)) return
    e.preventDefault()
    const { x, y } = local(e)
    const i = Number.isFinite(y) ? trackAtY(view, rows, y) : null
    const place = { at: Number.isFinite(x) ? Math.max(0, Math.round(frameAt(view, x))) : 0, ...(i !== null ? { track: tracks[i]!.id } : {}) }
    if (files) return void importDropped(droppedPaths(e.dataTransfer), place)
    const asset = st.project?.assets[id]
    if (!asset) return
    if (Number.isFinite(x) && Number.isFinite(y)) addAsset(asset, place)
    else addAsset(asset)
  }

  // The canvas's speed labels for screen readers: each selected clip with a speed, named, its speed in words
  // ("a.mp4: 200% reversed").
  const speedNote = useMemo(() => {
    const want = new Set(selection)
    return tracks
      .flatMap((t) => t.items)
      .flatMap((c) => {
        const tag = c.type === 'clip' && want.has(c.id) ? speedTag(c) : null
        if (c.type !== 'clip' || !tag) return []
        const what = tag.pct ?? m.timeline.speedRamp
        return [m.timeline.speedOf(nameOf(c.asset), tag.reversed ? m.timeline.speedReversed(what) : what)]
      })
      .join(', ')
  }, [tracks, selection, m])

  const focusTimeline = useCallback(() => wrap.current?.focus({ preventScroll: true }), [])

  return (
    <>
      <div
        ref={wrap}
        className={dropping ? 'timeline-wrap dropping' : 'timeline-wrap'}
        data-testid="timeline"
        data-start-frame={Math.round(view.startFrame)}
        tabIndex={0}
        {...(speedNote ? { 'aria-describedby': 'timeline-speed-note' } : {})}
        onKeyDown={onKeyDown}
        onDragOver={(e) => {
          if (!e.dataTransfer.types.includes(ASSET_DRAG_TYPE) && !hasFiles(e.dataTransfer)) return
          e.preventDefault()
          e.dataTransfer.dropEffect = 'copy'
          setDropping(true)
        }}
        onDragLeave={(e) => !e.currentTarget.contains(e.relatedTarget as Node | null) && setDropping(false)}
        onDrop={onDrop}
      >
        <div className="tl-left">
          <TimeCode fps={fps} />
          <TrackHeaders
            sequence={seq}
            tracks={tracks}
            rows={rows}
            scrollY={view.scrollY}
            height={size.h - RULER_H}
            size={rowSize}
            onSize={setRowSize}
            onOpen={setOpen}
            onDragHeight={setDragHeight}
            onScroll={tv.scrollRows}
            onLostFocus={focusTimeline}
          />
        </div>
        <div className="tl-right">
          <canvas
            ref={canvas}
            data-testid="timeline-canvas"
            onPointerDown={onPointerDown}
            onPointerMove={onPointerMove}
            onPointerUp={(e) => void onPointerUp(e)}
            onPointerCancel={cancelDrag}
            onContextMenu={onContextMenu}
          />
          {contentEnd(tracks) === 0 && <p className="tl-empty">{m.timeline.empty}</p>}
        </div>
        {sequence && <RulerMarks sequence={sequence} fps={fps} tv={tv} />}
        <Playhead view={view} width={size.w} dpr={size.dpr} />
        <div ref={tv.hBar} className="timeline-hscroll" data-testid="timeline-hscroll" onScroll={tv.onHScroll}>
          <div style={{ width: tv.hRange.contentPx, height: 1 }} />
        </div>
        <div ref={tv.vBar} className="timeline-vscroll" data-testid="timeline-vscroll" style={{ top: RULER_H, height: tv.vRange.viewPx }} onScroll={tv.onVScroll}>
          <div style={{ height: Math.max(tv.vRange.contentPx, tv.vRange.viewPx), width: 1 }} />
        </div>
        {speedNote && (
          <span id="timeline-speed-note" className="sr-only">
            {speedNote}
          </span>
        )}
      </div>
      {/* Outside the timeline's box, so no key or click in the menu reaches the timeline's handlers. */}
      <Leave>{menu && menuAsset && <AssetMenu asset={menuAsset} at={menu.at} onClose={() => setMenu(null)} />}</Leave>
    </>
  )
}

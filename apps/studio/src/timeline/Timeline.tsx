// Canvas timeline: draws the visible window, hit-tests pointer input and turns hand edits into ops (applyLocal).
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react'
import { isKeyed, itemEnd, valueAt, type Track } from '@ovs/project'
import { itemKeyFrame } from '@ovs/project/resolve'
import { api, assetUrl, getMediaToken, mediaUrl } from '../api'
import { useT } from '../i18n'
import { agentBusy, HUMAN, useStudio } from '../store'
import { DARK_PALETTE, draw, paletteFrom, smallPicture, speedTag, type AssetImages, type ThumbMeta } from './draw'
import { frameAt, hitTest, RULER_H, TRACK_H, trackIndexAt, trackTop, xOf, type Hit, type View } from './hitTest'
import { ImageCache, imageKey } from './imageCache'
import { horizontalRange, verticalRange } from './scrollbars'
import { droppedPaths, hasFiles, importDropped } from '../dropFiles'
import { canDropOn, deleteOps, DragSession, planDrag, redoLast, splitOps, undoLast, volumeOps } from './interactions'
import { assetName } from '../media'
import { addAsset, ASSET_DRAG_TYPE } from '../panels/MediaPanel'
import { AssetMenu } from '../panels/AssetMenu'
import { isMenuKey, type MenuAt } from '../ui/ContextMenu'
import { Leave } from '../ui/Leave'

const DRAG_THRESHOLD_PX = 3
/** The track switches' line icons: an eye (video, caption) and a speaker (audio); struck through when off. */
const EYE = 'M2.5 12s3.5-6 9.5-6 9.5 6 9.5 6-3.5 6-9.5 6-9.5-6-9.5-6zM12 9.5a2.5 2.5 0 1 0 0 5 2.5 2.5 0 0 0 0-5z'
const SPEAKER = 'M4 9h4l5-4v14l-5-4H4zM16.5 9a4 4 0 0 1 0 6'
const MAX_ZOOM_SEC_ON_SCREEN = 3600

type Drag = { hit: Hit; x0: number; y0: number; dx: number; dy: number; active: boolean; session: DragSession | null }

const sibling = (p: string, name: string) => (p.includes('/') ? p.slice(0, p.lastIndexOf('/') + 1) : '') + name

const nameOf = (assetId: string): string => {
  const a = useStudio.getState().project?.assets[assetId]
  return a ? assetName(a) : assetId
}

/** The scroll bars' thickness (the app's --scrollbar). */
const SCROLLBAR = 10

export function Timeline() {
  const project = useStudio((s) => s.project)
  const sequences = useStudio((s) => s.sequences)
  const currentSequence = useStudio((s) => s.currentSequence)
  const playhead = useStudio((s) => s.playhead)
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
  const tracks: readonly Track[] = useMemo(() => sequence?.tracks ?? [], [sequence])

  const wrap = useRef<HTMLDivElement>(null)
  const canvas = useRef<HTMLCanvasElement>(null)
  const hBar = useRef<HTMLDivElement>(null)
  const vBar = useRef<HTMLDivElement>(null)
  const [size, setSize] = useState({ w: 800, h: 220 })
  const [view, setView] = useState<View>({ startFrame: 0, framesPerPx: 1, scrollY: 0 })
  const [redrawTick, setRedrawTick] = useState(0)
  const drag = useRef<Drag | null>(null)
  const raf = useRef(0)
  const blurKind = m.timeline.blurKind
  const speedRamp = m.timeline.speedRamp
  const latest = useRef({ view, tracks, size, fps, selection, playhead, palette, sequence: sequence?.id ?? '', blurKind, speedRamp })
  latest.current = { view, tracks, size, fps, selection, playhead, palette, sequence: sequence?.id ?? '', blurKind, speedRamp }

  const cache = useRef(new ImageCache())
  const loadImages = useCallback((assetId: string): AssetImages | undefined => {
    const asset = useStudio.getState().project?.assets[assetId]
    if (!asset) return undefined
    // A picture with a thumbnail sheet draws its one tile along the clip, as a video does. One imported before
    // pictures had sheets draws itself, keyed by its file, so a replaced picture reloads.
    const picture = asset.kind === 'image' && !asset.missing && typeof asset.meta.thumbs !== 'string'
    return cache.current.get(
      assetId,
      picture ? `picture:${asset.path}` : imageKey(asset.meta),
      async (entry) => {
        const mt = await getMediaToken()
        const jobs: Promise<void>[] = []
        if (picture) {
          const img = new Image()
          // Decoded once at the track's height (smallPicture), then drawn from that on every redraw.
          img.onload = () =>
            void smallPicture(img, (TRACK_H - 5) * Math.max(1, window.devicePixelRatio || 1)).then((small) => {
              entry.picture = small
              setRedrawTick((n) => n + 1)
            })
          img.src = `${assetUrl(asset.id, 'original', mt)}&v=${encodeURIComponent(asset.path)}`
          entry.picture = img
        }
        const thumbs = asset.meta.thumbs
        if (typeof thumbs === 'string') {
          jobs.push(
            (async () => {
              const jsonPath = thumbs.replace(/\.[^./]+$/, '.json')
              const meta = (await (await fetch(mediaUrl(jsonPath, mt))).json()) as ThumbMeta
              const sheets = meta.sheets.map((name) => {
                const img = new Image()
                img.onload = () => setRedrawTick((n) => n + 1)
                img.src = mediaUrl(sibling(thumbs, name), mt)
                return img as CanvasImageSource
              })
              entry.thumbs = { meta, sheets }
            })(),
          )
        }
        const wf = asset.meta.waveform
        if (typeof wf === 'string') {
          jobs.push(
            (async () => {
              entry.peaks = ((await (await fetch(mediaUrl(wf, mt))).json()) as { peaks: number[] }).peaks
            })(),
          )
        }
        await Promise.allSettled(jobs)
      },
      () => setRedrawTick((n) => n + 1),
    )
  }, [])

  // Paint (coalesced to one per animation frame).
  useEffect(() => {
    cancelAnimationFrame(raf.current)
    raf.current = requestAnimationFrame(() => {
      const el = canvas.current
      const ctx = el?.getContext('2d')
      if (!el || !ctx) return
      const { view, tracks, size, fps, selection, playhead, palette } = latest.current
      const dpr = window.devicePixelRatio || 1
      if (el.width !== Math.round(size.w * dpr) || el.height !== Math.round(size.h * dpr)) {
        el.width = Math.round(size.w * dpr)
        el.height = Math.round(size.h * dpr)
      }
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0)
      draw(ctx, view, tracks, { width: size.w, height: size.h, fps, selection, playhead, images: loadImages, assetName: nameOf, palette, blurKind: latest.current.blurKind, speedRamp: latest.current.speedRamp })
      const d = drag.current
      if (d?.active) {
        const item = d.hit.item
        let l = xOf(view, item.start)
        let r = xOf(view, itemEnd(item))
        let row = d.hit.trackIndex
        if (d.hit.zone === 'body') {
          l += d.dx
          r += d.dx
          row = Math.max(0, Math.min(tracks.length - 1, trackIndexAt(view, d.y0 + d.dy)))
        } else if (d.hit.zone === 'startEdge') l += d.dx
        else r += d.dx
        // Under the ruler, as the rows are (draw.ts).
        ctx.save()
        ctx.beginPath()
        ctx.rect(0, RULER_H, size.w, Math.max(0, size.h - RULER_H))
        ctx.clip()
        ctx.strokeStyle = palette.selection
        ctx.setLineDash([5, 3])
        ctx.strokeRect(l, RULER_H + row * TRACK_H - view.scrollY + 2, Math.max(1, r - l), TRACK_H - 5)
        ctx.setLineDash([])
        ctx.restore()
      }
    })
    return () => cancelAnimationFrame(raf.current)
  }, [view, tracks, size, fps, selection, playhead, palette, redrawTick, loadImages, blurKind, speedRamp])

  // Size follows the panel.
  useEffect(() => {
    const el = wrap.current
    if (!el) return
    // The canvas leaves room for the scroll bars along its bottom and right edges.
    const measure = () =>
      setSize({ w: Math.max(100, Math.floor(el.clientWidth) - SCROLLBAR), h: Math.max(80, Math.floor(el.clientHeight) - SCROLLBAR) })
    measure()
    if (typeof ResizeObserver === 'undefined') return
    const ro = new ResizeObserver(measure)
    ro.observe(el)
    return () => ro.disconnect()
  }, [])

  // Ctrl+wheel zoom (1 frame/px .. one hour on screen), plain wheel scrolls. Needs a non-passive listener.
  useEffect(() => {
    const el = canvas.current
    if (!el) return
    const onWheel = (e: WheelEvent) => {
      e.preventDefault()
      const { size, fps, tracks } = latest.current
      setView((v) => {
        if (e.ctrlKey) {
          const maxFpp = Math.max(1, (MAX_ZOOM_SEC_ON_SCREEN * fps) / size.w)
          const framesPerPx = Math.min(maxFpp, Math.max(1, v.framesPerPx * Math.exp(e.deltaY * 0.002)))
          const x = e.offsetX
          const anchor = frameAt(v, x)
          return { ...v, framesPerPx, startFrame: Math.max(0, anchor - x * framesPerPx) }
        }
        if (e.shiftKey || e.deltaX) return { ...v, startFrame: Math.max(0, v.startFrame + (e.deltaX || e.deltaY) * v.framesPerPx) }
        const maxY = Math.max(0, tracks.length * TRACK_H - (size.h - RULER_H))
        return { ...v, scrollY: Math.min(maxY, Math.max(0, v.scrollY + e.deltaY)) }
      })
    }
    el.addEventListener('wheel', onWheel, { passive: false })
    return () => el.removeEventListener('wheel', onWheel)
  }, [])

  // The scroll bars follow the view (zoom, wheel, a drag), and moving a bar moves the view.
  const hRange = horizontalRange(view, tracks, size.w)
  const vRange = verticalRange(view, tracks.length, size.h)
  useLayoutEffect(() => {
    const h = hBar.current
    if (h && Math.abs(h.scrollLeft - hRange.leftPx) >= 1) h.scrollLeft = hRange.leftPx
    const v = vBar.current
    if (v && Math.abs(v.scrollTop - vRange.topPx) >= 1) v.scrollTop = vRange.topPx
  }, [hRange.leftPx, hRange.contentPx, vRange.topPx, vRange.contentPx])
  const onHScroll = () => {
    const x = hBar.current?.scrollLeft ?? 0
    setView((v) => (Math.abs(x * v.framesPerPx - v.startFrame) < v.framesPerPx ? v : { ...v, startFrame: Math.max(0, x * v.framesPerPx) }))
  }
  const onVScroll = () => {
    const y = vBar.current?.scrollTop ?? 0
    setView((v) => (Math.abs(y - v.scrollY) < 1 ? v : { ...v, scrollY: Math.max(0, y) }))
  }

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

  const cancelDrag = () => {
    drag.current?.session?.end()
    drag.current = null
    setRedrawTick((n) => n + 1)
  }

  const onPointerDown = (e: React.PointerEvent) => {
    wrap.current?.focus()
    const { x, y } = local(e)
    const st = useStudio.getState()
    if (y < RULER_H) return st.setPlayhead(frameAt(view, x))
    const hit = hitTest(view, tracks, x, y)
    if (!hit) return st.setSelection([])
    const id = hit.item.id
    if (e.shiftKey) st.setSelection(st.selection.includes(id) ? st.selection.filter((s) => s !== id) : [...st.selection, id])
    else if (!st.selection.includes(id)) st.setSelection([id])
    // While an agent works, clips can be selected but not moved; a right-click selects and opens the menu.
    if (agentBusy(st) || e.button !== 0) return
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
      const h = y >= RULER_H ? hitTest(view, tracks, x, y) : null
      if (canvas.current) canvas.current.style.cursor = !h ? 'default' : h.zone === 'body' ? 'grab' : 'ew-resize'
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
    if (d.active) setRedrawTick((n) => n + 1)
  }

  const onPointerUp = async (e: React.PointerEvent) => {
    const d = drag.current
    drag.current = null
    if (!d) return
    const { y } = local(e)
    if (!d.active) return
    const st = useStudio.getState()
    let targetTrack: string | undefined
    if (d.hit.zone === 'body') {
      const t = tracks[trackIndexAt(view, y)]
      if (t && t.id !== d.hit.track.id && canDropOn(d.hit.item, t.kind)) targetTrack = t.id
    }
    // Trims outward stop at the source's edges (a speed clip's through its map), so the drag needs the source's length.
    const source = d.hit.item.type === 'clip' ? st.project?.assets[d.hit.item.asset] : undefined
    const sourceFrames = source && source.kind !== 'image' ? { sourceFrames: source.durationFrames } : {}
    const op = planDrag({ sequence: sequence?.id ?? '', item: d.hit.item, zone: d.hit.zone, dxPx: d.dx, framesPerPx: view.framesPerPx, ...(targetTrack ? { targetTrack } : {}), ...sourceFrames })
    try {
      if (op) await st.applyLocal([op])
    } finally {
      d.session?.end()
      setRedrawTick((n) => n + 1)
    }
  }

  // A clip's context menu (its asset's recipe card): a right-click on it, or Shift+F10 / the menu key on the selection.
  const [menu, setMenu] = useState<{ asset: string; at: MenuAt } | null>(null)
  const onContextMenu = (e: React.MouseEvent) => {
    e.preventDefault()
    const { x, y } = local(e)
    const hit = y >= RULER_H ? hitTest(view, tracks, x, y) : null
    if (!hit || hit.item.type !== 'clip') return
    const st = useStudio.getState()
    if (!st.selection.includes(hit.item.id)) st.setSelection([hit.item.id])
    setMenu({ asset: hit.item.asset, at: { x: e.clientX, y: e.clientY, back: wrap.current } })
  }
  const menuFromKeys = (): boolean => {
    const st = useStudio.getState()
    const ti = tracks.findIndex((t) => t.items.some((i) => i.type === 'clip' && st.selection.includes(i.id)))
    const clip = ti >= 0 ? tracks[ti]!.items.find((i) => i.type === 'clip' && st.selection.includes(i.id)) : undefined
    if (!clip || clip.type !== 'clip' || !canvas.current) return false
    const r = canvas.current.getBoundingClientRect()
    const x = Math.min(Math.max(xOf(view, clip.start) + 12, 0), size.w - 12)
    setMenu({ asset: clip.asset, at: { x: r.left + x, y: r.top + RULER_H + ti * TRACK_H - view.scrollY + TRACK_H / 2, back: wrap.current } })
    return true
  }
  const menuAsset = menu ? project?.assets[menu.asset] : undefined

  const onKeyDown = (e: React.KeyboardEvent) => {
    if ((e.target as HTMLElement).tagName === 'INPUT') return
    if (isMenuKey(e) && menuFromKeys()) return e.preventDefault()
    const st = useStudio.getState()
    const key = e.key.toLowerCase()
    const seq = sequence?.id ?? ''
    if (e.key === 'Escape') return cancelDrag()
    if (agentBusy(st)) return
    if ((e.ctrlKey || e.metaKey) && key === 'z') {
      e.preventDefault()
      void (e.shiftKey ? redoLast : undoLast)(api, st.showToast).catch((err) => st.showToast(String(err)))
    } else if (key === 's' && !e.ctrlKey && !e.metaKey) {
      const ops = splitOps(seq, tracks, st.selection, st.playhead)
      if (ops.length) void st.applyLocal(ops)
    } else if (e.key === 'Delete' || e.key === 'Backspace') {
      e.preventDefault()
      const ops = deleteOps(seq, tracks, st.selection)
      if (ops.length) {
        st.setSelection([])
        void st.applyLocal(ops)
      }
    }
  }

  // Media dragged from the Media tab lands at the pointer: that frame, that track (or the nearest one that fits).
  const [dropping, setDropping] = useState(false)
  const onDrop = (e: React.DragEvent) => {
    setDropping(false)
    // Files from the system's file manager: imported, then placed from the drop point.
    if (hasFiles(e.dataTransfer)) {
      e.preventDefault()
      if (agentBusy(useStudio.getState())) return
      const { x, y } = local(e)
      const at = Number.isFinite(x) ? Math.max(0, Math.round(frameAt(view, x))) : 0
      const track = Number.isFinite(y) && y >= RULER_H ? tracks[trackIndexAt(view, y)]?.id : undefined
      void importDropped(droppedPaths(e.dataTransfer), { at, ...(track ? { track } : {}) })
      return
    }
    const id = e.dataTransfer.getData(ASSET_DRAG_TYPE)
    if (!id || agentBusy(useStudio.getState())) return
    e.preventDefault()
    const asset = useStudio.getState().project?.assets[id]
    if (!asset) return
    const { x, y } = local(e)
    if (!Number.isFinite(x) || !Number.isFinite(y)) return addAsset(asset)
    const track = y >= RULER_H ? tracks[trackIndexAt(view, y)]?.id : undefined
    addAsset(asset, { at: Math.max(0, Math.round(frameAt(view, x))), ...(track ? { track } : {}) })
  }

  const selectedClips = useMemo(() => {
    const want = new Set(selection)
    return tracks.flatMap((t) => t.items).filter((i) => want.has(i.id) && i.type === 'clip')
  }, [tracks, selection])
  // The first selected clip's volume at the playhead. A keyed volume is keyed there (as in the Properties section); off
  // its clip there is no frame to key, so when no selected clip can take the change the slider waits.
  const first = selectedClips[0]
  // The canvas's speed labels for screen readers: each selected clip with a speed, named, its speed in words
  // ("a.mp4: 200% reversed").
  const speedNote = selectedClips
    .flatMap((c) => {
      const tag = c.type === 'clip' ? speedTag(c) : null
      if (c.type !== 'clip' || !tag) return []
      const what = tag.pct ?? m.timeline.speedRamp
      return [m.timeline.speedOf(nameOf(c.asset), tag.reversed ? m.timeline.speedReversed(what) : what)]
    })
    .join(', ')
  const volume = first?.type === 'clip' ? valueAt(first.volumeDb, itemKeyFrame(first, playhead - first.start)) : 0
  const volumeLocked = selectedClips.every((c) => c.type === 'clip' && isKeyed(c.volumeDb) && (playhead < c.start || playhead >= itemEnd(c)))
  // The slider's value while it is moved. Only a moved slider commits: the input snaps to 0.5 dB and to -60..12, so a
  // click or a Tab onto it would otherwise write a snapped key into a fade (a ref, so release reads the latest move).
  const [draftVolume, setDraftState] = useState<number | null>(null)
  const draftRef = useRef<number | null>(null)
  const setDraftVolume = (d: number | null) => {
    draftRef.current = d
    setDraftState(d)
  }
  // While an agent works, the slider waits with the other edits.
  const held = useStudio(agentBusy)
  // An agent starting mid-drag drops the half-made change.
  useEffect(() => {
    if (held) setDraftVolume(null)
  }, [held])
  const commitVolume = () => {
    const db = draftRef.current
    setDraftVolume(null)
    if (db === null || volumeLocked || db === volume) return
    const ops = volumeOps(sequence?.id ?? '', tracks, selection, db, playhead)
    if (ops.length) void useStudio.getState().applyLocal(ops)
  }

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
        onDragLeave={() => setDropping(false)}
        onDrop={onDrop}
      >
        <canvas
          ref={canvas}
          data-testid="timeline-canvas"
          style={{ width: size.w, height: size.h, display: 'block' }}
          onPointerDown={onPointerDown}
          onPointerMove={onPointerMove}
          onPointerUp={(e) => void onPointerUp(e)}
          onPointerCancel={cancelDrag}
          onContextMenu={onContextMenu}
        />
        <div ref={hBar} className="timeline-hscroll" data-testid="timeline-hscroll" style={{ width: size.w, height: SCROLLBAR }} onScroll={onHScroll}>
          <div style={{ width: hRange.contentPx, height: 1 }} />
        </div>
        <div
          ref={vBar}
          className="timeline-vscroll"
          data-testid="timeline-vscroll"
          style={{ top: RULER_H, height: vRange.viewPx, width: SCROLLBAR }}
          onScroll={onVScroll}
        >
          <div style={{ height: Math.max(vRange.contentPx, vRange.viewPx), width: 1 }} />
        </div>
        {/* Each track's off switch, in front of its name pill (drawn on the canvas with room for it); rows scrolled
            out of the canvas are clipped, not dropped, so every switch stays reachable from the keyboard. */}
        <div className="track-switches" style={{ top: RULER_H }}>
          {tracks.map((t, i) => {
            const top = trackTop(view, i) + TRACK_H - 19 - RULER_H
            const sound = t.kind === 'audio'
            const label = sound ? (t.muted ? m.timeline.unmuteTrack(t.name) : m.timeline.muteTrack(t.name)) : t.muted ? m.timeline.showTrack(t.name) : m.timeline.hideTrack(t.name)
            return (
              <button
                key={t.id}
                type="button"
                className={t.muted ? 'track-switch off' : 'track-switch'}
                style={{ top, left: 5 }}
                aria-label={label}
                title={label}
                aria-pressed={t.muted}
                disabled={held}
                onPointerDown={(e) => e.stopPropagation()}
                onClick={() => void useStudio.getState().applyLocal([{ op: 'setTrack', sequence: sequence?.id ?? '', track: t.id, patch: { muted: !t.muted } }])}
              >
                <svg viewBox="0 0 24 24" aria-hidden="true">
                  <path d={sound ? SPEAKER : EYE} />
                  {t.muted && <path d="M4 4l16 16" />}
                </svg>
              </button>
            )
          })}
        </div>
        {speedNote && (
          <span id="timeline-speed-note" className="sr-only">
            {speedNote}
          </span>
        )}
        {selectedClips.length > 0 && (
          <div className="selection-popover" data-testid="selection-popover">
            <label>
              {m.timeline.volume((draftVolume ?? volume).toFixed(1))}
              <input
                type="range"
                min={-60}
                max={12}
                step={0.5}
                value={draftVolume ?? volume}
                data-testid="volume-slider"
                disabled={held || volumeLocked}
                onChange={(e) => setDraftVolume(Number(e.target.value))}
                onPointerUp={commitVolume}
                onKeyUp={commitVolume}
              />
            </label>
          </div>
        )}
      </div>
      {/* Outside the timeline's box, so no key or click in the menu reaches the timeline's handlers. */}
      <Leave>{menu && menuAsset && <AssetMenu asset={menuAsset} at={menu.at} onClose={() => setMenu(null)} />}</Leave>
    </>
  )
}

// The timeline: a column of track headers (TrackHeaders.tsx) beside a canvas (draw.ts) of the same rows (rows.ts).
// The pointer on it is usePointer.ts, its commands and keys commands.ts; this file holds them together, and what drops do.
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react'
import { snapPoints, type Asset, type Track } from '@ovs/project'
import { useT } from '../i18n'
import { formats } from '../i18n/format'
import { agentBusy, sequenceNameOf, useStudio } from '../store'
import { useCommandKeys } from './commands'
import { cutName } from './cutPages'
import { chosenCuts, heldOf, jointAt, putCut, type Joint } from './cuts'
import { DARK_PALETTE, draw, paletteFrom, speedTag, type DrawOptions } from './draw'
import { drifts, selectIds } from './edits'
import { canTake, exchange } from './exchange'
import { contentEnd, frameAt, hitTest, RULER_H, rowShown, rowY, trackAtY, xOf } from './hitTest'
import { droppedPaths, hasFiles, importDropped } from '../dropFiles'
import { assetName } from '../media'
import { markedBeats, useBeats, useMarkedBeats, withBeats } from '../sound/beats'
import { useDucking } from '../sound/ducking'
import { CUT_DRAG_TYPE, takeCutDrag } from '../panels/cutDrag'
import { addText, TEXT_DRAG_TYPE } from '../words/templates'
import { addAsset, addAssets, ASSET_DRAG_TYPE, draggedIds, draggedPart } from '../panels/MediaPanel'
import { addEffectToSelected } from '../effectAdd'
import { carried, EFFECT_DRAG_TYPE, filesComing, landing, type Coming, type Landing } from './incoming'
import { isMenuKey, type MenuAt } from '../ui/ContextMenu'
import { Leave } from '../ui/Leave'
import { Playhead, TimeCode } from './Playhead'
import { inviteRow, rowOfTrack } from './rows'
import { useMarks } from './marks'
import { RulerMarks } from './RulerMarks'
import { forgetText } from './text'
import { shortTime } from './time'
import { TimelineMenu, type MenuOn } from './TimelineMenu'
import { Toolbar } from './Toolbar'
import { TrackHeaders } from './TrackHeaders'
import { useAssetImages } from './useAssetImages'
import { SNAP_PX, useTimelinePointer } from './usePointer'
import { useRows } from './useRows'
import { useKeyboardFocus } from './useKeyboardFocus'
import { useTimelineView } from './useTimelineView'
import { timelineView, useShownView } from './viewHandle'

const nameOf = (assetId: string): string => {
  const a = useStudio.getState().project?.assets[assetId]
  return a ? assetName(a) : assetId
}

export function Timeline() {
  const project = useStudio((s) => s.project)
  const sequences = useStudio((s) => s.sequences)
  const currentSequence = useStudio((s) => s.currentSequence)
  const selection = useStudio((s) => s.selection)
  // The canvas reads the page's tokens again whenever the theme (its colours) or the language (its font) changes.
  const resolvedTheme = useStudio((s) => s.resolvedTheme)
  const lang = useStudio((s) => s.lang)
  const m = useT()
  const palette = useMemo(() => {
    void resolvedTheme
    void lang
    if (typeof getComputedStyle !== 'function') return DARK_PALETTE
    const css = getComputedStyle(document.documentElement)
    return paletteFrom((t) => css.getPropertyValue(t))
  }, [resolvedTheme, lang])
  const fps = project?.fps ?? 30
  const assets = project?.assets
  const sequence = currentSequence ? sequences.get(currentSequence) : undefined
  const seq = sequence?.id ?? ''
  const tracks: readonly Track[] = useMemo(() => sequence?.tracks ?? [], [sequence])

  const wrap = useRef<HTMLDivElement>(null)
  const { rows, size: rowSize, setSize: setRowSize, setOpen, setDragHeight } = useRows(tracks, project?.id ?? '')
  const tv = useTimelineView(project && sequence ? `${project.id}|${sequence.id}` : null, tracks, rows, fps)
  const { view, size, canvas } = tv
  const inviteOn = contentEnd(tracks) === 0 ? inviteRow(rows, tracks) : null
  const invite = inviteOn && rowShown(view, inviteOn, size.h)
  const { images, changed } = useAssetImages()

  const { blurKind, speedRamp } = m.timeline
  const drift = useMemo(() => (sequence ? drifts(sequence) : undefined), [sequence])
  const chosen = useStudio((s) => s.cuts)
  /** The cut a transition from the library is held over: the item before it. */
  const over = useRef<string | null>(null)
  /** What is dragged in from the library, where it would lie. */
  const coming = useRef<DrawOptions['drag'] | null>(null)
  const latest = useRef({ view, tracks, rows, size, fps, selection, palette, blurKind, speedRamp, drift, chosen })
  latest.current = { view, tracks, rows, size, fps, selection, palette, blurKind, speedRamp, drift, chosen }

  // Paint (coalesced to one per animation frame). A drag asks for a picture itself (usePointer.ts): it does not go
  // through React.
  const raf = useRef(0)
  const paint = useRef(() => {})
  const schedule = useCallback(() => {
    cancelAnimationFrame(raf.current)
    raf.current = requestAnimationFrame(() => paint.current())
  }, [])
  const pointer = useTimelinePointer({ tv, sequence, tracks, rows, fps, schedule })
  paint.current = () => {
    const el = canvas.current
    const ctx = el?.getContext('2d')
    if (!el || !ctx) return
    const { view, tracks, rows, size, drift, chosen, ...o } = latest.current
    const { hover, ...shown } = pointer.shown()
    if (coming.current) shown.drag = coming.current
    const [w, h] = [Math.round(size.w * size.dpr), Math.round(size.h * size.dpr)]
    if (el.width !== w) el.width = w
    if (el.height !== h) el.height = h
    ctx.setTransform(size.dpr, 0, 0, size.dpr, 0, 0)
    draw(ctx, view, tracks, rows, { width: size.w, height: size.h, dpr: size.dpr, images, assetName: nameOf, sequenceName: sequenceNameOf, covered: useMarks.getState().covered, ...(drift ? { drift } : {}), beats: markedBeats, ducking: useDucking.getState().ducking[sequence?.id ?? ''] ?? {}, ...o, cuts: { chosen, name: cutName, held: heldOf, over: over.current, ...(hover ? { hover } : {}) }, ...shown })
  }
  // `assets`: the pictures and waveforms of a file are made after its clip was placed.
  useEffect(() => {
    schedule()
    return () => cancelAnimationFrame(raf.current)
  }, [view, tracks, rows, size, fps, assets, selection, chosen, palette, blurKind, speedRamp, images, changed, schedule])

  // The graphics process ended and started again: the canvas comes back empty.
  useEffect(() => {
    const el = canvas.current
    el?.addEventListener('contextrestored', schedule)
    return () => el?.removeEventListener('contextrestored', schedule)
  }, [schedule])

  // The times on the ruler make way for the markers over it.
  useEffect(() => useMarks.subscribe((s, was) => void (s.covered !== was.covered && schedule())), [schedule])

  // Where the music steps back is worked out by the core after an edit.
  useEffect(() => useDucking.subscribe(schedule), [schedule])
  // So are the beats of the marked clips.
  useMarkedBeats(sequence)
  useEffect(() => useBeats.subscribe(schedule), [schedule])

  // Names are measured in the font they are drawn in: once it has loaded, they are measured again.
  useEffect(() => {
    void document.fonts?.ready.then(() => {
      forgetText()
      schedule()
    })
  }, [schedule])

  const local = (e: { clientX: number; clientY: number }) => {
    const r = canvas.current!.getBoundingClientRect()
    return { x: e.clientX - r.left, y: e.clientY - r.top }
  }

  // The view's own commands (fit, zoom) reach it from the toolbar, the menus and the keys.
  useEffect(() => {
    timelineView.current = tv
    return () => {
      timelineView.current = null
    }
  }, [tv])
  useCommandKeys()
  // The keyframe graph under the timeline shares its time axis.
  useLayoutEffect(() => useShownView.setState({ tv: { view, size, setView: tv.setView, rows } }), [view, size, tv.setView, rows])
  useLayoutEffect(() => () => useShownView.setState({ tv: null }), [])

  // The menus: a clip's, or an empty place's. By a right-click, or Shift+F10 / the menu key on the selection.
  const [menu, setMenu] = useState<MenuOn | null>(null)
  /** The clip the menu is opened on is chosen, and the first of the chosen ones: Properties shows that one. */
  const choose = (id: string) => {
    const st = useStudio.getState()
    if (!st.selection.includes(id)) st.setSelection(sequence ? selectIds(sequence, [id], st.linking) : [id])
    else if (st.selection[0] !== id) st.setSelection([id, ...st.selection.filter((x) => x !== id)])
  }
  const onContextMenu = (e: React.MouseEvent) => {
    e.preventDefault()
    const { x, y } = local(e)
    if (y < RULER_H) return
    const at: MenuAt = { x: e.clientX, y: e.clientY, back: wrap.current }
    const joint = jointAt(view, rows, tracks, x, y)
    if (joint) {
      const st = useStudio.getState()
      if (joint.on && !st.cuts.includes(joint.from.id)) st.setCuts([joint.from.id])
      return setMenu({ cut: joint.from.id, at })
    }
    const hit = hitTest(view, rows, tracks, x, y)
    if (hit) {
      choose(hit.item.id)
      return setMenu({ item: hit.item.id, at })
    }
    const i = trackAtY(view, rows, y)
    setMenu({ track: i === null ? null : tracks[i]!.id, frame: frameAt(view, x), at })
  }
  const menuFromKeys = (): boolean => {
    const st = useStudio.getState()
    const cut = chosenCuts(st)[0]
    const cutRow = cut ? rowOfTrack(rows, tracks.indexOf(cut.track)) : null
    if (cut && cutRow && canvas.current) {
      const r = canvas.current.getBoundingClientRect()
      const at = { x: r.left + Math.min(Math.max(xOf(view, cut.at), 0), size.w - 12), y: r.top + Math.min(Math.max(rowY(view, cutRow) + cutRow.height / 2, RULER_H), size.h), back: wrap.current }
      setMenu({ cut: cut.from.id, at })
      return true
    }
    const ti = tracks.findIndex((t) => t.items.some((i) => i.id === st.selection[0]))
    const item = tracks[ti]?.items.find((i) => i.id === st.selection[0])
    const row = ti >= 0 ? rowOfTrack(rows, ti) : null
    if (!item || !row || !canvas.current) return false
    const r = canvas.current.getBoundingClientRect()
    const x = Math.min(Math.max(xOf(view, item.start) + 12, 0), size.w - 12)
    const y = Math.min(Math.max(rowY(view, row) + row.height / 2, RULER_H), size.h)
    setMenu({ item: item.id, at: { x: r.left + x, y: r.top + y, back: wrap.current } })
    return true
  }

  const onKeyDown = (e: React.KeyboardEvent) => {
    if ((e.target as HTMLElement).tagName !== 'INPUT' && isMenuKey(e) && menuFromKeys()) e.preventDefault()
  }

  // Media dragged from the Media tab, or files from the system's file manager, land at the pointer: that frame, that
  // track (or the nearest one that fits).
  const [dropping, setDropping] = useState(false)
  /** The cut a transition would land on: the nearest one of that track, from half a clip away. */
  const cutFor = (e: React.DragEvent): Joint | null => {
    const { x, y } = local(e)
    return jointAt(view, rows, tracks, x, y, 90)
  }
  const holdOver = (id: string | null) => {
    if (over.current === id) return
    over.current = id
    schedule()
  }
  const showComing = (drag: DrawOptions['drag'] | null) => {
    if (!drag && !coming.current) return
    coming.current = drag
    schedule()
  }
  /** The frame and the track under the pointer. */
  const placeOf = (e: React.DragEvent): { at: number; track?: string } => {
    const { x, y } = local(e)
    const i = Number.isFinite(y) ? trackAtY(view, rows, y) : null
    return { at: Number.isFinite(x) ? Math.max(0, Math.round(frameAt(view, x))) : 0, ...(i !== null ? { track: tracks[i]!.id } : {}) }
  }
  /** Where what comes from the library lands: its edges catch as a dragged clip's do (Alt: they do not). */
  const landingOf = (e: React.DragEvent, what: Coming): Landing | null => {
    const st = useStudio.getState()
    if (!sequence) return null
    const none = new Set<string>()
    const within = st.snapping && !e.altKey ? SNAP_PX * view.framesPerPx : 0
    return landing(sequence, what, { ...placeOf(e), fps, within, points: within ? withBeats(sequence, snapPoints(sequence, { exclude: none, playhead: st.playhead, range: st.range })) : [] })
  }
  const comingOf = (): Coming | null => {
    const c = carried()
    if (c?.kind === 'text') return { text: c.name, frames: Math.max(1, Math.round(c.seconds * fps)) }
    const assets = c?.kind === 'assets' ? c.ids.flatMap((id) => useStudio.getState().project?.assets[id] ?? []) : []
    return assets.length ? { assets, ...(c?.kind === 'assets' && c.part ? { part: c.part } : {}) } : null
  }
  /** The clip with a picture under the pointer: what an effect is let go on. */
  const effectClip = (e: React.DragEvent) => {
    const { x, y } = local(e)
    const hit = hitTest(view, rows, tracks, x, y)
    return hit && !hit.folded && hit.item.type === 'clip' && hit.track.kind === 'video' ? hit : null
  }
  /** With Alt, over a clip that can have the file: that clip gets it (exchange.ts). Elsewhere Alt means no catching. */
  const exchangeOn = (e: React.DragEvent, assets: readonly Asset[]) => {
    const [file] = assets
    if (!e.altKey || !file || assets.length > 1) return null
    const { x, y } = local(e)
    const hit = hitTest(view, rows, tracks, x, y)
    return hit && !hit.folded && hit.item.type === 'clip' && canTake(useStudio.getState(), hit.item, hit.track, file) ? hit : null
  }
  /** Shows where it would go; false: it cannot go there. */
  const preview = (e: React.DragEvent): boolean => {
    if (agentBusy(useStudio.getState())) return showComing(null), false
    const { x, y } = local(e)
    const c = carried()
    if (e.dataTransfer.types.includes(EFFECT_DRAG_TYPE)) {
      const hit = effectClip(e)
      // Let go on a locked track, it is told that the track is locked.
      showComing(hit && !hit.track.locked && c?.kind === 'effect' ? { mode: 'move', ghosts: [], caught: null, tag: { text: c.title, x, y }, newTrack: '', onto: hit.item.id } : null)
      return hit !== null
    }
    const files = hasFiles(e.dataTransfer)
    const what = files ? filesComing(e.dataTransfer) : comingOf()
    const on = !files && what && 'assets' in what && !what.part ? exchangeOn(e, what.assets) : null
    if (on) {
      showComing({ mode: 'move', ghosts: [], caught: null, tag: { text: m.pasted.exchange.edit, x, y }, newTrack: '', ...(on.track.locked ? {} : { onto: on.item.id }) })
      return true
    }
    const to = what && landingOf(e, what)
    showComing(to ? { mode: 'move', ghosts: to.ghosts, caught: to.caught, tag: { text: shortTime(to.at, fps), x, y }, newTrack: m.timeline.newTrack } : null)
    return true
  }
  const onDrop = (e: React.DragEvent) => {
    setDropping(false)
    showComing(null)
    const choice = takeCutDrag(e.dataTransfer)
    if (choice) {
      e.preventDefault()
      holdOver(null)
      const joint = cutFor(e)
      if (!agentBusy(useStudio.getState())) putCut(choice, joint ? [joint] : [])
      return
    }
    const files = hasFiles(e.dataTransfer)
    if (files) e.preventDefault()
    const id = files ? '' : e.dataTransfer.getData(ASSET_DRAG_TYPE)
    const text = files ? '' : e.dataTransfer.getData(TEXT_DRAG_TYPE)
    const st = useStudio.getState()
    const effect = !files && e.dataTransfer.types.includes(EFFECT_DRAG_TYPE)
    if ((!files && !id && !text && !effect) || agentBusy(st)) return
    e.preventDefault()
    if (effect) {
      const [c, hit] = [carried(), effectClip(e)]
      if (c?.kind !== 'effect' || !hit) return
      if (hit.track.locked) return st.showToast(m.cut.locked)
      st.setSelection(sequence ? selectIds(sequence, [hit.item.id], st.linking) : [hit.item.id])
      return void addEffectToSelected(c.use)
    }
    const { x, y } = local(e)
    const place = placeOf(e)
    if (files) {
      const what = filesComing(e.dataTransfer)
      return void importDropped(droppedPaths(e.dataTransfer), { ...place, at: (what && landingOf(e, what)?.at) ?? place.at })
    }
    const c = carried()
    if (text) return void addText(text, { ...place, at: (c?.kind === 'text' ? landingOf(e, comingOf()!)?.at : undefined) ?? place.at })
    const asset = st.project?.assets[id]
    if (!asset) return
    const part = draggedPart(e.dataTransfer)
    const several = draggedIds(e.dataTransfer).flatMap((a) => st.project?.assets[a] ?? [])
    const on = part ? null : exchangeOn(e, several.length > 1 ? several : [asset])
    if (on) {
      st.setSelection(sequence ? selectIds(sequence, [on.item.id], st.linking) : [on.item.id])
      return exchange(on.item.id, asset.id)
    }
    place.at = landingOf(e, { assets: several.length > 1 ? several : [asset], ...(part ? { part } : {}) })?.at ?? place.at
    if (several.length > 1) addAssets(several, place)
    else if (Number.isFinite(x) && Number.isFinite(y)) addAsset(asset, { ...place, ...(part ? { part } : {}) })
    else addAsset(asset, part ? { part } : {})
  }

  // The canvas's speed labels for screen readers: each selected clip with a speed, named, its speed in words
  // ("a.mp4: 200% reversed").
  const speedNote = useMemo(() => {
    const want = new Set(selection)
    const said = tracks
      .flatMap((t) => t.items)
      .flatMap((c) => {
        const tag = c.type === 'clip' && want.has(c.id) ? speedTag(c) : null
        if (c.type !== 'clip' || !tag) return []
        const what = tag.pct ?? m.timeline.speedRamp
        return [m.timeline.speedOf(nameOf(c.asset), tag.reversed ? m.timeline.speedReversed(what) : what)]
      })
    return formats().list(said)
  }, [tracks, selection, m])

  useKeyboardFocus(wrap)
  const focusTimeline = useCallback(() => wrap.current?.focus({ preventScroll: true }), [])

  return (
    <>
      <Toolbar tv={tv} tracks={tracks} fps={fps} onDone={focusTimeline} />
      <div
        ref={wrap}
        className={dropping ? 'timeline-wrap dropping' : 'timeline-wrap'}
        data-testid="timeline"
        data-start-frame={Math.round(view.startFrame)}
        tabIndex={0}
        {...(speedNote ? { 'aria-describedby': 'timeline-speed-note' } : {})}
        onKeyDown={onKeyDown}
        onDragOver={(e) => {
          if (e.dataTransfer.types.includes(CUT_DRAG_TYPE)) {
            e.preventDefault()
            const joint = cutFor(e)
            e.dataTransfer.dropEffect = joint ? 'copy' : 'none'
            // Let go on a locked track, it is told that the track is locked.
            return holdOver(joint && !joint.track.locked ? joint.from.id : null)
          }
          const own = [ASSET_DRAG_TYPE, TEXT_DRAG_TYPE, EFFECT_DRAG_TYPE].some((type) => e.dataTransfer.types.includes(type))
          if (!own && !hasFiles(e.dataTransfer)) return
          e.preventDefault()
          const can = preview(e)
          e.dataTransfer.dropEffect = can ? 'copy' : 'none'
          setDropping(can)
        }}
        onDragLeave={(e) => {
          if (e.currentTarget.contains(e.relatedTarget as Node | null)) return
          setDropping(false)
          holdOver(null)
          showComing(null)
        }}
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
            onPointerDown={pointer.onPointerDown}
            onPointerMove={pointer.onPointerMove}
            onPointerUp={pointer.onPointerUp}
            onPointerCancel={pointer.onPointerCancel}
            onPointerLeave={pointer.onPointerLeave}
            onContextMenu={onContextMenu}
          />
          {/* Not in a sliver of the row: the words are a line high. */}
          {invite && invite.height >= 20 && (
            <p className="tl-empty" style={invite}>
              {m.timeline.empty}
            </p>
          )}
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
      <Leave>{menu && <TimelineMenu on={menu} onClose={() => setMenu(null)} />}</Leave>
    </>
  )
}

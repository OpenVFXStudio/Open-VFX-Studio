// The list of caption lines: the rows in sight, the one under the playhead lit and kept in sight, the one being edited in
// place of its row.
import { memo, useCallback, useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent, type ReactNode } from 'react'
import { useT } from '../i18n'
import { useStudio } from '../store'
import { trackTag } from '../timeline/rows'
import { isMenuKey, menuAtElement, type MenuAt } from '../ui/ContextMenu'
import { sequenceNow } from './edit'
import { LineEditor } from './LineEditor'
import { lineAt, lineTime, matches, type Find, type Line } from './lines'
import { placeOf } from './waiting'

/** A row, and the one being edited, in pixels (words.css has the same numbers). */
const ROW = 52
const EDIT = 138
/** Rows drawn beyond the ones in sight, each way. */
const SPARE = 6
/** The height taken for the list where nothing is laid out (tests). */
const NO_LAYOUT = 600

type ListProps = {
  lines: readonly Line[]
  /** Lines of several tracks are shown: each has its track's tag. */
  tags: boolean
  find: Find
  fps: number
  held: boolean
  chosen: ReadonlySet<string>
  editing: string | null
  onEdit(id: string | null): void
  onRemove(ids: readonly string[]): void
  onMenu(at: MenuAt, line: Line): void
  onRemoveMenu(el: HTMLElement, line: Line): void
}
type Latest = Pick<ListProps, 'lines' | 'chosen' | 'onEdit' | 'onMenu'>

export function LineList({ lines, tags, find, fps, held, chosen, editing, onEdit, onRemove, onMenu, onRemoveMenu }: ListProps) {
  const w = useT().words
  const box = useRef<HTMLDivElement>(null)
  const [view, setView] = useState({ top: 0, height: NO_LAYOUT })
  // Only when the playhead crosses into another line, not on every frame of playback.
  const current = useStudio((s) => lineAt(lines, s.playhead))
  const place = useStudio(placeOf)
  const open = editing === null ? -1 : lines.findIndex((l) => l.id === editing)
  const extra = open >= 0 ? EDIT - ROW : 0
  const topOf = useCallback((i: number) => i * ROW + (open >= 0 && i > open ? extra : 0), [open, extra])
  /** The line the last click or arrow was on: Shift chooses from it, the arrows go on from it. */
  const anchor = useRef<string | null>(null)

  const see = useCallback(() => {
    const el = box.current
    if (!el) return
    const [top, height] = [el.scrollTop, el.clientHeight || NO_LAYOUT]
    setView((v) => (v.top === top && v.height === height ? v : { top, height }))
  }, [])
  useLayoutEffect(() => {
    see()
    const ro = typeof ResizeObserver === 'undefined' ? null : new ResizeObserver(see)
    if (box.current) ro?.observe(box.current)
    return () => ro?.disconnect()
  }, [see])

  const bring = useCallback(
    (i: number) => {
      const el = box.current
      if (!el || i < 0) return
      const [top, h] = [topOf(i), i === open ? EDIT : ROW]
      const room = el.clientHeight || NO_LAYOUT
      if (top < el.scrollTop || top + h > el.scrollTop + room) el.scrollTop = Math.max(0, top - (room - h) / 2)
    },
    [topOf, open],
  )
  // The line under the playhead is kept in sight until the list is scrolled by hand; it is followed again once it is back
  // in sight.
  const follows = useRef(true)
  const inSight = current >= 0 && topOf(current) + ROW > view.top && topOf(current) < view.top + view.height
  useEffect(() => {
    if (inSight) follows.current = true
  }, [inSight, current])
  const bringRef = useRef(bring)
  bringRef.current = bring
  useEffect(() => {
    if (follows.current && editing === null) bringRef.current(current)
  }, [current, editing])
  useEffect(() => bringRef.current(open), [open])

  const latest = useRef<Latest>({ lines, chosen, onEdit, onMenu })
  latest.current = { lines, chosen, onEdit, onMenu }
  const go = useCallback((line: Line, how: { add?: boolean; range?: boolean } = {}) => {
    const s = useStudio.getState()
    const { lines, chosen, onEdit } = latest.current
    if (how.range && anchor.current) {
      const [a, b] = [lines.findIndex((l) => l.id === anchor.current), lines.findIndex((l) => l.id === line.id)]
      if (a >= 0) return s.setSelection([line.id, ...lines.slice(Math.min(a, b), Math.max(a, b) + 1).flatMap((l) => (l.id === line.id ? [] : [l.id]))])
    }
    anchor.current = line.id
    if (how.add) return s.setSelection(chosen.has(line.id) ? s.selection.filter((x) => x !== line.id) : [line.id, ...s.selection])
    onEdit(null)
    s.setSelection([line.id])
    s.setPlayhead(line.start)
  }, [])

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    if (e.target !== e.currentTarget) return
    // The last one chosen is first in the selection: Shift+arrows go on from it, not from the anchor.
    const last = lines.findIndex((l) => l.id === useStudio.getState().selection[0])
    const here = last >= 0 ? last : current
    const line = lines[here]
    const step = e.key === 'ArrowDown' ? 1 : e.key === 'ArrowUp' ? -1 : e.key === 'PageDown' ? 8 : e.key === 'PageUp' ? -8 : e.key === 'Home' ? -Infinity : e.key === 'End' ? Infinity : 0
    if (step) {
      const to = Math.min(lines.length - 1, Math.max(0, here + step))
      go(lines[to]!, { range: e.shiftKey })
      bring(to)
    } else if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'a') useStudio.getState().setSelection(lines.map((l) => l.id))
    else if ((e.key === 'Enter' || e.key === 'F2') && line && !held) onEdit(line.id)
    else if ((e.key === 'Delete' || e.key === 'Backspace') && !held) {
      const ids = lines.filter((l) => chosen.has(l.id)).map((l) => l.id)
      if (ids.length) onRemove(ids)
    } else if (isMenuKey(e) && line) {
      const el = box.current?.querySelector<HTMLElement>(`[data-line="${line.id}"]`)
      if (el) onMenu({ ...menuAtElement(el), back: box.current }, line)
    } else return
    e.preventDefault()
    e.stopPropagation()
  }

  const rowAt = (y: number) => (open >= 0 && y > (open + 1) * ROW ? Math.max(open, Math.floor((y - extra) / ROW)) : Math.floor(y / ROW))
  const from = Math.max(0, rowAt(view.top) - SPARE)
  const to = Math.min(lines.length, rowAt(view.top + view.height) + 1 + SPARE)
  const tracks = sequenceNow()?.tracks
  const tagOf = (l: Line) => (tags && tracks?.[l.index] ? trackTag(tracks, l.index) : null)
  const rows: ReactNode[] = []
  const draw = (i: number) => {
    const l = lines[i]!
    if (i !== open) {
      rows.push(<LineRow key={l.id} line={l} top={topOf(i)} fps={fps} tag={tagOf(l)} find={find} now={i === current} on={chosen.has(l.id)} held={held} onGo={go} latest={latest} />)
      return
    }
    rows.push(
      <LineEditor
        key={`${place} ${l.id}`}
        line={l}
        top={topOf(i)}
        fps={fps}
        held={held}
        tag={tagOf(l)}
        onDone={(on) => {
          const next = on ? lines[i + 1] : undefined
          if (next) {
            go(next)
            onEdit(next.id)
          } else {
            onEdit(null)
            box.current?.focus()
          }
        }}
        onRemove={(el) => onRemoveMenu(el, l)}
      />,
    )
  }
  // The line being edited stays while it is scrolled away: what is typed is not lost.
  if (open >= 0 && open < from) draw(open)
  for (let i = from; i < to; i++) draw(i)
  if (open >= to) draw(open)

  return (
    <div
      ref={box}
      className="words-list scroll-area"
      role="listbox"
      aria-label={w.list}
      aria-multiselectable="true"
      {...(current >= from && current < to ? { 'aria-activedescendant': `line-${lines[current]!.id}` } : {})}
      tabIndex={0}
      onKeyDown={onKeyDown}
      onScroll={see}
      onWheel={() => (follows.current = false)}
      onPointerDown={(e) => {
        // The scroll bar.
        if (e.target === e.currentTarget) follows.current = false
      }}
    >
      <div className="words-rows" style={{ height: lines.length * ROW + extra }}>
        {rows}
      </div>
    </div>
  )
}

/** A text with the words searched for lit up. */
function Lit({ text, find }: { text: string; find: Find }) {
  if (!find.text) return <>{text}</>
  const shown = text.normalize('NFC')
  const out: ReactNode[] = []
  let at = 0
  for (const [a, b] of matches(shown, find)) {
    out.push(shown.slice(at, a), <mark key={a}>{shown.slice(a, b)}</mark>)
    at = b
  }
  return (
    <>
      {out}
      {shown.slice(at)}
    </>
  )
}

type RowProps = {
  line: Line
  top: number
  fps: number
  tag: string | null
  find: Find
  now: boolean
  on: boolean
  held: boolean
  onGo(line: Line, how?: { add?: boolean; range?: boolean }): void
  latest: { readonly current: Latest }
}
const LineRow = memo(function LineRow({ line, top, fps, tag, find, now, on, held, onGo, latest }: RowProps) {
  const w = useT().words
  return (
    <div
      id={`line-${line.id}`}
      data-line={line.id}
      role="option"
      aria-selected={on}
      {...(now ? { 'aria-current': 'time' as const } : {})}
      className={`words-line${now ? ' now' : ''}${on ? ' on' : ''}${line.track.muted ? ' off' : ''}`}
      style={{ transform: `translateY(${top}px)` }}
      onClick={(e) => onGo(line, { add: e.ctrlKey || e.metaKey, range: e.shiftKey })}
      onDoubleClick={() => !held && latest.current.onEdit(line.id)}
      onContextMenu={(e) => {
        e.preventDefault()
        latest.current.onMenu({ x: e.clientX, y: e.clientY, back: e.currentTarget.closest<HTMLElement>('.words-list') }, line)
      }}
    >
      <span className="words-when">
        <span>{lineTime(line.start, fps)}</span>
        {tag && <span className="words-tag">{tag}</span>}
      </span>
      <span className={line.text ? 'words-text' : 'words-text none'}>{line.text ? <Lit text={line.text} find={find} /> : w.text}</span>
    </div>
  )
})

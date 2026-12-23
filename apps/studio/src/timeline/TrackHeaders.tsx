// The column of track headers beside the canvas: a tag (V1, A1), the name, and the track's switches. DOM, but only the
// rows in sight are mounted; they take their places from the same rows as the canvas and scroll with it.
import { memo, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent, type PointerEvent as ReactPointerEvent } from 'react'
import type { Op, Track } from '@ovs/project'
import { switchDuck } from '../sound/ducking'
import { useT, type Messages } from '../i18n'
import { agentBusy, useStudio } from '../store'
import { askConfirm } from '../ui/ConfirmDialog'
import { ContextMenu, isMenuKey, menuAtElement, type MenuAt, type MenuItem } from '../ui/ContextMenu'
import { Leave } from '../ui/Leave'
import { voiceTake } from '../voice/taking'
import { lightInkOn } from './draw'
import { CAPTIONS_GROUP, clampTrackHeight, groupId, nameIsTag, ROW_SIZES, soundOff, trackName, trackTag, visibleRows, type GroupRow, type Row, type RowSize, type TrackRow } from './rows'
import { addTrackOps, freeGroupName, groupWithOps, moveTrackOps, setTracks, TRACK_COLORS } from './trackEdits'

/** Line icons on a 24 px grid. */
export const SWITCH_ICON = {
  eye: 'M2.5 12s3.5-6 9.5-6 9.5 6 9.5 6-3.5 6-9.5 6-9.5-6-9.5-6zM12 9.5a2.5 2.5 0 1 0 0 5 2.5 2.5 0 0 0 0-5z',
  speaker: 'M4 9h4l5-4v14l-5-4H4zM16.5 9a4 4 0 0 1 0 6',
  solo: 'M5 14v-2a7 7 0 0 1 14 0v2M4.5 14H8v5H4.5zM16 14h3.5v5H16z',
  lock: 'M6 11h12v9H6zM8.5 11V8a3.5 3.5 0 0 1 7 0v3',
  unlocked: 'M6 11h12v9H6zM8.5 11V7a3.5 3.5 0 0 1 6.8-1.2',
  /** Closing up to what is before it: struck through while the track does not follow cuts. */
  follow: 'M4 6v12M20 12H9M13 8l-4 4 4 4',
  fold: 'M9 6l6 6-6 6',
} as const
const ICON = SWITCH_ICON

function Icon({ d, off }: { d: string; off?: boolean }) {
  return (
    <svg viewBox="0 0 24 24" aria-hidden="true">
      <path d={d} />
      {off && <path d="M4 4l16 16" />}
    </svg>
  )
}

/** What a header shows as the track's name. One that only repeats a tag, its own or another track's (V1, or the first
 *  caption track's CC), reads as its kind, quieter: "V2 Video", not "V2 V1". */
function shownName(track: Track, m: Messages): { text: string; plain: boolean } {
  const plain = nameIsTag(track)
  return { text: plain ? m.timeline.kind[track.kind] : trackName(track, m), plain }
}

interface Props {
  sequence: string
  tracks: readonly Track[]
  rows: readonly Row[]
  scrollY: number
  /** The rows' height in sight (the ruler's left out). */
  height: number
  size: RowSize
  onSize(size: RowSize): void
  onOpen(group: string, open: boolean): void
  onDragHeight(drag: { track: number; height: number } | null): void
  /** A wheel over the headers scrolls the rows. */
  onScroll(dy: number): void
  /** Focus goes here when the header that had it scrolls away. */
  onLostFocus(): void
}

/** Rows mounted past either edge, so a quick scroll never shows an empty column. */
const EXTRA_PX = 80

type Menu = { at: MenuAt; of: 'track' | 'color'; track: string } | { at: MenuAt; of: 'group'; group: string }

export const apply = (ops: Op[]): void => {
  if (ops.length) void useStudio.getState().applyLocal(ops)
}

export const TrackHeaders = memo(function TrackHeaders(p: Props) {
  const { sequence, tracks, rows, onSize, onOpen, onDragHeight } = p
  const m = useT()
  const held = useStudio(agentBusy)
  const column = useRef<HTMLDivElement>(null)
  /** The track or group whose name is being changed. */
  const [renaming, setRenaming] = useState<string | null>(null)
  const [menu, setMenu] = useState<Menu | null>(null)
  const shown = useMemo(() => visibleRows(rows, p.scrollY - EXTRA_PX, p.scrollY + p.height + EXTRA_PX), [rows, p.scrollY, p.height])

  // Shift and the wheel make every row smaller or larger; the wheel alone scrolls them. Needs a non-passive listener.
  const wheel = useRef((_e: WheelEvent) => {})
  wheel.current = (e) => {
    e.preventDefault()
    if (!e.shiftKey) return p.onScroll(e.deltaY)
    const next = ROW_SIZES[ROW_SIZES.indexOf(p.size) + ((e.deltaY || e.deltaX) < 0 ? 1 : -1)]
    if (next) onSize(next)
  }
  useEffect(() => {
    const el = column.current
    if (!el) return
    const on = (e: WheelEvent) => wheel.current(e)
    el.addEventListener('wheel', on, { passive: false })
    return () => el.removeEventListener('wheel', on)
  }, [])

  // A focused header that scrolls out of sight is not there any more: its keys go on to the timeline.
  const focused = useRef(false)
  useLayoutEffect(() => {
    if (focused.current && (document.activeElement === document.body || !document.activeElement)) p.onLostFocus()
    focused.current = !!column.current?.contains(document.activeElement)
  })

  const rename = useCallback(
    (ids: readonly string[], patch: (name: string) => Op[], was: string, name: string | null) => {
      setRenaming(null)
      const next = name?.trim()
      if (next && next !== was && ids.length) apply(patch(next))
    },
    [],
  )

  const remove = async (t: Track) => {
    if (t.items.length && !(await askConfirm(m.timeline.deleteTrackAsk(trackName(t, m), t.items.length), m.timeline.deleteTrackYes, undefined, true))) return
    // The clips it had when asked about: one that came or changed meanwhile keeps the track.
    apply([{ op: 'removeTrack', sequence, track: t.id, items: Object.fromEntries(t.items.map((i) => [i.id, i.version])) }])
  }

  const trackItems = (i: number): MenuItem[] => {
    const t = tracks[i]!
    const tl = m.timeline
    const seq = sequence
    const op = (id: string, label: string, ops: () => Op[], o: Partial<MenuItem> = {}): MenuItem => ({ id, label, run: () => apply(ops()), disabled: held, ...o })
    const up = moveTrackOps(seq, tracks, i, -1)
    const down = moveTrackOps(seq, tracks, i, 1)
    const group = (dir: -1 | 1) => () => {
      const name = freeGroupName(tracks, tl.groupName)
      const ops = groupWithOps(seq, tracks, i, dir, name)
      // A group just made stays open: nothing the person is looking at folds away.
      if (ops.length > 1 && t.kind !== 'caption') onOpen(groupId(t.kind, name), true)
      return ops
    }
    const canGroup = t.kind !== 'caption' && t.group === undefined
    return [
      { id: 'rename', label: tl.rename, disabled: held, run: () => setRenaming(t.id) },
      { id: 'color', label: tl.color, disabled: held, run: () => setMenu((was) => was ?? { at: menuFrom.current!, of: 'color', track: t.id }) },
      ...(t.kind === 'video' ? [op('solo', t.solo ? tl.soloOff : tl.soloOn, () => setTracks(seq, [t.id], { solo: !t.solo }))] : []),
      op('follow', tl.followCuts, () => setTracks(seq, [t.id], { ripple: t.ripple === false }), { checked: t.ripple !== false, toggles: true }),
      ...(t.kind !== 'caption' ? [op('duck', m.sound.duckOn, () => switchDuck(useStudio.getState(), { id: seq, tracks: [...tracks] }, t), { checked: !!t.duck, toggles: true })] : []),
      op('up', tl.moveUp, () => up, { separatorBefore: true, disabled: held || !up.length }),
      op('down', tl.moveDown, () => down, { disabled: held || !down.length }),
      ...(canGroup ? [op('group-up', tl.groupUp, group(-1), { disabled: held || !up.length }), op('group-down', tl.groupDown, group(1), { disabled: held || !down.length })] : []),
      ...(t.kind !== 'caption' && t.group !== undefined ? [op('leave', tl.leaveGroup, () => setTracks(seq, [t.id], { group: null }))] : []),
      op('add-video', tl.addVideo, () => addTrackOps(seq, tracks, 'video', i), { separatorBefore: true }),
      op('add-audio', tl.addAudio, () => addTrackOps(seq, tracks, 'audio', i)),
      op('add-caption', tl.addCaption, () => addTrackOps(seq, tracks, 'caption', i)),
      ...ROW_SIZES.map((s, k): MenuItem => ({ id: `size-${s}`, label: tl.sizes[s], checked: p.size === s, run: () => onSize(s), ...(k === 0 ? { separatorBefore: true, heading: tl.rowSize } : {}) })),
      // One line, not two: the question that asks first says how much goes with it.
      { id: 'delete', label: t.items.length ? tl.deleteTrackMore : tl.deleteTrack, danger: true, separatorBefore: true, disabled: held || !!t.locked, run: () => void remove(t) },
    ]
  }

  const colorItems = (t: Track): MenuItem[] => [
    { id: 'none', label: m.timeline.colorNone, checked: !t.color, run: () => t.color && apply(setTracks(sequence, [t.id], { color: null })) },
    ...TRACK_COLORS.map((c): MenuItem => ({ id: c.id, label: m.timeline.colors[c.id], swatch: c.hex, checked: t.color === c.hex, run: () => t.color !== c.hex && apply(setTracks(sequence, [t.id], { color: c.hex })) })),
  ]

  const groupItems = (g: GroupRow): MenuItem[] => {
    const ids = g.tracks.map((i) => tracks[i]!.id)
    const allOff = g.tracks.every((i) => tracks[i]!.muted)
    const tl = m.timeline
    const change = (muted: boolean) => setTracks(sequence, g.tracks.filter((i) => tracks[i]!.muted !== muted).map((i) => tracks[i]!.id), { muted })
    const left = notFollowing(tracks, g)
    return [
      { id: 'open', label: g.open ? tl.close : tl.open, run: () => onOpen(g.id, !g.open) },
      { id: 'all', label: g.section === 'audio' ? (allOff ? tl.unmuteAll : tl.muteAll) : allOff ? tl.showAll : tl.hideAll, disabled: held, run: () => apply(change(!allOff)) },
      { id: 'follow', label: tl.followCuts, checked: !left.length, toggles: true, disabled: held, run: () => apply(setTracks(sequence, left.length ? left : ids, { ripple: left.length > 0 })) },
      ...(g.name !== null
        ? [
            { id: 'rename', label: tl.rename, disabled: held, separatorBefore: true, run: () => setRenaming(g.id) },
            { id: 'ungroup', label: tl.ungroup, disabled: held, run: () => apply(setTracks(sequence, ids, { group: null })) },
          ]
        : []),
    ]
  }

  // The colours open where the menu was: the place is kept past the menu's own closing.
  const menuFrom = useRef<MenuAt | null>(null)
  const openMenu = useCallback((what: { track: string } | { group: string }, at: MenuAt) => {
    menuFrom.current = at
    setMenu('track' in what ? { at, of: 'track', track: what.track } : { at, of: 'group', group: what.group })
  }, [])
  const menuTrack = menu && menu.of !== 'group' ? tracks.findIndex((t) => t.id === menu.track) : -1
  const menuGroup = menu?.of === 'group' ? rows.find((r): r is GroupRow => r.kind === 'group' && r.id === menu.group) : undefined
  const items = menu?.of === 'group' ? (menuGroup ? groupItems(menuGroup) : null) : menuTrack >= 0 ? (menu!.of === 'color' ? colorItems(tracks[menuTrack]!) : trackItems(menuTrack)) : null
  const menuLabel = menu?.of === 'group' ? (menuGroup?.name ?? m.timeline.captions) : menuTrack >= 0 ? trackName(tracks[menuTrack]!, m) : ''

  /** The arrow keys go from header to header (scrolling to one out of sight). */
  const step = useCallback(
    (row: Row, dir: -1 | 1) => {
      const list = rows.filter((r) => r.kind !== 'divider')
      const next = list[list.indexOf(row as TrackRow) + dir]
      const el = next && column.current?.querySelector<HTMLElement>(`[data-top="${next.top}"]`)
      if (!next || !el) return
      const over = next.top + next.height - (p.scrollY + p.height)
      if (next.top < p.scrollY) p.onScroll(next.top - p.scrollY)
      else if (over > 0) p.onScroll(over)
      el.focus({ preventScroll: true })
    },
    [rows, p.scrollY, p.height, p.onScroll],
  )

  return (
    <>
      <div ref={column} className="track-headers" role="group" aria-label={m.timeline.tracks} style={{ '--tl-scroll': `${-p.scrollY}px` } as React.CSSProperties}>
        <div className="track-headers-in">
          {shown.map((row) =>
            row.kind === 'divider' ? null : row.kind === 'group' ? (
              <GroupHeader
                key={row.id}
                row={row}
                left={notFollowing(tracks, row)}
                onFollow={(ids) => apply(setTracks(sequence, ids, { ripple: true }))}
                renaming={renaming === row.id}
                held={held}
                onOpen={onOpen}
                onMenu={openMenu}
                onStep={step}
                onRename={setRenaming}
                onRenamed={(name) => {
                  const ids = row.tracks.map((i) => tracks[i]!.id)
                  rename(ids, (n) => (row.open && onOpen(groupId(row.section, n), true), setTracks(sequence, ids, { group: n.slice(0, 60) })), row.name ?? '', name)
                }}
              />
            ) : (
              <TrackHeader
                key={tracks[row.track]!.id}
                row={row}
                track={tracks[row.track]!}
                tag={trackTag(tracks, row.track)}
                silent={soundOff(tracks, tracks[row.track]!)}
                sequence={sequence}
                renaming={renaming === tracks[row.track]!.id}
                held={held}
                onMenu={openMenu}
                onStep={step}
                onRename={setRenaming}
                onRenamed={rename}
                onDragHeight={onDragHeight}
              />
            ),
          )}
        </div>
      </div>
      <Leave>{menu && items && <ContextMenu key={`${menu.of}`} at={menu.at} label={menuLabel} items={items} onClose={() => setMenu(null)} />}</Leave>
    </>
  )
})

interface HeaderKeys {
  onMenu(what: { track: string } | { group: string }, at: MenuAt): void
  onStep(row: Row, dir: -1 | 1): void
  onRename(id: string): void
}

/** The keys and the right click both kinds of header take. The plain arrows only while the header itself has focus. */
function headerProps(row: Row, id: string, what: { track: string } | { group: string }, canRename: boolean, h: HeaderKeys) {
  return {
    tabIndex: 0,
    'data-top': row.top,
    onContextMenu: (e: React.MouseEvent<HTMLElement>) => {
      e.preventDefault()
      h.onMenu(what, { x: e.clientX, y: e.clientY, back: e.currentTarget })
    },
    onKeyDown: (e: KeyboardEvent<HTMLElement>) => {
      if ((e.target as HTMLElement).tagName === 'INPUT') return
      const arrow = e.key === 'ArrowUp' ? -1 : e.key === 'ArrowDown' ? 1 : 0
      if (isMenuKey(e)) h.onMenu(what, menuAtElement(e.currentTarget))
      else if (e.key === 'F2' && canRename) h.onRename(id)
      else if (arrow && !e.altKey && !e.ctrlKey && !e.shiftKey && e.target === e.currentTarget) h.onStep(row, arrow)
      else return
      e.preventDefault()
      e.stopPropagation()
    },
  }
}

/** The tracks of a group that do not follow cuts. */
const notFollowing = (tracks: readonly Track[], g: GroupRow): string[] => g.tracks.flatMap((i) => (tracks[i]!.ripple === false ? [tracks[i]!.id] : []))

const GroupHeader = function GroupHeader(p: HeaderKeys & { row: GroupRow; left: string[]; onFollow(ids: string[]): void; renaming: boolean; held: boolean; onOpen(group: string, open: boolean): void; onRenamed(name: string | null): void }) {
  const { row } = p
  const m = useT()
  const name = row.name ?? m.timeline.captions
  return (
    <div
      className="track-header group"
      role="group"
      aria-label={m.timeline.groupLabel(name, row.tracks.length)}
      style={{ top: row.top, height: row.height }}
      {...headerProps(row, row.id, { group: row.id }, row.name !== null && !p.held, p)}
    >
      <button type="button" className="track-fold" aria-expanded={row.open} aria-label={row.open ? m.timeline.closeGroup(name) : m.timeline.openGroup(name)} onClick={() => p.onOpen(row.id, !row.open)}>
        <Icon d={ICON.fold} />
        {!p.renaming && (
          <span className="track-name" title={name}>
            {name}
          </span>
        )}
        {!p.renaming && <span className="track-count">{m.timeline.trackCount(row.tracks.length)}</span>}
      </button>
      {!row.open && !p.renaming && p.left.length > 0 && <Switch icon={ICON.follow} on struck className="follow" label={m.timeline.groupFollowAgain(name)} disabled={p.held} onClick={() => p.onFollow(p.left)} />}
      {p.renaming && <NameField value={row.name ?? ''} label={m.timeline.groupNameField} onDone={p.onRenamed} />}
    </div>
  )
}

const TrackHeader = memo(function TrackHeader(
  p: HeaderKeys & {
    row: TrackRow
    track: Track
    tag: string
    /** Its sound is off: it is muted, or another track is on solo. */
    silent: boolean
    sequence: string
    renaming: boolean
    held: boolean
    onRenamed(ids: readonly string[], patch: (name: string) => Op[], was: string, name: string | null): void
    onDragHeight(drag: { track: number; height: number } | null): void
  },
) {
  const { row, track, sequence, held } = p
  const m = useT()
  const tl = m.timeline
  const sound = track.kind === 'audio'
  const { text, plain } = shownName(track, m)
  // The switches name another track's tag no more than the header does.
  const name = trackName(track, m)
  const called = nameIsTag(track) && track.name !== 'CC' ? p.tag : name
  const set = (patch: Parameters<typeof setTracks>[2]) => apply(setTracks(sequence, [track.id], patch))
  const off = track.muted || (sound && p.silent)
  // A caption track under the captions' own row needs no tag: its row says what it is.
  const tagged = row.inGroup !== CAPTIONS_GROUP
  const cls = ['track-header', track.kind, off ? 'off' : '', row.inGroup !== undefined ? 'in-group' : ''].filter(Boolean).join(' ')
  return (
    <div
      className={cls}
      role="group"
      aria-label={tl.trackLabel(p.tag, name)}
      data-track={track.id}
      style={{ top: row.top, height: row.height }}
      {...headerProps(row, track.id, { track: track.id }, !held, p)}
    >
      {tagged ? (
        <span className="track-tag" aria-hidden="true" style={track.color ? { background: track.color, color: lightInkOn(track.color) ? 'var(--tl-ink)' : 'var(--tl-ink-dark)' } : undefined}>
          {p.tag}
        </span>
      ) : (
        <span className="track-tag none" aria-hidden="true" />
      )}
      {p.renaming ? (
        <NameField value={name} label={tl.trackNameField} onDone={(typed) => p.onRenamed([track.id], (n) => setTracks(sequence, [track.id], { name: n }), name, typed)} />
      ) : (
        <span className={plain ? 'track-name plain' : 'track-name'} title={name} onDoubleClick={() => !held && p.onRename(track.id)}>
          {text}
        </span>
      )}
      <span className="track-switches">
        {/* Following cuts is how a track is: only one that does not says so, in the room its name gives up. */}
        {track.ripple === false && <Switch icon={ICON.follow} on struck className="follow" label={tl.followAgain(called)} disabled={held} onClick={() => set({ ripple: true })} />}
        {sound && (
          <Switch icon={ICON.solo} on={!!track.solo} className="solo" label={track.solo ? tl.unsoloTrack(called) : tl.soloTrack(called)} disabled={held} onClick={() => set({ solo: !track.solo })} />
        )}
        <Switch
          icon={sound ? ICON.speaker : ICON.eye}
          on={track.muted}
          struck={track.muted}
          className="shown"
          label={sound ? (track.muted ? tl.unmuteTrack(called) : tl.muteTrack(called)) : track.muted ? tl.showTrack(called) : tl.hideTrack(called)}
          disabled={held}
          onClick={() => set({ muted: !track.muted })}
        />
        <Switch icon={track.locked ? ICON.lock : ICON.unlocked} on={!!track.locked} className="lock" label={track.locked ? tl.unlockTrack(called) : tl.lockTrack(called)} disabled={held} onClick={() => set({ locked: !track.locked })} />
      </span>
      {!held && <HeightEdge row={row} onDrag={p.onDragHeight} onDone={(height) => set({ height })} own={track.height !== undefined} title={tl.dragHeight} />}
    </div>
  )
})

export function Switch({ icon, on, struck, className, label, disabled, onClick }: { icon: string; on: boolean; struck?: boolean; className: string; label: string; disabled: boolean; onClick(): void }) {
  return (
    <button type="button" className={`track-switch ${className}`} aria-label={label} title={label} aria-pressed={on} disabled={disabled} onClick={onClick} onDoubleClick={(e) => e.stopPropagation()}>
      <Icon d={icon} {...(struck ? { off: true } : {})} />
    </button>
  )
}

/** The header's lower edge: dragging it sets this track's height (one edit, when let go), Escape gives it up, a double
 *  click goes back to the height every row has. */
function HeightEdge({ row, own, title, onDrag, onDone }: { row: TrackRow; own: boolean; title: string; onDrag(drag: { track: number; height: number } | null): void; onDone(height: number | null): void }) {
  const from = useRef<{ y: number; height: number; now: number } | null>(null)
  const [dragging, setDragging] = useState(false)
  const end = (keep: boolean) => {
    const d = from.current
    from.current = null
    setDragging(false)
    if (!d) return
    if (keep && d.now !== d.height) onDone(d.now)
    onDrag(null)
  }
  const endRef = useRef(end)
  endRef.current = end
  useEffect(() => {
    if (!dragging) return
    const onKey = (e: globalThis.KeyboardEvent) => {
      const gives = e.key === 'Escape'
      if (!gives && (e.key !== ' ' || voiceTake(useStudio.getState()))) return
      e.preventDefault()
      e.stopPropagation()
      if (gives) endRef.current(false)
    }
    window.addEventListener('keydown', onKey, true)
    return () => window.removeEventListener('keydown', onKey, true)
  }, [dragging])
  // An agent that starts to edit, or the row going away, drops the half-made height.
  useEffect(() => () => endRef.current(false), [])
  return (
    <div
      className={dragging ? 'track-edge dragging' : 'track-edge'}
      title={title}
      aria-hidden="true"
      onPointerDown={(e: ReactPointerEvent<HTMLDivElement>) => {
        if (e.button !== 0) return
        e.preventDefault()
        e.currentTarget.setPointerCapture?.(e.pointerId)
        from.current = { y: e.clientY, height: row.height, now: row.height }
        setDragging(true)
      }}
      onPointerMove={(e) => {
        const d = from.current
        if (!d) return
        d.now = clampTrackHeight(d.height + e.clientY - d.y)
        onDrag({ track: row.track, height: d.now })
      }}
      onPointerUp={() => end(true)}
      onPointerCancel={() => end(false)}
      onDoubleClick={() => own && onDone(null)}
    />
  )
}

/** A name being changed in its place: Enter or leaving it keeps the new one, Escape gives it up. One left as it was is no
 *  new one: an agent may have renamed it meanwhile. */
function NameField({ value, label, onDone }: { value: string; label: string; onDone(name: string | null): void }) {
  const ref = useRef<HTMLInputElement>(null)
  const was = useRef(value)
  const done = useRef(false)
  useEffect(() => {
    ref.current?.focus({ preventScroll: true })
    ref.current?.select()
  }, [])
  const finish = (name: string | null, back = true) => {
    if (done.current) return
    done.current = true
    const header = ref.current?.closest<HTMLElement>('.track-header')
    onDone(name === was.current ? null : name)
    if (back) header?.focus({ preventScroll: true })
  }
  // A header scrolled out of sight goes, and its field with it: what was typed is kept, as when it is left.
  const leave = useRef(finish)
  leave.current = finish
  useLayoutEffect(() => {
    const field = ref.current!
    return () => {
      if (field.value !== was.current) leave.current(field.value, false)
    }
  }, [])
  return (
    <input
      ref={ref}
      className="track-name-field"
      aria-label={label}
      defaultValue={value}
      maxLength={60}
      onKeyDown={(e) => {
        e.stopPropagation()
        if (e.key === 'Enter' && !e.nativeEvent.isComposing) finish(e.currentTarget.value)
        else if (e.key === 'Escape') finish(null)
      }}
      onBlur={(e) => finish(e.currentTarget.value, false)}
    />
  )
}

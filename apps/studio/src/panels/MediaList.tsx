// The media library's files, as tiles or as lines: folders, order, what to show, choosing several. Only those in sight
// are on the page (a project may have hundreds). It fills the panel and scrolls itself.
import { useEffect, useLayoutEffect, useMemo, useRef, useState, type DragEvent, type KeyboardEvent, type MouseEvent } from 'react'
import { markedPart, type Asset, type Bin } from '@ovs/project'
import { canReveal, reveal } from '../desktop'
import { t as words, useT } from '../i18n'
import { assetName, clock, describeAsset, displayName, promptOf } from '../media'
import {
  binsByName,
  checkMedia,
  choose,
  goInto,
  inBin,
  inSight,
  lookAs,
  newFolder,
  placed,
  putIn,
  removeFolder,
  removeMedia,
  renameFolder,
  resetLibrary,
  rowsOf,
  shows,
  SHOWS,
  sortBy,
  SORTS,
  startRelink,
  tilesOf,
  useLibrary,
  type Row,
} from '../mediaLibrary'
import { useTiles } from '../shownSize'
import { agentBusy, useStudio } from '../store'
import { clipFor, exchange } from '../timeline/exchange'
import { ContextMenu, isMenuKey, menuAtAnchor, menuAtElement, type MenuAt, type MenuItem } from '../ui/ContextMenu'
import { Leave } from '../ui/Leave'
import { AssetMenu } from './AssetMenu'
import { carry } from '../timeline/incoming'
import { closeSource, showSource, toggleSource } from '../source/act'
import { fileShown } from '../source/shown'
import { addAsset, addAssets, ASSET_DRAG_TYPE, ASSETS_DRAG_TYPE, draggedIds, HoverVideo, Thumb } from './MediaPanel'
import { RelinkDialog } from './RelinkDialog'
import '../styles/media.css'

const CHECK_AFTER_MS = 400
/** The list's height until it is measured (the first moment, and tests). */
const FIRST_HEIGHT = 800
/** The same for its width, and what `.media-scroll` pads at its two sides. */
const FIRST_WIDTH = 276
const SIDES = 24
const NO_BINS: Bin[] = []

type Menu = { at: MenuAt } & ({ what: 'file'; asset: Asset } | { what: 'folder'; bin: Bin } | { what: 'move'; assets: string[] } | { what: 'sort' } | { what: 'show' })

const Icon = ({ d }: { d: string }) => (
  <svg width="16" height="16" viewBox="0 0 24 24" aria-hidden="true" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round">
    <path d={d} />
  </svg>
)
const FOLDER = 'M3.5 7A1.5 1.5 0 0 1 5 5.5h4l2 2.5h8a1.5 1.5 0 0 1 1.5 1.5v8A1.5 1.5 0 0 1 19 19H5a1.5 1.5 0 0 1-1.5-1.5z'

/** The line an event is on. */
const rowUnder = (e: { target: EventTarget }) => (e.target as HTMLElement).closest<HTMLElement>('[data-row]')

/** `assets`: the files to list; `narrowed`: they are what a search or a kind left, so folders do not show. */
export function MediaList({ assets, fps, narrowed = false }: { assets: Asset[]; fps: number; narrowed?: boolean }) {
  const m = useT()
  const w = m.media
  const dir = useStudio((s) => s.dir)
  const bins = useStudio((s) => s.project?.bins) ?? NO_BINS
  const sequences = useStudio((s) => s.sequences)
  const held = useStudio(agentBusy)
  const { sort, desc, show, look, inside: open, shut, chosen, cursor, naming, checked } = useLibrary()
  const tiles = look === 'tiles'
  const [menu, setMenu] = useState<Menu | null>(null)
  const [over, setOver] = useState<string | null>(null)
  /** The tile the pointer is on: its video plays. */
  const [near, setNear] = useState<string | null>(null)

  const last = useRef(dir)
  useEffect(() => {
    if (last.current !== dir) resetLibrary()
    last.current = dir
  }, [dir])
  // Asked again when the timeline or the files change (a moment later: a drag makes many changes), and when the window
  // is come back to, as files are moved outside it.
  useEffect(() => {
    const id = setTimeout(() => void checkMedia(), CHECK_AFTER_MS)
    return () => clearTimeout(id)
  }, [sequences, assets.length, show])
  useEffect(() => {
    const again = () => void checkMedia()
    window.addEventListener('focus', again)
    return () => window.removeEventListener('focus', again)
  }, [])

  // The sizes it says are told by the thumbnails.
  useTiles()
  const missing = assets.filter((a) => a.missing).length
  const kept = useMemo(() => assets.filter((a) => shows(a, show, checked)), [assets, show, checked])
  // A search, and the unused or missing ones, look through all folders.
  const flat = narrowed || show !== 'all'
  const rows = useMemo(() => (tiles ? tilesOf(kept, bins, { sort, desc, inside: open }, flat) : rowsOf(kept, bins, { sort, desc, shut }, flat)), [tiles, kept, bins, sort, desc, open, shut, flat])
  /** The folder the tiles are in. */
  const folderOpen = tiles && !flat ? bins.find((b) => b.id === open) : undefined
  const files = useMemo(() => rows.flatMap((r) => ('asset' in r ? [r.id] : [])), [rows])
  const picked = useMemo(() => files.filter((id) => chosen.includes(id)), [files, chosen])

  // Only the lines in sight are drawn.
  const box = useRef<HTMLDivElement>(null)
  const [view, setView] = useState({ top: 0, height: FIRST_HEIGHT, width: FIRST_WIDTH })
  const measure = () => {
    const el = box.current
    if (el) setView((v) => ({ top: el.scrollTop, height: el.clientHeight || v.height, width: el.clientWidth ? el.clientWidth - SIDES : v.width }))
  }
  useLayoutEffect(() => {
    measure()
    if (typeof ResizeObserver === 'undefined' || !box.current) return
    const o = new ResizeObserver(measure)
    o.observe(box.current)
    return () => o.disconnect()
  }, [])
  const { boxes, cols, total } = useMemo(() => placed(rows, look, view.width), [rows, look, view.width])
  const { first, last: end } = inSight(boxes, view.top, view.height)
  // Another folder or look starts at its top (its own effect: the list is the same element).
  useLayoutEffect(() => {
    if (box.current) box.current.scrollTop = 0
    measure()
  }, [folderOpen?.id, look])
  // Opened at a file (Show in Media): it is in sight once the list knows its width. The cursor's line is always drawn.
  useEffect(() => {
    const id = requestAnimationFrame(() => [...(box.current?.querySelectorAll<HTMLElement>('[data-row]') ?? [])].find((x) => x.dataset.row === useLibrary.getState().cursor)?.scrollIntoView?.({ block: 'nearest' }))
    return () => cancelAnimationFrame(id)
  }, [])
  const at = rows.findIndex((r) => r.id === cursor)
  // The line the keys act on stays on the page, so it keeps the focus while it is scrolled away.
  const drawn = rows.map((r, i) => ({ r, i })).filter(({ i }) => (i >= first && i <= end) || i === at)

  const go = (i: number) => {
    const r = rows[i]!
    const el = box.current!
    const b = boxes[i]!
    if (b.top < el.scrollTop) el.scrollTop = b.top
    else if (b.top + b.height > el.scrollTop + el.clientHeight) el.scrollTop = b.top + b.height - el.clientHeight
    // It may only be drawn once the list has followed.
    requestAnimationFrame(() => focusRow(r.id))
  }
  const focusRow = (id: string | null) => {
    const row = [...(box.current?.querySelectorAll<HTMLElement>('[data-row]') ?? [])].find((x) => x.dataset.row === id)
    // None yet (a folder just opened): the first one; an empty list keeps it itself.
    ;(row ?? box.current?.querySelector<HTMLElement>('[data-row]') ?? box.current)?.focus({ preventScroll: true })
  }
  // The line that had the focus is gone (removed, or its folder closed): the focus stays in the list, on the next one,
  // so a second Delete never reaches the timeline.
  const inside = useRef(false)
  useLayoutEffect(() => {
    const now = document.activeElement
    if (inside.current && (now === document.body || now === box.current)) focusRow(cursor)
  }, [rows, cursor])
  const assetOf = (id: string) => assets.find((a) => a.id === id)
  /** What is done to a line is done to all that are chosen, when it is one of them. */
  const act = (id: string) => (picked.includes(id) ? picked : [id])
  const openBin = (id: string, open = shut.includes(id)) =>
    tiles ? goInto(id) : useLibrary.setState({ shut: open ? shut.filter((x) => x !== id) : [...new Set([...shut, id])], cursor: id })
  const addAll = (ids: string[]) => addAssets(ids.flatMap((id) => assetOf(id) ?? []))

  const openMenu = (r: Row, place: MenuAt) => {
    if ('bin' in r) return setMenu({ what: 'folder', bin: r.bin, at: place })
    if (!picked.includes(r.id)) choose(files, r.id, {})
    setMenu({ what: 'file', asset: r.asset, at: place })
  }
  const onKeyDown = (e: KeyboardEvent<HTMLElement>) => {
    const el = rowUnder(e)
    const i = rows.findIndex((r) => r.id === (el?.dataset.row ?? cursor))
    const r = rows[i]
    const ctrl = e.ctrlKey || e.metaKey
    const step = (to: number) => {
      if (!rows.length) return
      const n = Math.max(0, Math.min(rows.length - 1, to))
      const next = rows[n]!
      if ('asset' in next) {
        choose(files, next.id, { range: e.shiftKey })
        if (!e.shiftKey) showSource(next.id)
      } else useLibrary.setState({ cursor: next.id })
      go(n)
    }
    if (r && isMenuKey(e)) openMenu(r, menuAtElement(el ?? e.currentTarget))
    // Nothing under the keys yet (a folder just opened): they start at the first one.
    else if (i < 0 && e.key.startsWith('Arrow')) step(0)
    else if (e.key === 'ArrowDown') step(i + cols)
    else if (e.key === 'ArrowUp') step(i < cols ? i : i - cols)
    else if (tiles && e.key === 'ArrowRight') step(i + 1)
    else if (tiles && e.key === 'ArrowLeft') step(i - 1)
    else if (folderOpen && e.key === 'Backspace') goInto(null)
    else if (e.key === 'Home') step(0)
    else if (e.key === 'End') step(rows.length - 1)
    else if (ctrl && e.key.toLowerCase() === 'a') useLibrary.setState({ chosen: files })
    else if (e.key === 'Escape' && (picked.length || fileShown())) {
      // A click chose it and showed it; this takes both back.
      if (picked.length) useLibrary.setState({ chosen: [] })
      closeSource()
    }
    else if (e.key === 'Delete' && r) {
      if (!held && 'bin' in r) removeFolder(r.id)
      else if (!held) void removeMedia(act(r.id), rows)
    } else if (e.key === 'Delete') {
      // Nothing left to remove: the key still ends here.
    } else if (!r || (e.target as HTMLElement).tagName === 'BUTTON') return
    else if ('bin' in r) {
      if (e.key === 'Enter' || e.key === ' ') openBin(r.id)
      else if (e.key === 'ArrowLeft') openBin(r.id, false)
      else if (e.key === 'ArrowRight') openBin(r.id, true)
      else if (e.key === 'F2' && !held) useLibrary.setState({ naming: r.id })
      else return
    } else if (e.key === 'Enter') addAll(act(r.id))
    else if (e.key === ' ' && ctrl) choose(files, r.id, { toggle: true })
    // Plays it in the viewer.
    else if (e.key === ' ') {
      if (!picked.includes(r.id)) choose(files, r.id, {})
      if (showSource(r.id)) toggleSource()
    }
    else return
    // The timeline has keys of its own for these (Delete, Ctrl+A, the arrows).
    e.preventDefault()
    e.stopPropagation()
  }

  // Lines dragged onto a folder go into it; onto a file, into the folder that file is in (or out of theirs).
  const canDrop = (e: DragEvent) => bins.length > 0 && show === 'all' && !narrowed && !held && e.dataTransfer.types.includes(ASSET_DRAG_TYPE)
  const binUnder = (e: DragEvent): string | null => {
    const id = rowUnder(e)?.dataset.row
    return id === undefined ? null : bins.some((b) => b.id === id) ? id : inBin(bins, id)
  }

  const folder = (r: Row & { bin: Bin; open: boolean }) => {
    const n = r.bin.assets.filter((a) => assetOf(a)).length
    return {
      props: {
        'data-testid': 'media-folder',
        'aria-selected': false,
        ...(tiles ? {} : { 'aria-expanded': r.open }),
        'aria-label': w.folderOf(r.bin.name, n),
        className: `${tiles ? 'media-tile is-folder' : 'media-folder'}${over === r.id ? ' over' : ''}`,
        // A tile opens as in Explorer: a click chooses it, two open it.
        onClick: () => void (naming !== r.id && (tiles ? useLibrary.setState({ chosen: [], cursor: r.id, anchor: null }) : openBin(r.id))),
        onDoubleClick: () => void (tiles && naming !== r.id && openBin(r.id)),
      },
      inner: tiles ? (
        <>
          <span className="media-picture">
            <Icon d={FOLDER} />
            <span className="media-length">{n}</span>
          </span>
          {naming === r.id ? <NameField bin={r.bin} label={w.folderName} /> : <span className="media-name">{r.bin.name}</span>}
        </>
      ) : (
        <>
          <svg width="12" height="12" viewBox="0 0 12 12" aria-hidden="true">
            <path d={r.open ? 'M2.5 4.5 6 8l3.5-3.5' : 'M4.5 2.5 8 6l-3.5 3.5'} fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" />
          </svg>
          <Icon d={FOLDER} />
          {naming === r.id ? <NameField bin={r.bin} label={w.folderName} /> : <span className="media-name">{r.bin.name}</span>}
          <span className="media-folder-n">{n}</span>
        </>
      ),
    }
  }
  const file = (r: Row & { asset: Asset; inside: boolean }) => {
    const a = r.asset
    const part = a.missing || a.kind === 'image' ? null : markedPart(a.marks, fps, a.durationFrames)
    /** The marked part, as a line along the bottom of its picture. */
    const marked = part && <i className="media-part" data-testid="media-part" style={{ left: `${(part.in / a.durationFrames) * 100}%`, width: `${((part.out - part.in) / a.durationFrames) * 100}%` }} />
    const button = a.missing ? (
      <button
        type="button"
        tabIndex={-1}
        className="media-find"
        disabled={held}
        onClick={(e) => {
          e.stopPropagation()
          void startRelink(a)
        }}
        onDoubleClick={(e) => e.stopPropagation()}
      >
        {w.find}
      </button>
    ) : (
      <button
        type="button"
        tabIndex={-1}
        className="media-add"
        aria-label={w.add}
        title={w.addAtEnd}
        onClick={(e) => {
          e.stopPropagation()
          addAsset(a)
        }}
        onDoubleClick={(e) => e.stopPropagation()}
      >
        <Icon d="M12 5v14M5 12h14" />
      </button>
    )
    return {
      props: {
        'data-testid': 'media-item',
        'data-asset': a.id,
        'aria-selected': chosen.includes(a.id),
        className: `${tiles ? 'media-tile' : 'media-item'}${a.missing ? ' missing' : ''}${r.inside ? ' inside' : ''}`,
        title: `${a.path}\n${a.missing ? w.missing : `${describeAsset(a, fps)}\n${w.howToAdd}`}`,
        onPointerEnter: () => setNear(a.id),
        onPointerLeave: () => setNear((o) => (o === a.id ? null : o)),
        draggable: true,
        onClick: (e: MouseEvent) => {
          const how = { toggle: e.ctrlKey || e.metaKey, range: e.shiftKey }
          choose(files, a.id, how)
          if (!how.toggle && !how.range) showSource(a.id)
        },
        onDoubleClick: () => {
          if (a.missing) return
          addAsset(a, { at: useStudio.getState().playhead })
          closeSource()
        },
        onDragStart: (e: DragEvent) => {
          setNear(null)
          if (!picked.includes(a.id)) choose(files, a.id, {})
          e.dataTransfer.setData(ASSET_DRAG_TYPE, a.id)
          e.dataTransfer.setData(ASSETS_DRAG_TYPE, JSON.stringify(act(a.id)))
          carry({ kind: 'assets', ids: act(a.id) })
          e.dataTransfer.effectAllowed = 'copyMove'
        },
      },
      inner: tiles ? (
        <>
          <span className="media-picture">
            <Thumb asset={a} fill />
            {near === a.id && a.kind === 'video' && !a.missing && <HoverVideo asset={a} />}
            {a.missing ? <span className="media-gone">{w.missing}</span> : a.kind !== 'image' && a.durationFrames > 0 && <span className="media-length">{clock(part ? part.out - part.in : a.durationFrames, fps)}</span>}
            {marked}
            {button}
          </span>
          <span className="media-name">{displayName(a)}</span>
        </>
      ) : (
        <>
          <span className="media-marked">
            <Thumb asset={a} />
            {marked}
          </span>
          <span className="media-text">
            {/* A generated picture by its prompt; its file name leads the second line (and the tooltip has the path). */}
            <span className="media-name">{displayName(a)}</span>
            <span className="media-meta">
              {promptOf(a) ? `${assetName(a)} · ` : ''}
              {a.missing ? w.missing : describeAsset(a, fps)}
            </span>
          </span>
          {button}
        </>
      ),
    }
  }
  const line = (r: Row, i: number) => {
    const { props, inner } = 'bin' in r ? folder(r) : file(r)
    return (
      <li
        key={r.id}
        data-row={r.id}
        role="option"
        style={tiles ? boxes[i] : { top: boxes[i]!.top, height: boxes[i]!.height }}
        tabIndex={i === at || (at < 0 && i === 0) ? 0 : -1}
        {...props}
        onContextMenu={(e) => {
          e.preventDefault()
          openMenu(r, { x: e.clientX, y: e.clientY, back: e.currentTarget })
        }}
      >
        {inner}
      </li>
    )
  }

  const close = () => setMenu(null)
  const moveItems = (ids: string[]): MenuItem[] => {
    const now = [...new Set(ids.map((id) => inBin(bins, id)))]
    const here = (bin: string | null) => now.length === 1 && now[0] === bin
    return [
      ...binsByName(bins).map((b): MenuItem => ({ id: b.id, label: b.name, checked: here(b.id), run: () => putIn(ids, b.id) })),
      ...(bins.length ? [{ id: 'none', label: w.noFolder, checked: here(null), run: () => putIn(ids, null) }] : []),
      { id: 'new', label: w.newFolder, separatorBefore: bins.length > 0, run: () => newFolder(ids) },
    ]
  }
  const drawMenu = () => {
    if (!menu) return null
    switch (menu.what) {
      case 'file': {
        const a = menu.asset
        const ids = act(a.id)
        const one = ids.length === 1
        const to = one ? clipFor(useStudio.getState(), a) : null
        const mine: MenuItem[] = [
          { id: 'add', label: w.add, disabled: held || (one && a.missing === true), run: () => addAll(ids) },
          ...(to !== null ? [{ id: 'use', label: m.pasted.exchange.use, disabled: held, run: () => exchange(to, a.id) }] : []),
          { id: 'move', label: w.moveTo, disabled: held, run: () => setMenu({ what: 'move', assets: ids, at: menu.at }) },
          ...(one ? [{ id: 'find', label: a.missing ? w.findFile : w.replace, disabled: held, run: () => void startRelink(a) }] : []),
          ...(one && !a.missing && canReveal() ? [{ id: 'reveal', label: w.showInFolder, run: () => void showFile(a) }] : []),
          { id: 'remove', label: w.remove(ids.length), disabled: held, run: () => void removeMedia(ids, rows) },
        ]
        if (one) return <AssetMenu asset={a} first={mine} at={menu.at} onClose={close} />
        return <ContextMenu at={menu.at} label={w.chosen(ids.length)} items={mine} onClose={close} />
      }
      case 'folder': {
        const b = menu.bin
        const items: MenuItem[] = [
          { id: 'add', label: w.add, disabled: held || !b.assets.length, run: () => addAll(kept.filter((a) => b.assets.includes(a.id)).map((a) => a.id)) },
          { id: 'rename', label: w.rename, disabled: held, shortcut: 'F2', run: () => useLibrary.setState({ naming: b.id }) },
          { id: 'remove', label: w.removeFolder, disabled: held, run: () => removeFolder(b.id) },
        ]
        return <ContextMenu at={menu.at} label={b.name} items={items} note={w.folderRemoved} onClose={close} />
      }
      case 'move':
        return <ContextMenu key="move" at={menu.at} label={w.moveTo} items={moveItems(menu.assets)} onClose={close} />
      case 'sort':
        return <ContextMenu at={menu.at} label={w.sort} items={SORTS.map((s) => ({ id: s, label: w.sorts[s], checked: s === sort, run: () => sortBy(s) }))} note={w.sortAgain} onClose={close} />
      case 'show':
        return <ContextMenu at={menu.at} label={w.show} items={SHOWS.map((s) => ({ id: s, label: w.shows[s], checked: s === show, run: () => useLibrary.setState({ show: s, chosen: [] }) }))} onClose={close} />
    }
  }

  const removable = picked.length ? picked : files
  const none = narrowed || show === 'all' ? w.noneFits : show === 'missing' ? w.noneMissing : checked ? w.allUsed : ''
  return (
    <>
      <div className="media-bar">
        <button type="button" className={show === 'all' ? undefined : 'on'} aria-haspopup="menu" aria-label={`${w.show}: ${w.shows[show]}`} onClick={(e) => setMenu({ what: 'show', at: menuAtAnchor(e.currentTarget) })}>
          {w.shows[show]}
          <Icon d="M7 10l5 5 5-5" />
        </button>
        <button type="button" aria-haspopup="menu" aria-label={`${w.sort}: ${w.sorts[sort]}, ${desc ? w.down : w.up}`} onClick={(e) => setMenu({ what: 'sort', at: menuAtAnchor(e.currentTarget) })}>
          {w.sorts[sort]}
          <Icon d={desc ? 'M12 5v14M6 13l6 6 6-6' : 'M12 19V5M6 11l6-6 6 6'} />
        </button>
        <span className="media-chosen" role="status">
          {picked.length > 1 ? w.chosen(picked.length) : ''}
        </span>
        <button type="button" className="media-new" aria-label={tiles ? w.asList : w.asTiles} title={tiles ? w.asList : w.asTiles} onClick={() => lookAs(tiles ? 'list' : 'tiles')}>
          <Icon d={tiles ? 'M8 6h12M8 12h12M8 18h12M4 6h.01M4 12h.01M4 18h.01' : 'M4 4h6.5v6.5H4zM13.5 4H20v6.5h-6.5zM4 13.5h6.5V20H4zM13.5 13.5H20V20h-6.5z'} />
        </button>
        <button type="button" className="media-new" aria-label={w.newFolder} title={w.newFolder} disabled={held} onClick={() => newFolder(picked)}>
          <Icon d={`${FOLDER}M12 10.5v5M9.5 13h5`} />
        </button>
      </div>
      {missing > 0 && show === 'all' && (
        <p className="media-note">
          <span>{w.someMissing(missing)}</span>
          <button type="button" onClick={() => useLibrary.setState({ show: 'missing', chosen: [] })}>
            {w.showThem}
          </button>
        </p>
      )}
      {show === 'unused' && files.length > 0 && (
        <p className="media-note">
          <span>{w.notUsed}</span>
          <button type="button" disabled={held} onClick={() => void removeMedia(removable, rows)}>
            {w.removeAll}
          </button>
        </p>
      )}
      {folderOpen && (
        <nav
          className={over === '' ? 'media-path over' : 'media-path'}
          aria-label={w.path}
          onDragOver={(e) => {
            if (!canDrop(e)) return
            e.preventDefault()
            e.dataTransfer.dropEffect = 'move'
            setOver('')
          }}
          onDragLeave={(e) => !e.currentTarget.contains(e.relatedTarget as Node | null) && setOver(null)}
          onDrop={(e) => {
            setOver(null)
            if (!canDrop(e)) return
            e.preventDefault()
            e.stopPropagation()
            putIn(draggedIds(e.dataTransfer), null)
          }}
        >
          <button type="button" onClick={() => goInto(null)}>
            <Icon d="M15 5l-7 7 7 7" />
            {w.allFolders}
          </button>
          <span>{folderOpen.name}</span>
        </nav>
      )}
      <div
        className="media-scroll"
        ref={box}
        data-testid="media-scroll"
        tabIndex={-1}
        onScroll={measure}
        onKeyDown={onKeyDown}
        onFocus={() => (inside.current = true)}
        onBlur={(e) => {
          const from = e.target
          setTimeout(() => from.isConnected && (inside.current = !!box.current?.contains(document.activeElement)))
        }}
      >
        {rows.length === 0 ? (
          <p className="media-empty-line">{folderOpen ? w.folderEmpty : none}</p>
        ) : (
          <ul
            className={tiles ? 'media-list as-tiles' : 'media-list'}
            role="listbox"
            aria-multiselectable="true"
            aria-label={m.tabs.media}
            style={{ height: total }}
            onDragOver={(e) => {
              if (!canDrop(e)) return
              e.preventDefault()
              e.dataTransfer.dropEffect = 'move'
              setOver(binUnder(e))
            }}
            onDragLeave={(e) => !e.currentTarget.contains(e.relatedTarget as Node | null) && setOver(null)}
            onDrop={(e) => {
              setOver(null)
              if (!canDrop(e)) return
              e.preventDefault()
              e.stopPropagation()
              putIn(draggedIds(e.dataTransfer), binUnder(e))
            }}
          >
            {drawn.map(({ r, i }) => line(r, i))}
          </ul>
        )}
      </div>
      <Leave>{drawMenu()}</Leave>
      <RelinkDialog />
    </>
  )
}

async function showFile(a: Asset): Promise<void> {
  const st = useStudio.getState()
  const dir = (st.dir ?? '').replace(/[\\/]+$/, '')
  const whole = /^([a-z]:)?[\\/]/i.test(a.path) ? a.path : dir.includes('\\') ? `${dir}\\${a.path.replace(/\//g, '\\')}` : `${dir}/${a.path}`
  if (!(await reveal(whole))) st.showToast(words().jobs.showInFolderFailed)
}

/** A folder's name, typed in place: Enter or a click elsewhere keeps it, Escape does not. */
function NameField({ bin, label }: { bin: Bin; label: string }) {
  const ref = useRef<HTMLInputElement>(null)
  const done = useRef(false)
  useEffect(() => {
    ref.current?.focus()
    ref.current?.select()
  }, [])
  const finish = (save: boolean, focusRow: boolean) => {
    if (done.current) return
    done.current = true
    const row = ref.current?.closest<HTMLElement>('[data-row]')
    if (save) renameFolder(bin, ref.current?.value ?? '')
    useLibrary.setState({ naming: null })
    if (focusRow) row?.focus()
  }
  return (
    <input
      ref={ref}
      aria-label={label}
      defaultValue={bin.name}
      maxLength={60}
      onClick={(e) => e.stopPropagation()}
      onBlur={() => finish(true, false)}
      onKeyDown={(e) => {
        e.stopPropagation()
        // A Korean or Japanese word still being put together: its Enter is not ours.
        if (e.nativeEvent.isComposing) return
        if (e.key === 'Enter') finish(true, true)
        if (e.key === 'Escape') finish(false, true)
      }}
    />
  )
}

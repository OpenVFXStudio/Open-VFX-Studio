// The library's Media: the project's files as tiles, with a search and kinds (workspace/MediaFinder.tsx). The + puts one
// after what is on the timeline, a double click at the playhead, and dragging one where it is dropped.
import { useEffect, useRef, useState } from 'react'
import type { Asset } from '@ovs/project'
import { assetUrl, getMediaToken, mediaUrl } from '../api'
import { startAction } from '../actions'
import { addToTimelineOps, clock, describeAsset, displayName } from '../media'
import { useT } from '../i18n'
import { useStudio, type Job } from '../store'
import { isBusy, openRecord, useCanRecord } from '../recording'
import { EmptyState } from './EmptyState'
import { AssetMenu } from './AssetMenu'
import { RecipeCardView } from './RecipeCard'
import { isMenuKey, menuAtElement, type MenuAt } from '../ui/ContextMenu'
import { Leave } from '../ui/Leave'
import { findMedia, showAllMedia, useMediaFind } from '../workspace/find'
import { MediaFinder } from '../workspace/MediaFinder'
import '../styles/media.css'

/** dataTransfer type a dragged asset carries (its id). */
export const ASSET_DRAG_TYPE = 'application/x-ovs-asset'

/** Adds `asset` to the current sequence (at `at` on `track` when given). */
export function addAsset(asset: Asset, opts: { at?: number; track?: string } = {}): void {
  const st = useStudio.getState()
  const seq = st.currentSequence ? st.sequences.get(st.currentSequence) : undefined
  if (!seq || !st.project) return
  const ops = addToTimelineOps(seq, asset, st.project.fps, opts)
  if (ops.length) void st.applyLocal(ops)
}

type Tile = { url: string; w: number; h: number; cols: number }

/** The Media row's thumbnail box. */
const THUMB_W = 64
const THUMB_H = 36
const r2 = (n: number) => Math.round(n * 100) / 100

/** A sheet's first tile cropped to the row's box, whatever the video's shape (DESIGN.md §5: cropped to the box): the
 *  sheet is scaled so the tile covers the box and the tile's middle shows. */
export function coverTile(tile: Tile): { backgroundSize: string; backgroundPosition: string; height?: number } {
  const scale = Math.max(THUMB_W / tile.w, THUMB_H / tile.h)
  const x = (tile.w * scale - THUMB_W) / 2
  const y = (tile.h * scale - THUMB_H) / 2
  return { backgroundSize: `${r2(tile.cols * tile.w * scale)}px auto`, backgroundPosition: `${x ? -r2(x) : 0}px ${y ? -r2(y) : 0}px` }
}

/** The same for a tile of the grid, 16:9 at any width: in parts of the box's width (a size container). */
export function tileCover(tile: Tile): { backgroundSize: string; backgroundPosition: string } {
  const scale = Math.max(100 / tile.w, 56.25 / tile.h)
  const x = (tile.w * scale - 100) / 2
  const y = (tile.h * scale - 56.25) / 2
  return { backgroundSize: `${r2(tile.cols * tile.w * scale)}cqw auto`, backgroundPosition: `${x > 0.005 ? -r2(x) : 0}cqw ${y > 0.005 ? -r2(y) : 0}cqw` }
}

/** Resolves once the picture at `url` has loaded (or failed), so a thumbnail shows whole, never drawing in. */
function loadPicture(url: string): Promise<boolean> {
  if (typeof Image === 'undefined') return Promise.resolve(true)
  return new Promise((resolve) => {
    const img = new Image()
    img.onload = () => resolve(true)
    img.onerror = () => resolve(false)
    img.src = url
  })
}

/** The first frame of the asset's thumbnail sheet, once the thumbnail job has made it; `waiting` until its picture
 *  has loaded. */
function useFirstTile(asset: Asset): { tile: Tile | null; waiting: boolean } {
  const thumbs = typeof asset.meta.thumbs === 'string' ? asset.meta.thumbs : null
  const [tile, setTile] = useState<Tile | null>(null)
  // The sheet whose picture is here, or could not be had (the kind badge stays): its tile stops waiting.
  const [done, setDone] = useState<string | null>(null)
  useEffect(() => {
    if (!thumbs) return
    let live = true
    void (async () => {
      try {
        const mt = await getMediaToken()
        const meta = (await (await fetch(mediaUrl(thumbs.replace(/\.[^./]+$/, '.json'), mt))).json()) as { sheets: string[]; tileWidth: number; tileHeight: number; cols: number }
        const sheet = meta.sheets[0]
        if (!live) return
        if (!sheet) return setDone(thumbs)
        const base = thumbs.includes('/') ? thumbs.slice(0, thumbs.lastIndexOf('/') + 1) : ''
        const url = mediaUrl(base + sheet, mt)
        setTile({ url, w: meta.tileWidth, h: meta.tileHeight, cols: Math.max(1, meta.cols) })
        await loadPicture(url)
        if (live) setDone(thumbs)
      } catch {
        /* no thumbnail: the kind badge stays */
        if (live) setDone(thumbs)
      }
    })()
    return () => {
      live = false
    }
  }, [thumbs])
  return { tile, waiting: !!thumbs && done !== thumbs }
}

/** A picture imported before pictures had thumbnail sheets is its own thumbnail: the original is read (once; the
 *  browser keeps it). `waiting` until it has loaded. A picture with a sheet uses its one small tile instead. */
function usePictureUrl(asset: Asset): { url: string | null; waiting: boolean } {
  const name = fileName(asset.path)
  // Its sheet is being made (just imported or generated): it waits for that, not reading the full-size file meanwhile.
  const coming = useStudio((s) => sheetComing(s.jobs, name))
  const on = asset.kind === 'image' && !asset.missing && typeof asset.meta.thumbs !== 'string' && !coming
  const [url, setUrl] = useState<string | null>(null)
  const [done, setDone] = useState(false)
  useEffect(() => {
    if (!on) return
    let live = true
    setDone(false)
    getMediaToken()
      .then(async (mt) => {
        const u = `${assetUrl(asset.id, 'original', mt)}&v=${encodeURIComponent(asset.path)}`
        // The core tells of a new picture just before its thumbnail job: a moment's wait (under the skeleton's own
        // delay) lets that job be heard before the full-size file is read.
        await new Promise((r) => setTimeout(r, SHEET_GRACE_MS))
        if (!live || sheetComing(useStudio.getState().jobs, name)) return
        setUrl(u)
        await loadPicture(u)
        if (live) setDone(true)
      })
      .catch(() => {
        /* no thumbnail: the kind badge stays */
        if (live) setDone(true)
      })
    return () => {
      live = false
    }
  }, [on, asset.id, asset.path, name])
  return { url: on ? url : null, waiting: (on && !done) || coming }
}

const SHEET_GRACE_MS = 100

const fileName = (path: string): string => path.split(/[\\/]/).pop() ?? path

/** A thumbnail job for the file named `name` is queued or running. */
function sheetComing(jobs: readonly Job[], name: string): boolean {
  return jobs.some((j) => j.kind === 'thumbs' && j.subject === name && (j.state === 'queued' || j.state === 'running'))
}

/** An asset's small thumbnail (a row's: the inspector's head, the backgrounds to choose from), or with `fill` one that
 *  fills a tile. */
export function Thumb({ asset, fill = false }: { asset: Asset; fill?: boolean }) {
  const { tile, waiting: tileWaiting } = useFirstTile(asset)
  const { url: picture, waiting: pictureWaiting } = usePictureUrl(asset)
  // Until its picture has come, the tile shows the light sweeping across (DESIGN.md §9).
  const sweep = tileWaiting || pictureWaiting ? ' sweep' : ''
  if (picture) return <span className={`media-thumb is-picture${sweep}`} aria-hidden="true" style={{ backgroundImage: `url("${picture}")` }} />
  if (!tile) return <span className={`media-thumb kind-${asset.kind}${sweep}`} aria-hidden="true" />
  // The sheet's first tile, cropped to the box.
  return <span className={`media-thumb${sweep}`} aria-hidden="true" style={{ backgroundImage: `url("${tile.url}")`, ...(fill ? tileCover(tile) : coverTile(tile)) }} />
}

export function MediaPanel() {
  const project = useStudio((s) => s.project)
  const fps = project?.fps ?? 30
  const m = useT()
  const recordable = useCanRecord()
  // One recording at a time, as File › Record….
  const recordingBusy = useStudio((s) => isBusy(s.recording?.phase))
  // Mask files belong to their clip (the VFX tab shows them), not to the media list.
  const assets = project ? Object.values(project.assets).filter((a) => a.role !== 'mask') : []
  const { text, kind } = useMediaFind()
  const found = findMedia(assets, text, kind)
  // Show recipe: the card in place of the list, until Back (or the asset goes).
  const recipeView = useStudio((s) => s.recipeView)
  const shown = recipeView ? project?.assets[recipeView] : undefined
  const record = recordable ? (
    <button type="button" className="media-record" disabled={recordingBusy} onClick={openRecord}>
      {m.media.record}
    </button>
  ) : null

  // Show recipe swaps the list for the card in place: it fades in as tab content does (DESIGN.md §9).
  if (shown)
    return (
      <div className="swap-in">
        <RecipeCardView asset={shown} />
      </div>
    )

  if (assets.length === 0)
    return (
      <div className="media-empty">
        <EmptyState
          icon="media"
          text={m.media.empty}
          action={
            <div className="media-empty-actions">
              <button type="button" className="primary" onClick={() => void startAction('import')}>
                {m.media.import}
              </button>
              {record}
            </div>
          }
        />
      </div>
    )

  return (
    <div className="swap-in">
      {/* One quiet row on top: the ways in (Import, Record) side by side, the count across from them (DESIGN.md §5). */}
      <div className="media-head">
        <button type="button" onClick={() => void startAction('import')}>
          {m.media.import}
        </button>
        {record}
        <span className="media-count">{found.length === assets.length ? m.media.count(assets.length) : m.media.countOf(found.length, assets.length)}</span>
      </div>
      <MediaFinder />
      {found.length > 0 ? (
        <MediaList assets={found} fps={fps} />
      ) : (
        <div className="media-none">
          <p className="muted">{m.media.noneFound}</p>
          <button type="button" onClick={showAllMedia}>
            {m.media.showAll}
          </button>
        </div>
      )}
    </div>
  )
}

/** How long the pointer rests on a tile before its video plays: passing over a row of them starts nothing. */
const HOVER_MS = 180
/** The video playing in its tile, silent, from its small preview copy; it shows once it has a picture. */
function HoverVideo({ asset }: { asset: Asset }) {
  const [src, setSrc] = useState<string | null>(null)
  const [ready, setReady] = useState(false)
  const el = useRef<HTMLVideoElement>(null)
  useEffect(() => {
    let live = true
    const wait = setTimeout(() => {
      getMediaToken()
        .then((mt) => live && setSrc(assetUrl(asset.id, 'proxy', mt)))
        .catch(() => undefined)
    }, HOVER_MS)
    return () => {
      live = false
      clearTimeout(wait)
    }
  }, [asset.id])
  useEffect(() => {
    // React sets `muted` as a property only; a video that is not silent may not start by itself.
    if (src && el.current) void Promise.resolve(el.current.play()).catch(() => undefined)
  }, [src])
  return src ? <video ref={el} src={src} muted loop playsInline className={ready ? 'ready' : undefined} onPlaying={() => setReady(true)} /> : null
}

function MediaList({ assets, fps }: { assets: Asset[]; fps: number }) {
  const m = useT()
  // The context menu (recipe card actions), at the pointer or, from the keyboard, at the item.
  const [menu, setMenu] = useState<{ asset: Asset; at: MenuAt } | null>(null)
  const [over, setOver] = useState<string | null>(null)
  return (
    <>
      <ul className="media-tiles">
        {assets.map((a) => (
          <li
            key={a.id}
            data-testid="media-item"
            data-asset={a.id}
            className={a.missing ? 'media-tile missing' : 'media-tile'}
            tabIndex={0}
            draggable={!a.missing}
            onPointerEnter={() => setOver(a.id)}
            onPointerLeave={() => setOver((o) => (o === a.id ? null : o))}
            onDragStart={(e) => {
              setOver(null)
              e.dataTransfer.setData(ASSET_DRAG_TYPE, a.id)
              e.dataTransfer.effectAllowed = 'copy'
            }}
            onDoubleClick={(e) => {
              if (!(e.target as Element).closest('button')) addAsset(a, { at: useStudio.getState().playhead })
            }}
            onContextMenu={(e) => {
              e.preventDefault()
              setMenu({ asset: a, at: { x: e.clientX, y: e.clientY, back: e.currentTarget } })
            }}
            onKeyDown={(e) => {
              if (e.target !== e.currentTarget || !isMenuKey(e)) return
              e.preventDefault()
              setMenu({ asset: a, at: menuAtElement(e.currentTarget) })
            }}
            title={`${a.path}\n${describeAsset(a, fps)}${a.missing ? '' : `\n${m.media.howToAdd}`}`}
          >
            <span className="media-picture">
              <Thumb asset={a} fill />
              {over === a.id && a.kind === 'video' && !a.missing && <HoverVideo asset={a} />}
              {a.kind !== 'image' && a.durationFrames > 0 && <span className="media-length">{clock(a.durationFrames, fps)}</span>}
              <button type="button" className="icon media-add" aria-label={m.media.add} title={m.media.addAtEnd} disabled={a.missing === true} onClick={() => addAsset(a)}>
                <svg viewBox="0 0 24 24" aria-hidden="true">
                  <path d="M12 5v14M5 12h14" />
                </svg>
              </button>
            </span>
            {/* A generated picture by its prompt; the tooltip has the file and the rest. */}
            <span className="media-name">{displayName(a)}</span>
            {a.missing && <span className="media-meta">{m.media.missing}</span>}
          </li>
        ))}
      </ul>
      <Leave>{menu && <AssetMenu asset={menu.asset} at={menu.at} onClose={() => setMenu(null)} />}</Leave>
    </>
  )
}

// Pure canvas drawing: takes a 2D context, the view and the tracks; no DOM, no state. Only items that intersect the
// visible window are touched (binary search per track), so a 5,000-item track costs the same as a 20-item one.
import { isKeyed, isPageEffect, itemEnd, keyFrames, type ClipItem, type Item, type Keyed, type Track } from '@ovs/project'
import { itemTimelineFrame, speedTimelineFrame } from '@ovs/project/resolve'
import { clipSpeedMap, isReverse, keyTime } from '@ovs/project/timemap'
import { RULER_H, TRACK_H, visibleRange, xOf, type View } from './hitTest'

export interface ThumbMeta {
  count: number
  cols: number
  tileWidth: number
  tileHeight: number
  everySec: number
  tilesPerSheet: number
  sheets: string[]
}
export interface AssetImages {
  /** Sprite sheets by index (undefined while still loading). */
  thumbs?: { meta: ThumbMeta; sheets: (CanvasImageSource | undefined)[] }
  /** Waveform peaks 0..1, 100 per second of source audio. */
  peaks?: number[]
  /** A picture asset's own picture (pictures have no thumbnail sheets). */
  picture?: CanvasImageSource
}
export interface DrawOptions {
  width: number
  height: number
  fps?: number
  selection?: readonly string[]
  playhead?: number
  /** Item ids locked by someone (drawn with a dashed outline). */
  locked?: ReadonlySet<string>
  /** Optional lookup of thumbnails/waveforms for a clip's asset id. */
  images?: (assetId: string) => AssetImages | undefined
  /** The theme's colors (defaults to the dark theme). */
  palette?: Palette
  /** A clip's label: its asset's file name (defaults to the asset id). */
  assetName?: (assetId: string) => string
  /** A blur item's label by its kind ("Blur", "Pixelate"); defaults to the kind. */
  blurKind?: Record<'blur' | 'pixelate', string>
  /** What a clip with a speed ramp reads after its name (defaults to "Ramp"). */
  speedRamp?: string
}

/** Room at the left of a track's name pill for its on/off switch (a DOM button over the canvas, Timeline.tsx). */
export const SWITCH_W = 22

/** What an item reads on the timeline. */
export function itemLabel(item: Item, blurKind?: Record<'blur' | 'pixelate', string>, assetName?: (assetId: string) => string): string {
  switch (item.type) {
    case 'clip':
      return clipLabel(item, assetName)
    case 'caption':
      return item.text
    case 'scene':
      return item.src
    case 'sequence':
      return item.sequence
    case 'blur':
      return blurKind?.[item.kind] ?? item.kind
  }
}

/** A clip's label: its file name, marked ◐ when it has a mask, ⧉ when it is a linked copy (VFX) and fx when an effect is on. */
export function clipLabel(item: ClipItem, assetName?: (assetId: string) => string): string {
  const name = assetName?.(item.asset) ?? item.asset
  const fx = (item.effects ?? []).some((e) => e.on)
  return `${item.mask ? '◐ ' : ''}${item.linkedTo ? '⧉ ' : ''}${fx ? 'fx ' : ''}${name}`
}

/** A clip's speed as its label shows it: the percentage (null for a ramp) and whether it plays backwards; null at a
 *  plain 100 % (no speed). */
export function speedTag(item: ClipItem): { pct: string | null; reversed: boolean } | null {
  const s = item.speed
  if (s === undefined || s === 1) return null
  return { pct: isKeyed(s) ? null : `${Math.round(Math.abs(s) * 100)}%`, reversed: isReverse(s) }
}

/** The small label after a clip's name: `50%`, `200% ◂` (◂: reversed), `ramp` for keys; null at a plain 100 %. */
export function speedLabel(item: ClipItem, ramp: string): string | null {
  const tag = speedTag(item)
  if (!tag) return null
  return `${tag.pct ?? ramp}${tag.reversed ? ' ◂' : ''}`
}

/** The source frame (fractional) a clip shows `t` frames after its start: through its time map when it has speed. */
function sourceAt(item: ClipItem): (t: number) => number {
  const map = clipSpeedMap(item)
  if (!map) return (t) => item.in + t
  return (t) => {
    try {
      return keyTime(map, t)
    } catch {
      return item.in + t // a map the schema refuses: drawn as 1x
    }
  }
}

const keyedIn = (o: object): Keyed[] => Object.values(o).filter((v): v is Keyed => typeof v === 'object' && v !== null && isKeyed(v as Keyed))

/**
 * The item's own keys (transform, colour block, volume, a clip's speed, its page effects' number settings, on or off)
 * as timeline frames: unique, sorted, only those inside the item's visible range. Keys are in the item's key time;
 * `itemTimelineFrame` is the one mapping to the timeline (speed keys are in speed frames: `speedTimelineFrame`).
 * Preset effects' channels are not the user's keys and are left out.
 */
export function itemKeyTimes(item: Item): number[] {
  const values: Keyed[] = []
  if (item.type === 'clip' || item.type === 'scene') values.push(...keyedIn(item.transform))
  if (item.type === 'clip') {
    if (isKeyed(item.volumeDb)) values.push(item.volumeDb)
    values.push(...keyedIn(item.color ?? {}))
    for (const e of item.effects ?? []) if (isPageEffect(e)) values.push(...keyedIn(e.settings))
  }
  const speedKeys = item.type === 'clip' && item.speed !== undefined && isKeyed(item.speed) ? keyFrames(item.speed) : []
  if (values.length === 0 && speedKeys.length === 0) return []
  const end = itemEnd(item)
  const out = new Set<number>()
  for (const f of speedKeys) {
    const t = speedTimelineFrame(item as ClipItem, f)
    if (t >= item.start && t < end) out.add(t)
  }
  for (const k of values) {
    for (const f of keyFrames(k)) {
      // A clip with speed never shows some key times (null).
      const t = itemTimelineFrame(item, f)
      if (t !== null && t >= item.start && t < end) out.add(t)
    }
  }
  return [...out].sort((a, b) => a - b)
}

/** The timeline's theme colors. Clips keep their own colors (and white labels and waveforms) in both themes. */
export interface Palette {
  bg: string
  rowA: string
  rowB: string
  labelBg: string
  label: string
  labelMuted: string
  ruler: string
  rulerTick: string
  rulerText: string
  playhead: string
  selection: string
  locked: string
  /** Each kind of item's own colour, muted so the picture, not the timeline, is the most saturated thing on screen. */
  clip: string
  scene: string
  caption: string
  sequence: string
  blur: string
  /** A key diamond on the selected item: the accent, as in the Properties section. */
  key: string
}
export const DARK_PALETTE: Palette = {
  bg: '#161617',
  rowA: '#1f1f20',
  rowB: '#1b1b1c',
  labelBg: 'rgba(17, 17, 18, 0.82)',
  label: '#c9c9c4',
  labelMuted: '#7c7c78',
  ruler: '#252526',
  rulerTick: '#4a4a4e',
  rulerText: '#a4a4a0',
  playhead: '#e5484d', // cue red: time
  selection: '#ececea', // your selection
  locked: '#f0a23b', // tally amber: held by the agent
  clip: '#4c6e9e',
  scene: '#6f5fa8',
  caption: '#3f8770',
  sequence: '#9a7444',
  blur: '#5f6b78',
  key: '#35e0a1', // emerald: a key
}
/** Which CSS token (styles.css) each palette color reads. */
const TOKENS: Record<keyof Palette, string> = {
  bg: '--tl-bg',
  rowA: '--tl-row-a',
  rowB: '--tl-row-b',
  labelBg: '--tl-label-bg',
  label: '--ink-2',
  labelMuted: '--ink-3',
  ruler: '--tl-ruler',
  rulerTick: '--g4',
  rulerText: '--ink-2',
  playhead: '--cue',
  selection: '--ink',
  locked: '--tally',
  clip: '--tl-clip',
  scene: '--tl-scene',
  caption: '--tl-caption',
  sequence: '--tl-sequence',
  blur: '--tl-blur',
  key: '--brand',
}
/** The palette from the page's tokens (`get` = a computed-style lookup); a missing token keeps the dark default. */
export function paletteFrom(get: (token: string) => string): Palette {
  const p = { ...DARK_PALETTE }
  for (const k of Object.keys(TOKENS) as (keyof Palette)[]) {
    const v = get(TOKENS[k]).trim()
    if (v) p[k] = v
  }
  return p
}

const PEAKS_PER_SEC = 100

/** Largest "nice" tick spacing (in frames) that is at least 80 px wide. */
function tickFrames(view: View, fps: number): number {
  const min = 80 * view.framesPerPx
  for (const s of [1, 2, 5, 10, 15, 30, 60, 150, 300, 900, 1800, 5400, 9000, 18000, 54000, 108000, 216000, 324000, 648000]) {
    if (s * (fps / 30) >= min) return Math.round(s * (fps / 30))
  }
  return Math.round(min)
}
const stamp = (frames: number, fps: number, fine: boolean): string => {
  const s = Math.floor(frames / fps)
  const f = frames - s * fps
  const m = Math.floor(s / 60)
  const h = Math.floor(m / 60)
  const pad = (n: number) => String(n).padStart(2, '0')
  return `${h ? `${h}:` : ''}${pad(m % 60)}:${pad(s % 60)}${fine ? `.${pad(f)}` : ''}`
}

const TEXT_FONT = "11px 'Segoe UI Variable Text', 'Segoe UI', 'Malgun Gothic', 'Apple SD Gothic Neo', system-ui, sans-serif"

export function draw(ctx: CanvasRenderingContext2D, view: View, tracks: readonly Track[], opts: DrawOptions): void {
  const { width, height } = opts
  const fps = opts.fps ?? 30
  const from = view.startFrame
  const to = view.startFrame + width * view.framesPerPx
  const selected = new Set(opts.selection ?? [])
  const pal = opts.palette ?? DARK_PALETTE

  // Glass (DESIGN.md §1): the canvas is cleared, so the timeline panel's glass shows through the see-through rows.
  ctx.clearRect(0, 0, width, height)
  ctx.fillStyle = pal.bg
  ctx.fillRect(0, 0, width, height)

  // Rows, items and track names stay under the ruler: it is see-through glass, so drawing it last does not hide what a
  // scrolled row would put under it.
  ctx.save()
  ctx.beginPath()
  ctx.rect(0, RULER_H, width, Math.max(0, height - RULER_H))
  ctx.clip()

  // Track rows (clipped to the canvas).
  for (let i = 0; i < tracks.length; i++) {
    const top = RULER_H + i * TRACK_H - view.scrollY
    if (top + TRACK_H < RULER_H || top > height) continue
    ctx.fillStyle = i % 2 ? pal.rowB : pal.rowA
    ctx.fillRect(0, top, width, TRACK_H - 1)
  }

  // Items.
  ctx.textBaseline = 'top'
  ctx.font = TEXT_FONT
  for (let i = 0; i < tracks.length; i++) {
    const track = tracks[i]!
    const top = RULER_H + i * TRACK_H - view.scrollY
    if (top + TRACK_H < RULER_H || top > height) continue
    const [lo, hi] = visibleRange(track.items, from, to)
    // A track that is off (hidden or muted) draws its items faded: they are left out of the preview and the render.
    if (track.muted) ctx.globalAlpha = 0.38
    for (let k = lo; k < hi; k++) drawItem(ctx, view, track.items[k]!, top + 2, TRACK_H - 5, selected, opts, fps)
    ctx.globalAlpha = 1
  }

  // Track names, pinned to the left edge over the items, after the room for the track's switch.
  for (let i = 0; i < tracks.length; i++) {
    const track = tracks[i]!
    const top = RULER_H + i * TRACK_H - view.scrollY
    if (top + TRACK_H < RULER_H || top > height) continue
    const name = track.name
    const w = Math.min(120, ctx.measureText(name).width + 10) + SWITCH_W
    ctx.fillStyle = pal.labelBg
    rounded(ctx, 3, top + TRACK_H - 19, w, 16, 8)
    ctx.fill()
    ctx.fillStyle = track.muted ? pal.labelMuted : pal.label
    ctx.fillText(name, 8 + SWITCH_W, top + TRACK_H - 17, w - 8 - SWITCH_W)
  }

  // The selected items' key diamonds, over the track names, so a key at a clip's start is never hidden under one.
  for (let i = 0; i < tracks.length; i++) {
    const top = RULER_H + i * TRACK_H - view.scrollY
    if (top + TRACK_H < RULER_H || top > height) continue
    const [lo, hi] = visibleRange(tracks[i]!.items, from, to)
    for (let k = lo; k < hi; k++) {
      const item = tracks[i]!.items[k]!
      if (selected.has(item.id)) drawKeys(ctx, view, item, top + 2 + TRACK_H - 5, pal.key)
    }
  }

  ctx.restore()

  // Ruler (drawn after items so scrolled rows never cover it). The restore above let go of the text state too.
  ctx.textBaseline = 'top'
  ctx.font = TEXT_FONT
  ctx.fillStyle = pal.ruler
  ctx.fillRect(0, 0, width, RULER_H)
  const step = tickFrames(view, fps)
  const fine = step < fps
  ctx.strokeStyle = pal.rulerTick
  ctx.fillStyle = pal.rulerText
  ctx.beginPath()
  for (let f = Math.ceil(from / step) * step; f < to; f += step) {
    const x = Math.round(xOf(view, f)) + 0.5
    ctx.moveTo(x, RULER_H - 6)
    ctx.lineTo(x, RULER_H)
    ctx.fillText(stamp(f, fps, fine), x + 3, 4)
  }
  ctx.stroke()

  if (opts.playhead !== undefined) {
    const x = Math.round(xOf(view, opts.playhead))
    if (x >= 0 && x <= width) {
      ctx.fillStyle = pal.playhead
      ctx.fillRect(x, 0, 1, height)
      // Its head: a small rounded tab on the ruler, to grab and to see from afar.
      ctx.fillStyle = pal.playhead
      rounded(ctx, x - 5, 2, 11, RULER_H - 6, 4)
      ctx.fill()
    }
  }
}

function drawItem(ctx: CanvasRenderingContext2D, view: View, item: Item, y: number, h: number, selected: Set<string>, opts: DrawOptions, fps: number): void {
  const pal = opts.palette ?? DARK_PALETTE
  const l = xOf(view, item.start)
  const r = xOf(view, itemEnd(item))
  const w = Math.max(1, r - l)
  const radius = Math.min(8, w / 2, h / 2)
  ctx.fillStyle = pal[item.type]
  rounded(ctx, l, y, w, h, radius)
  ctx.fill()

  const imgs = item.type === 'clip' ? opts.images?.(item.asset) : undefined
  if (imgs && w > 4) {
    ctx.save()
    rounded(ctx, l, y, w, h, radius)
    ctx.clip()
    const src = item.type === 'clip' ? sourceAt(item) : (t: number) => t
    if (item.type === 'clip' && imgs.thumbs) drawThumbs(ctx, view, src, fps, l, w, y, h, imgs.thumbs)
    if (item.type === 'clip' && imgs.picture) drawPicture(ctx, l, w, y, h, imgs.picture)
    if (item.type === 'clip' && imgs.peaks) drawWave(ctx, view, src, fps, l, w, y, h, imgs.peaks)
    ctx.restore()
  }

  // Glass on the clip: light from above and a thin bright rim (the clip's own colour and pictures stay as they are).
  const shine = ctx.createLinearGradient?.(0, y, 0, y + h)
  if (shine) {
    shine.addColorStop(0, 'rgba(255,255,255,0.22)')
    shine.addColorStop(0.45, 'rgba(255,255,255,0)')
    ctx.fillStyle = shine
    rounded(ctx, l, y, w, h, radius)
    ctx.fill()
  }
  ctx.strokeStyle = 'rgba(255,255,255,0.28)'
  rounded(ctx, l + 0.5, y + 0.5, w - 1, h - 1, radius)
  ctx.stroke()

  if (w > 30) {
    const x = Math.max(l, 0) + 4
    const room = Math.max(0, w - 8)
    const name = itemLabel(item, opts.blurKind, opts.assetName)
    const speed = item.type === 'clip' ? speedLabel(item, opts.speedRamp ?? 'Ramp') : null
    ctx.fillStyle = '#fff'
    if (!speed) ctx.fillText(name, x, y + 3, room)
    else {
      // The speed after the name, a little quieter; a long name gives way to it.
      const gap = 6
      const sw = ctx.measureText(speed).width
      const nameRoom = Math.max(0, room - sw - gap)
      const nw = Math.min(ctx.measureText(name).width, nameRoom)
      ctx.fillText(name, x, y + 3, nameRoom)
      ctx.fillStyle = 'rgba(255,255,255,0.72)'
      ctx.fillText(speed, x + nw + gap, y + 3, Math.max(0, room - nw - gap))
    }
  }
  if (selected.has(item.id)) {
    ctx.strokeStyle = pal.selection
    ctx.lineWidth = 2
    rounded(ctx, l + 1, y + 1, w - 2, h - 2, radius)
    ctx.stroke()
    ctx.lineWidth = 1
  } else if (opts.locked?.has(item.id)) {
    ctx.strokeStyle = pal.locked
    ctx.setLineDash?.([4, 3])
    ctx.strokeRect(l + 0.5, y + 0.5, w - 1, h - 1)
    ctx.setLineDash?.([])
  }
}

/** Small diamonds along the bottom edge of the selected item, at its keys (only this item's are worked out). */
function drawKeys(ctx: CanvasRenderingContext2D, view: View, item: Item, bottom: number, color: string): void {
  const times = itemKeyTimes(item)
  if (times.length === 0) return
  const r = 4
  const cy = bottom - r - 1
  // A key on the first or last frame keeps its whole diamond inside the clip: at a clip's edge (the timeline's start
  // above all) half of it would be cut off.
  const lo = Math.ceil(xOf(view, item.start)) + r + 1
  const hi = Math.floor(xOf(view, itemEnd(item))) - r - 1
  ctx.fillStyle = color
  ctx.strokeStyle = 'rgba(0,0,0,0.6)'
  ctx.lineWidth = 1
  for (const t of times) {
    const at = Math.round(xOf(view, t))
    const x = hi >= lo ? Math.min(hi, Math.max(lo, at)) : at
    ctx.beginPath()
    ctx.moveTo(x, cy - r)
    ctx.lineTo(x + r, cy)
    ctx.lineTo(x, cy + r)
    ctx.lineTo(x - r, cy)
    ctx.closePath()
    ctx.fill()
    ctx.stroke()
  }
}

function drawThumbs(ctx: CanvasRenderingContext2D, view: View, src: (t: number) => number, fps: number, l: number, w: number, y: number, h: number, t: NonNullable<AssetImages['thumbs']>): void {
  const { meta, sheets } = t
  const dw = Math.max(1, (meta.tileWidth * h) / meta.tileHeight)
  const x0 = Math.max(l, 0)
  const x1 = Math.min(l + w, x0 + 4000)
  for (let x = x0 - ((x0 - l) % dw); x < x1; x += dw) {
    const sec = src((x - l) * view.framesPerPx) / fps
    const tile = Math.min(meta.count - 1, Math.max(0, Math.floor(sec / meta.everySec)))
    const sheet = sheets[Math.floor(tile / meta.tilesPerSheet)]
    if (!sheet) continue
    const im = sheet as Partial<HTMLImageElement>
    if ('naturalWidth' in im && (!im.complete || im.naturalWidth === 0)) continue // loading or broken: skip, never throw
    const within = tile % meta.tilesPerSheet
    try {
      ctx.drawImage(sheet, (within % meta.cols) * meta.tileWidth, Math.floor(within / meta.cols) * meta.tileHeight, meta.tileWidth, meta.tileHeight, x, y, dw, h)
    } catch {
      /* undecodable image: skip this tile */
    }
  }
}

/**
 * A picture clip's picture, decoded once at `height` px (the track's height on this screen), so a 4K still is not
 * scaled down again and again on every redraw while playing. Where the browser cannot (or fails), the picture itself.
 */
export async function smallPicture(img: HTMLImageElement, height: number): Promise<CanvasImageSource> {
  if (typeof createImageBitmap !== 'function') return img
  try {
    return await createImageBitmap(img, { resizeHeight: Math.max(1, Math.round(height)), resizeQuality: 'medium' })
  } catch {
    return img
  }
}

/** A picture clip: its picture at the track's height, repeated along the clip (as a video's frames are). */
function drawPicture(ctx: CanvasRenderingContext2D, l: number, w: number, y: number, h: number, picture: CanvasImageSource): void {
  const im = picture as Partial<HTMLImageElement>
  if ('naturalWidth' in im && (!im.complete || !im.naturalWidth || !im.naturalHeight)) return // loading or broken
  // An image element by its natural size; one made small (ImageBitmap) by its own.
  const pw = im.naturalWidth ?? (picture as { width?: number }).width ?? 16
  const ph = im.naturalHeight ?? (picture as { height?: number }).height ?? 9
  const dw = Math.max(1, (pw * h) / ph)
  const x0 = Math.max(l, 0)
  const x1 = Math.min(l + w, x0 + 4000)
  for (let x = x0 - ((x0 - l) % dw); x < x1; x += dw) {
    try {
      ctx.drawImage(picture, x, y, dw, h)
    } catch {
      return /* undecodable image */
    }
  }
}

function drawWave(ctx: CanvasRenderingContext2D, view: View, src: (t: number) => number, fps: number, l: number, w: number, y: number, h: number, peaks: number[]): void {
  const mid = y + h - h / 4
  const amp = h / 4
  const x0 = Math.max(Math.floor(l), 0)
  const x1 = Math.min(Math.ceil(l + w), x0 + 4000)
  ctx.strokeStyle = 'rgba(255,255,255,0.75)'
  ctx.beginPath()
  for (let x = x0; x < x1; x++) {
    // The source this pixel covers (a reversed clip's runs backwards).
    const s0 = src((x - l) * view.framesPerPx) / fps
    const s1 = src((x + 1 - l) * view.framesPerPx) / fps
    const a = Math.min(s0, s1)
    const b = Math.max(s0, s1)
    const i0 = Math.max(0, Math.floor(a * PEAKS_PER_SEC))
    const i1 = Math.min(peaks.length, Math.max(i0 + 1, Math.ceil(b * PEAKS_PER_SEC)))
    let m = 0
    for (let i = i0; i < i1; i++) m = Math.max(m, peaks[i]!)
    ctx.moveTo(x + 0.5, mid - m * amp)
    ctx.lineTo(x + 0.5, mid + m * amp)
  }
  ctx.stroke()
}

/** A rounded rectangle as the current path (a plain one where the canvas has no roundRect). */
function rounded(ctx: CanvasRenderingContext2D, x: number, y: number, w: number, h: number, r: number): void {
  ctx.beginPath()
  if (typeof ctx.roundRect === 'function') ctx.roundRect(x, y, w, h, Math.max(0, r))
  else ctx.rect(x, y, w, h)
}

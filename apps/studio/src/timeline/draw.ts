// Pure canvas drawing: takes a 2D context, the view, the tracks and their rows; no DOM, no state. Only the rows in sight
// and the items that intersect the window are touched (binary search per track), so a 5,000-item track costs the same as
// a 20-item one. Every edge lands on a whole pixel of the screen, so lines stay sharp on a scaled display. The playhead
// is not drawn here (Playhead.tsx): it moves on every frame of playback, the rest does not.
import { isKeyed, isPageEffect, itemEnd, keyFrames, type ClipItem, type Item, type Keyed, type Track } from '@ovs/project'
import { itemTimelineFrame, speedTimelineFrame } from '@ovs/project/resolve'
import { duckDb, type DuckPoints } from '@ovs/project/sound'
import { clipSpeedMap, isReverse, keyTime } from '@ovs/project/timemap'
import { foldedOrder, RULER_H, rowY, visibleRange, xOf, type View } from './hitTest'
import type { DragMode, Ghost } from './dragPlan'
import { rowOfTrack, soundOff, visibleRows, type Row } from './rows'
import { fitText, textWidth } from './text'
import type { Covered } from './marks'
import { rulerLabel } from './time'
import { loudest } from './wave'
import { drawCuts, type CutsShown } from './drawCuts'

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
  /** Screen pixels per CSS pixel. */
  dpr?: number
  /** Item ids locked by someone (drawn with a dashed outline). */
  locked?: ReadonlySet<string>
  /** Optional lookup of thumbnails/waveforms for a clip's asset id. */
  images?: (assetId: string) => AssetImages | undefined
  /** The theme's colors (defaults to the dark theme). */
  palette?: Palette
  /** A clip's label: its asset's file name (defaults to the asset id). */
  assetName?: (assetId: string) => string
  sequenceName?: (id: string) => string
  /** A blur item's label by its kind ("Blur", "Pixelate"); defaults to the kind. */
  blurKind?: ItemKinds
  /** What a clip with a speed ramp reads after its name (defaults to "Ramp"). */
  speedRamp?: string
  /** The frames each linked clip is away from its partner, those in step left out. */
  drift?: ReadonlyMap<string, number>
  /** The timeline frames of a clip's marked beats. */
  beats?(clip: ClipItem): readonly number[]
  /** Where the ducked tracks of the sequence step back under speech, by track. */
  ducking?: Readonly<Record<string, DuckPoints>>
  /** The drag going on: what it does to the clips is drawn as if it were done. */
  drag?: DragShown
  /** What lies over the ruler, from where to where (canvas pixels): a time it would cut into is left out. */
  covered?: Covered
  /** Keys being dragged along their clip: where its diamonds would be, and how far, in words beside the pointer. */
  keys?: { item: string; times: readonly number[]; tag: { text: string; x: number; y: number } }
  /** The box the user selects with, in canvas pixels. */
  box?: { x0: number; y0: number; x1: number; y1: number }
  /** Transitions and fades (drawCuts.ts). */
  cuts?: CutsShown
  /** Where the blade would cut: on one track, or on all of them (null). */
  blade?: { frame: number; track: number | null }
}
/** What a drag looks like (dragPlan.ts works it out). */
export interface DragShown {
  mode: DragMode
  ghosts: readonly Ghost[]
  /** Slipped clips, as they would be. */
  shown?: ReadonlyMap<string, Item>
  /** The frame an edge caught at: a line through every track. */
  caught: number | null
  /** The source has no more frames at this edge of these clips. */
  limit?: { edge: 'start' | 'end'; ids: readonly string[] }
  /** How far, in words, beside the pointer (canvas pixels). */
  tag: { text: string; x: number; y: number }
  /** What the place of a track that would be made reads. */
  newTrack: string
  /** The clip that would get what is dragged (an effect). */
  onto?: string
}

/** The strip that holds a clip's name, above its pictures or its waveform. */
export const STRIP_H = 17
/** Rows this tall or less are one strip: a name, no pictures. */
export const STRIP_ONLY_H = 30
/** Rows this tall or more show the sound of a video clip under its pictures. */
export const SOUND_STRIP_H = 60
/** Clips narrower than this are their colour alone: no name, no pictures. */
export const DETAIL_W = 40
/** Tracks that are off, and sound another track's solo silences. */
const OFF_ALPHA = 0.38
/** A clip being moved, at the place it leaves. */
const LEFT_ALPHA = 0.3
/** The band shown for a track that a drop would make. */
const FRESH_H = 36
const CORNER = 4

/** A scene as people know it: its file's name, without the folder and the ending. */
const sceneName = (src: string): string => {
  const parts = src.split('/').filter(Boolean)
  const file = parts.at(-1) ?? src
  return (/^index\.\w+$/.test(file) && parts.length > 1 ? parts.at(-2)! : file.replace(/\.\w+$/, '')) || src
}

/** The words of a title are what people know it by: the first of the fields a title's page keeps them in. */
const WORDS = ['title', 'text', 'quote', 'name', 'where', 'label'] as const
export function sceneLabel(item: { src: string; props: Record<string, unknown> }): string {
  for (const k of WORDS) {
    const said = item.props[k]
    if (typeof said === 'string' && said.trim()) return said.replace(/\s+/g, ' ').trim()
  }
  return sceneName(item.src)
}

/** What the items without a name of their own are called. */
export type ItemKinds = Record<'blur' | 'pixelate' | 'adjustment', string>
/** What an item reads on the timeline. */
export function itemLabel(item: Item, blurKind?: ItemKinds, assetName?: (assetId: string) => string, sequenceName?: (id: string) => string): string {
  switch (item.type) {
    case 'clip':
      return clipLabel(item, assetName)
    case 'caption':
      return item.text.replace(/\s+/g, ' ').trim()
    case 'scene':
      return sceneLabel(item)
    case 'sequence':
      return sequenceName?.(item.sequence) ?? item.sequence
    case 'adjustment':
      return blurKind?.adjustment ?? item.type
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

const keyedIn = (o: object): Keyed[] => Object.values(o).filter((v): v is Keyed => typeof v === 'object' && v !== null && !Array.isArray(v) && isKeyed(v as Keyed))

/**
 * The item's own keys (transform, colour block, volume, a clip's speed, its page effects' number settings, on or off)
 * as timeline frames: unique, sorted, only those inside the item's visible range. Keys are in the item's key time;
 * `itemTimelineFrame` is the one mapping to the timeline (speed keys are in speed frames: `speedTimelineFrame`).
 * Preset effects' channels are not the user's keys and are left out.
 */
export function itemKeyTimes(item: Item): number[] {
  const values: Keyed[] = []
  if (item.type === 'clip' || item.type === 'scene') values.push(...keyedIn(item.transform))
  if (item.type === 'clip' || item.type === 'scene' || item.type === 'adjustment') for (const { points: _, ...s } of item.shapes ?? []) values.push(...keyedIn(s))
  if (item.type === 'adjustment') values.push(...keyedIn(item.color ?? {}))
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

/** The timeline's theme colors. Each kind of item has a strip (its name, in `ink`) and a darker body under it. */
/** What the canvas takes from the page: its colours, and the fonts of its words and of its times. */
export interface Palette {
  words: string
  times: string
  /** Below and between the rows. */
  bg: string
  lane: string
  laneGroup: string
  line: string
  ruler: string
  rulerTick: string
  rulerText: string
  playhead: string
  selection: string
  /** A thin line around the selection's own, so it shows on any clip and any ground. */
  selectionEdge: string
  locked: string
  /** The lines over a track that is locked. */
  hatch: string
  /** Names on the strips; `inkDark` on a track colour too bright for them. */
  ink: string
  inkDark: string
  clip: string
  clipBody: string
  clipWave: string
  sound: string
  soundBody: string
  soundWave: string
  scene: string
  sceneBody: string
  caption: string
  captionBody: string
  sequence: string
  sequenceBody: string
  blur: string
  blurBody: string
  adjustment: string
  adjustmentBody: string
  /** The waveform of a clip on a track with a colour of its own. */
  ownWave: string
  /** A key diamond on the selected item: the accent, as in the Properties section. */
  key: string
  keyEdge: string
  /** A transition's box and a fade's dark corner, the lines and words on them, and a fade's handle. */
  cutGround: string
  cutLine: string
  cutInk: string
  cutHandle: string
}
export const DARK_PALETTE: Palette = {
  words: 'system-ui, sans-serif',
  times: "'Cascadia Mono', monospace",
  bg: '#111213',
  lane: '#141516',
  laneGroup: '#1a1c1e',
  line: '#212427',
  ruler: '#1c1e20',
  rulerTick: '#4a4e52',
  rulerText: '#a4a9aa',
  playhead: '#ef5358', // cue red: time
  selection: '#ffffff', // your selection
  selectionEdge: 'rgba(0, 0, 0, 0.55)',
  locked: '#f0a23b', // tally amber: held by the agent
  hatch: 'rgba(255, 255, 255, 0.09)',
  ink: '#f4f6f5',
  inkDark: '#101112',
  clip: '#3f6190',
  clipBody: '#2c425e',
  clipWave: '#8fb4e0',
  sound: '#246557',
  soundBody: '#1a4a40',
  soundWave: '#74c9ae',
  scene: '#6a5ba6',
  sceneBody: '#463b70',
  caption: '#75632f',
  captionBody: '#4e4220',
  sequence: '#80552f',
  sequenceBody: '#593b20',
  blur: '#566270',
  blurBody: '#3b444e',
  adjustment: '#8a4a6d',
  adjustmentBody: '#5a3148',
  ownWave: '#dfe5e3',
  key: '#35e0a1', // emerald: a key
  keyEdge: 'rgba(0, 0, 0, 0.6)',
  cutGround: 'rgba(0, 0, 0, 0.6)',
  cutLine: '#dfe5e3',
  cutInk: '#ffffff',
  cutHandle: '#ffffff',
}
/** Which CSS token (styles.css) each part of the palette reads. The fonts follow the language there: a Chinese or Japanese
 * name takes the letters of its own system font. */
const TOKENS: Record<keyof Palette, string> = {
  words: '--ui',
  times: '--tc',
  bg: '--tl-ground',
  lane: '--tl-lane',
  laneGroup: '--tl-lane-group',
  line: '--tl-line',
  ruler: '--tl-ruler',
  rulerTick: '--tl-tick',
  rulerText: '--tl-ruler-ink',
  playhead: '--tl-playhead',
  selection: '--tl-selection',
  selectionEdge: '--tl-selection-edge',
  locked: '--tally',
  hatch: '--tl-hatch',
  ink: '--tl-ink',
  inkDark: '--tl-ink-dark',
  clip: '--tl-clip',
  clipBody: '--tl-clip-body',
  clipWave: '--tl-clip-wave',
  sound: '--tl-sound',
  soundBody: '--tl-sound-body',
  soundWave: '--tl-sound-wave',
  scene: '--tl-scene',
  sceneBody: '--tl-scene-body',
  caption: '--tl-caption',
  captionBody: '--tl-caption-body',
  sequence: '--tl-sequence',
  sequenceBody: '--tl-sequence-body',
  blur: '--tl-blur',
  blurBody: '--tl-blur-body',
  adjustment: '--tl-adjust',
  adjustmentBody: '--tl-adjust-body',
  ownWave: '--tl-own-wave',
  key: '--brand',
  keyEdge: '--tl-key-edge',
  cutGround: '--tl-cut-ground',
  cutLine: '--tl-cut-line',
  cutInk: '--tl-cut-ink',
  cutHandle: '--tl-cut-handle',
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

/** Whether light words read on `#rrggbb` at 4.5:1 (else dark ones are used). */
export function lightInkOn(hex: string): boolean {
  const n = parseInt(hex.slice(1), 16)
  const lin = (c: number) => (c / 255 <= 0.03928 ? c / 255 / 12.92 : ((c / 255 + 0.055) / 1.055) ** 2.4)
  const l = 0.2126 * lin((n >> 16) & 255) + 0.7152 * lin((n >> 8) & 255) + 0.0722 * lin(n & 255)
  return 1.05 / (l + 0.05) >= 4.5
}

/** What one clip is painted with. `bodyAlpha` below 1: the body is the strip's colour, thinned over the lane. */
interface Paint {
  strip: string
  body: string
  bodyAlpha: number
  wave: string
  ink: string
}
function paintOf(item: Item, track: Track, pal: Palette): Paint {
  if (track.color) return { strip: track.color, body: track.color, bodyAlpha: 0.5, wave: pal.ownWave, ink: lightInkOn(track.color) ? pal.ink : pal.inkDark }
  if (item.type === 'clip' && track.kind === 'audio') return { strip: pal.sound, body: pal.soundBody, bodyAlpha: 1, wave: pal.soundWave, ink: pal.ink }
  return { strip: pal[item.type], body: pal[`${item.type}Body`], bodyAlpha: 1, wave: pal.clipWave, ink: pal.ink }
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
/** How many parts a tick's spacing is divided into by the small ticks, keeping them on whole frames. */
function minorParts(step: number, view: View): number {
  for (const n of [10, 5, 2]) if (step % n === 0 && step / n / view.framesPerPx >= 7) return n
  return 1
}

const wordFont = (pal: Palette) => `11px ${pal.words}`
const timeFont = (pal: Palette) => `11px ${pal.times}`

/** What every part of one frame needs: the view, the options, and whole screen pixels. */
interface Frame {
  ctx: CanvasRenderingContext2D
  view: View
  tracks: readonly Track[]
  opts: DrawOptions
  pal: Palette
  fps: number
  selected: ReadonlySet<string>
  /** Clips the drag puts somewhere else, by id. */
  moved: ReadonlyMap<string, Ghost>
  /** One line's width: a whole number of screen pixels, about one CSS pixel. */
  hair: number
  /** The nearest whole screen pixel, in CSS pixels. */
  snap(v: number): number
}

export function draw(ctx: CanvasRenderingContext2D, view: View, tracks: readonly Track[], rows: readonly Row[], opts: DrawOptions): void {
  const { width, height } = opts
  const dpr = opts.dpr ?? 1
  const pal = opts.palette ?? DARK_PALETTE
  const f: Frame = {
    ctx,
    view,
    tracks,
    opts,
    pal,
    fps: opts.fps ?? 30,
    selected: new Set(opts.selection ?? []),
    moved: new Map((opts.drag?.ghosts ?? []).map((g) => [g.item.id, g])),
    hair: Math.max(1, Math.round(dpr)) / dpr,
    snap: (v) => Math.round(v * dpr) / dpr,
  }
  ctx.fillStyle = pal.bg
  ctx.fillRect(0, 0, width, height)

  // Rows scrolled up stay under the ruler, never through it.
  ctx.save()
  ctx.beginPath()
  ctx.rect(0, RULER_H, width, Math.max(0, height - RULER_H))
  ctx.clip()
  ctx.textBaseline = 'middle'
  ctx.font = wordFont(pal)
  for (const row of visibleRows(rows, view.scrollY, view.scrollY + Math.max(0, height - RULER_H))) drawRow(f, row)
  if (opts.drag) drawDrag(f, rows, opts.drag)
  if (opts.keys) drawTag(f, opts.keys.tag)
  if (opts.blade) drawBlade(f, rows, opts.blade)
  if (opts.box) drawBox(f, opts.box)
  ctx.restore()

  drawRuler(f)
}

/** A row's edges on whole screen pixels, and the box its items are drawn in. */
function lane(f: Frame, row: { top: number; height: number }) {
  const top = f.snap(rowY(f.view, row as Row))
  const bottom = f.snap(rowY(f.view, row as Row) + row.height)
  const y = top + f.hair
  return { top, bottom, y, h: bottom - f.hair - f.hair - y, strip: row.height <= STRIP_ONLY_H }
}

function drawRow(f: Frame, row: Row): void {
  if (row.kind === 'divider') return
  const { ctx, pal, opts, tracks, hair } = f
  const { top, bottom, y, h, strip } = lane(f, row)
  ctx.fillStyle = row.kind === 'group' ? pal.laneGroup : pal.lane
  ctx.fillRect(0, top, opts.width, bottom - top)
  ctx.fillStyle = pal.line
  ctx.fillRect(0, bottom - hair, opts.width, hair)
  // An open group's row is only its header: its tracks follow it.
  if (row.kind === 'group' && row.open) return
  for (const i of row.kind === 'group' ? foldedOrder(tracks, row.tracks) : [row.track]) {
    const track = tracks[i]!
    const [lo, hi] = visibleRange(track.items, f.view.startFrame, f.view.startFrame + opts.width * f.view.framesPerPx)
    // A track that is off (hidden, muted, or silenced by a solo) draws its items faded.
    const silenced = soundOff(tracks, track)
    ctx.globalAlpha = track.muted || (silenced && track.kind === 'audio') ? OFF_ALPHA : 1
    const alpha = ctx.globalAlpha
    for (let k = lo; k < hi; k++) {
      const item = track.items[k]!
      const ghost = f.moved.get(item.id)
      // What moves is drawn where it would land (drawDrag); a clip that is held also leaves a trace where it was.
      if (ghost && !(ghost.held && opts.drag?.mode === 'move')) continue
      // A sound clip that is off by itself (an older take of a voice) is faded as one on a muted track.
      const off = track.kind === 'audio' && item.type === 'clip' && item.audio === false
      if (ghost || off) ctx.globalAlpha = (off ? Math.min(alpha, OFF_ALPHA) : alpha) * (ghost ? LEFT_ALPHA : 1)
      drawItem(f, opts.drag?.shown?.get(item.id) ?? item, track, y, h, strip, row.height, silenced)
      ctx.globalAlpha = alpha
    }
    if (row.kind === 'track' && track.kind !== 'caption') drawCuts({ ...f, width: opts.width, ...(opts.drag?.shown ? { shown: opts.drag.shown } : {}), opts: opts.cuts ?? {} }, track, tracks, { y, h }, strip, STRIP_H)
    ctx.globalAlpha = 1
    if (track.locked && row.kind === 'track') drawHatch(f, top, bottom - hair)
  }
  // The selected items' key diamonds, over everything else on the row.
  for (const i of row.kind === 'group' ? row.tracks : [row.track]) {
    const items = tracks[i]!.items
    const [lo, hi] = visibleRange(items, f.view.startFrame, f.view.startFrame + opts.width * f.view.framesPerPx)
    for (let k = lo; k < hi; k++) if (f.selected.has(items[k]!.id) && !f.moved.has(items[k]!.id)) drawKeys(ctx, f.view, items[k]!, y + h, pal, opts.keys?.item === items[k]!.id ? opts.keys.times : undefined)
  }
}

/** The clips a drag moves, where a drop would put them; the line where an edge caught; how far it goes. */
function drawDrag(f: Frame, rows: readonly Row[], drag: DragShown): void {
  const { ctx, view, pal, opts, tracks, hair } = f
  const from = view.startFrame
  const to = from + opts.width * view.framesPerPx
  const index = new Map(tracks.map((t, i) => [t.id, i]))
  const fresh = [...new Set(drag.ghosts.flatMap((g) => (g.fresh ? [g.track] : [])))]
  for (const id of fresh) {
    const kind = drag.ghosts.find((g) => g.track === id)!.fresh!
    const { y, h } = freshBand(f, rows, kind, fresh.indexOf(id))
    ctx.fillStyle = pal.laneGroup
    ctx.fillRect(0, y, opts.width, h)
    ctx.strokeStyle = pal.rulerTick
    ctx.lineWidth = hair
    ctx.setLineDash?.([4, 3])
    ctx.strokeRect(-1, y + hair / 2, opts.width + 2, h - hair)
    ctx.setLineDash?.([])
    ctx.fillStyle = pal.rulerText
    ctx.fillText(drag.newTrack, 8, y + h / 2)
  }
  // The clips that are held go over the ones that only make room.
  for (const held of [false, true])
    for (const g of drag.ghosts) {
      if (g.held !== held || g.end <= from || g.start >= to || g.end === g.start) continue
      const i = index.get(g.track)
      const row = i === undefined ? null : rowOfTrack(rows, i)
      const track = i === undefined ? ({ id: g.track, kind: g.fresh ?? 'video', name: '', muted: false, items: [] } as Track) : tracks[i]!
      const box = row ? lane(f, row) : g.fresh ? { ...freshBand(f, rows, g.fresh, fresh.indexOf(g.track)), strip: false } : null
      if (!box) continue
      drawItem(f, g.item, track, box.y, box.h, box.strip, row?.height ?? FRESH_H, false, g)
      if (g.open) drawOpenEnd(f, box, xOf(view, g.start), xOf(view, g.end), g.fresh ? pal.laneGroup : pal.lane)
    }
  if (drag.onto !== undefined) {
    const i = tracks.findIndex((t) => t.items.some((x) => x.id === drag.onto))
    const row = i < 0 ? null : rowOfTrack(rows, i)
    const item = tracks[i]?.items.find((x) => x.id === drag.onto)
    if (row && item) {
      const { y, h } = lane(f, row)
      const [x0, x1] = [f.snap(xOf(view, item.start)), f.snap(xOf(view, itemEnd(item)))]
      ctx.strokeStyle = pal.key
      ctx.lineWidth = 2
      rounded(ctx, x0 + 1, y + 1, Math.max(2, x1 - x0 - 2), h - 2, CORNER)
      ctx.stroke()
    }
  }
  if (drag.limit) drawLimit(f, rows, drag.limit)
  if (drag.caught !== null) {
    const x = f.snap(xOf(view, drag.caught))
    ctx.fillStyle = pal.key
    ctx.fillRect(x - hair, RULER_H, 2 * hair, opts.height - RULER_H)
  }
  drawTag(f, drag.tag)
}

/** A clip whose length is not known yet runs out into its lane. */
function drawOpenEnd(f: Frame, box: { y: number; h: number }, x0: number, x1: number, lane: string): void {
  const { ctx, snap } = f
  const from = x0 + (x1 - x0) / 3
  const alpha = ctx.globalAlpha
  ctx.fillStyle = lane
  const n = Math.min(128, Math.max(1, Math.round((x1 - from) / 2)))
  const at = (i: number) => snap(from + ((x1 - from) * i) / n)
  for (let i = 0; i < n; i++) {
    ctx.globalAlpha = (alpha * (i + 1)) / n
    ctx.fillRect(at(i), box.y, at(i + 1) - at(i), box.h)
  }
  ctx.globalAlpha = alpha
}

/** An amber bar inside the edge of a clip whose source ends there. */
function drawLimit(f: Frame, rows: readonly Row[], limit: NonNullable<DragShown['limit']>): void {
  const { ctx, pal, tracks, snap, view } = f
  ctx.fillStyle = pal.locked
  for (const [i, t] of tracks.entries())
    for (const item of t.items) {
      if (!limit.ids.includes(item.id)) continue
      const row = rowOfTrack(rows, i)
      if (!row) continue
      const box = lane(f, row)
      const at = f.moved.get(item.id)
      const [x0, x1] = [snap(xOf(view, at?.start ?? item.start)), snap(xOf(view, at?.end ?? itemEnd(item)))]
      const w = Math.min(4, x1 - x0)
      ctx.fillRect(limit.edge === 'start' ? x0 : x1 - w, box.y, w, box.h)
    }
}

/** Where a track that would be made shows: over the topmost of its kind, sound under the last. */
function freshBand(f: Frame, rows: readonly Row[], kind: Track['kind'], n: number): { y: number; h: number } {
  const of = rows.filter((r) => (r.kind === 'track' ? f.tracks[r.track]!.kind === kind : r.kind === 'group' && r.section === kind))
  const row = kind === 'audio' ? of.at(-1) : of[0]
  const at = !row ? RULER_H : kind === 'audio' ? rowY(f.view, row) + row.height + n * FRESH_H : rowY(f.view, row) - (n + 1) * FRESH_H
  return { y: f.snap(Math.max(RULER_H, Math.min(f.opts.height - FRESH_H, at))), h: FRESH_H }
}

/** A small tag beside the pointer, kept inside the timeline. */
function drawTag(f: Frame, tag: { text: string; x: number; y: number }): void {
  const { ctx, pal, opts, hair } = f
  if (!tag.text) return
  ctx.save()
  ctx.font = /\p{L}/u.test(tag.text) ? wordFont(pal) : timeFont(pal)
  const w = Math.ceil(ctx.measureText(tag.text).width) + 12
  const h = 20
  const x = f.snap(Math.max(4, Math.min(opts.width - w - 4, tag.x + 14)))
  const y = f.snap(Math.max(RULER_H + 4, Math.min(opts.height - h - 4, tag.y + 18)))
  ctx.fillStyle = pal.ruler
  rounded(ctx, x, y, w, h, 4)
  ctx.fill()
  ctx.strokeStyle = pal.rulerTick
  ctx.lineWidth = hair
  ctx.stroke()
  ctx.fillStyle = pal.rulerText
  ctx.fillText(tag.text, x + 6, y + h / 2 + 0.5)
  ctx.restore()
}

/** Where the blade would cut. */
function drawBlade(f: Frame, rows: readonly Row[], blade: { frame: number; track: number | null }): void {
  const { ctx, pal, opts, hair } = f
  const row = blade.track === null ? null : rowOfTrack(rows, blade.track)
  const x = f.snap(xOf(f.view, blade.frame))
  const [y0, y1] = row ? [rowY(f.view, row), rowY(f.view, row) + row.height] : [RULER_H, opts.height]
  ctx.fillStyle = pal.selectionEdge
  ctx.fillRect(x - 2 * hair, y0, 4 * hair, y1 - y0)
  ctx.fillStyle = pal.selection
  ctx.fillRect(x - hair, y0, 2 * hair, y1 - y0)
}

function drawBox(f: Frame, b: { x0: number; y0: number; x1: number; y1: number }): void {
  const { ctx, pal, hair, snap } = f
  const [x, y] = [snap(Math.min(b.x0, b.x1)), snap(Math.min(b.y0, b.y1))]
  const [w, h] = [snap(Math.max(b.x0, b.x1)) - x, snap(Math.max(b.y0, b.y1)) - y]
  ctx.fillStyle = pal.hatch
  ctx.fillRect(x, y, w, h)
  ctx.strokeStyle = pal.selection
  ctx.lineWidth = hair
  ctx.strokeRect(x + hair / 2, y + hair / 2, Math.max(0, w - hair), Math.max(0, h - hair))
}

/** A quiet diagonal hatch over a locked track. */
function drawHatch(f: Frame, top: number, bottom: number): void {
  const { ctx, opts } = f
  const h = bottom - top
  const step = 9
  // The lines run with the clips when the time scrolls, so the hatch does not swim over them.
  const shift = (((-f.view.startFrame / f.view.framesPerPx) % step) + step) % step
  ctx.strokeStyle = f.pal.hatch
  ctx.lineWidth = 1
  ctx.beginPath()
  for (let x = shift - h - step; x < opts.width; x += step) {
    ctx.moveTo(x, bottom)
    ctx.lineTo(x + h, top)
  }
  ctx.stroke()
}

function drawRuler(f: Frame): void {
  const { ctx, view, pal, opts, fps, hair, snap } = f
  ctx.fillStyle = pal.ruler
  ctx.fillRect(0, 0, opts.width, RULER_H)
  ctx.fillStyle = pal.line
  ctx.fillRect(0, RULER_H - hair, opts.width, hair)
  const step = tickFrames(view, fps)
  const small = step / minorParts(step, view)
  const to = view.startFrame + opts.width * view.framesPerPx
  ctx.fillStyle = pal.rulerTick
  // From the tick before the left edge, so its label is cut by the edge rather than gone at once.
  const first = Math.max(0, Math.floor(view.startFrame / step) * step)
  for (let k = 0, at = first; at < to; at = first + ++k * small) {
    const long = Math.abs(at / step - Math.round(at / step)) < 1e-6
    ctx.fillRect(snap(xOf(view, at)), long ? 8 : RULER_H - 6, hair, long ? RULER_H - 8 : 6)
  }
  ctx.font = timeFont(pal)
  ctx.textBaseline = 'middle'
  ctx.fillStyle = pal.rulerText
  // Clear of the playhead's head when it stands on the tick (Playhead.tsx: 15 px wide).
  for (let at = first; at < to; at += step) {
    const text = rulerLabel(at, fps, step < fps)
    const x = snap(xOf(view, at)) + 11
    const end = x + (opts.covered?.length ? ctx.measureText(text).width : 0)
    if (!opts.covered?.some(([a, b]) => a < end && b > x)) ctx.fillText(text, x, 13)
  }
}

function drawItem(f: Frame, item: Item, track: Track, y: number, h: number, stripOnly: boolean, rowHeight: number, silenced: boolean, place?: Pick<Ghost, 'start' | 'end' | 'base'>): void {
  const { ctx, view, pal, opts, snap, hair } = f
  // Where its own first frame is: a clip trimmed by a drag shows the frames it had there.
  const at = xOf(view, place?.base ?? item.start)
  const left = snap(xOf(view, place?.start ?? item.start))
  const right = snap(xOf(view, place?.end ?? itemEnd(item)))
  const full = right - left
  // A thin gap after each clip tells it from the next one; the narrowest have no room for it.
  const w = full >= 4 ? full - hair : Math.max(hair, full)
  // What is far off the screen is not drawn there: only the part in sight, its corners just outside.
  const l = Math.max(left, -CORNER * 2)
  const r = Math.min(left + w, opts.width + CORNER * 2)
  const paint = paintOf(item, track, pal)
  const selected = f.selected.has(item.id)

  if (w < DETAIL_W) {
    ctx.fillStyle = paint.strip
    if (w < 6) ctx.fillRect(l, y, r - l, h)
    else {
      rounded(ctx, l, y, r - l, h, CORNER / 2)
      ctx.fill()
    }
  } else {
    const strip = stripOnly ? h : STRIP_H
    if (!stripOnly) {
      const alpha = ctx.globalAlpha
      if (paint.bodyAlpha < 1) ctx.globalAlpha = alpha * paint.bodyAlpha
      ctx.fillStyle = paint.body
      rounded(ctx, l, y, r - l, h, CORNER)
      ctx.fill()
      ctx.globalAlpha = alpha
      if (item.type === 'clip') drawInside(f, item, track, paint, { at, l, r, y: y + strip, h: h - strip, bottom: y + h }, rowHeight, silenced)
    }
    ctx.fillStyle = paint.strip
    rounded(ctx, l, y, r - l, strip, stripOnly ? CORNER : [CORNER, CORNER, 0, 0])
    ctx.fill()
    const end = Math.min(left + w, opts.width) - 6
    const drift = opts.drift?.get(item.id)
    drawName(f, item, paint.ink, Math.max(left, 0) + 6, drift ? drawDrift(f, drift, Math.max(left, 0) + 6, end, y + strip / 2) : end, y + strip / 2)
  }

  if (selected) drawSelection(f, l, y, r - l, h)
  else if (opts.locked?.has(item.id)) {
    ctx.strokeStyle = pal.locked
    ctx.setLineDash?.([4, 3])
    ctx.strokeRect(l + 0.5, y + 0.5, r - l - 1, h - 1)
    ctx.setLineDash?.([])
  }
}

/** A clip's pictures and its sound, in the box under its name. */
function drawInside(f: Frame, item: ClipItem, track: Track, paint: Paint, box: { at: number; l: number; r: number; y: number; h: number; bottom: number }, rowHeight: number, silenced: boolean): void {
  const { ctx } = f
  const imgs = f.opts.images?.(item.asset)
  if (!imgs || box.h < 4) return
  const src = sourceAt(item)
  // The sound as it is heard: lower where it steps back, under a line that says how far.
  const points = track.duck && f.opts.ducking?.[track.id]
  const duck = points?.length ? (t: number) => duckDb(points, item.start + t) : undefined
  if (track.kind === 'audio') {
    if (imgs.peaks) drawWave(f, src, box.at, box.l, box.r, box.y + 2, box.h - 4, imgs.peaks, paint.wave, duck)
    drawBeats(f, item, box.at, box.l, box.r, box.bottom, box.h, paint.ink)
    if (duck) drawDuck(f, duck, points!, item.start, box.at, box.l, box.r, box.y + 1.5, box.h - 3, paint.ink)
    return
  }
  const sound = imgs.peaks && item.audio !== false && rowHeight >= SOUND_STRIP_H ? f.snap(box.h / 3) : 0
  const picture = box.h - sound
  if (imgs.thumbs || imgs.picture) {
    ctx.save()
    rounded(ctx, box.l, box.y - CORNER, box.r - box.l, box.h + CORNER, CORNER)
    ctx.clip()
    if (imgs.thumbs) drawThumbs(f, src, box.at, box.l, box.r, box.y, picture, imgs.thumbs)
    if (imgs.picture) drawPicture(f, box.at, box.l, box.r, box.y, picture, imgs.picture)
    ctx.restore()
  }
  if (sound && imgs.peaks) {
    const alpha = ctx.globalAlpha
    drawBeats(f, item, box.at, box.l, box.r, box.bottom, sound, paint.ink)
    if (silenced) ctx.globalAlpha = alpha * OFF_ALPHA
    drawWave(f, src, box.at, box.l, box.r, box.y + picture + 1, sound - 2, imgs.peaks, paint.wave, duck)
    if (duck) drawDuck(f, duck, points!, item.start, box.at, box.l, box.r, box.y + picture + 1.5, sound - 3, paint.ink)
    ctx.globalAlpha = alpha
  }
}

/** How many frames a clip is out of step with its partner, at the right of its name. Returns where the name must end. */
function drawDrift(f: Frame, by: number, x: number, end: number, middle: number): number {
  const { ctx, pal } = f
  const text = `${by > 0 ? '+' : '−'}${Math.abs(by)}`
  const w = Math.ceil(textWidth(ctx, text)) + 8
  if (end - x < w) return end
  const h = STRIP_H - 4
  ctx.fillStyle = pal.locked
  rounded(ctx, end - w, f.snap(middle - h / 2), w, h, 4)
  ctx.fill()
  ctx.fillStyle = pal.inkDark
  ctx.fillText(text, end - w + 4, f.snap(middle + 0.5))
  return end - w - 6
}

/** The clip's name between `x` and `end`, cut with an ellipsis, then its speed a little quieter (a long name gives way
 *  to it). */
function drawName(f: Frame, item: Item, ink: string, x: number, end: number, middle: number): void {
  const { ctx, opts } = f
  const room = end - x
  if (room < 8) return
  const name = itemLabel(item, opts.blurKind, opts.assetName, opts.sequenceName)
  const speed = item.type === 'clip' ? speedLabel(item, opts.speedRamp ?? 'Ramp') : null
  const base = f.snap(middle + 0.5)
  ctx.fillStyle = ink
  const gap = 6
  const sw = speed ? textWidth(ctx, speed) : 0
  // The speed only where some of the name stays beside it.
  const withSpeed = speed !== null && room >= sw + gap + 24
  const shown = fitText(ctx, name, withSpeed ? room - sw - gap : room)
  if (shown) ctx.fillText(shown, x, base)
  if (!withSpeed) return
  const alpha = ctx.globalAlpha
  ctx.globalAlpha = alpha * 0.75
  ctx.fillText(speed, x + (shown ? textWidth(ctx, shown) + gap : 0), base)
  ctx.globalAlpha = alpha
}

/** The selected clip's outline: a light line inside its edge, a thin dark one around it. */
function drawSelection(f: Frame, l: number, y: number, w: number, h: number): void {
  const { ctx, pal, hair } = f
  if (w < 6) {
    ctx.fillStyle = pal.selection
    ctx.fillRect(l, y, Math.max(w, 2 * hair), h)
    return
  }
  const line = 2 * hair
  ctx.lineWidth = hair
  ctx.strokeStyle = pal.selectionEdge
  rounded(ctx, l + line + hair / 2, y + line + hair / 2, w - 2 * line - hair, h - 2 * line - hair, CORNER - 2)
  ctx.stroke()
  ctx.strokeStyle = pal.selection
  ctx.lineWidth = line
  rounded(ctx, l + line / 2, y + line / 2, w - line, h - line, CORNER - 1)
  ctx.stroke()
  ctx.lineWidth = 1
}

const KEY_R = 4
/** Where a selected item's key diamonds are (the middle of each), and the frame each stands for. */
export function keyMarks(view: View, item: Item, bottom: number, times: readonly number[] = itemKeyTimes(item)): { t: number; x: number; y: number }[] {
  const r = KEY_R
  // A key on the first or last frame keeps its whole diamond inside the clip: at a clip's edge (the timeline's start
  // above all) half of it would be cut off.
  const lo = Math.ceil(xOf(view, item.start)) + r + 1
  const hi = Math.floor(xOf(view, itemEnd(item))) - r - 1
  return times.map((t) => {
    const at = Math.round(xOf(view, t))
    return { t, x: hi >= lo ? Math.min(hi, Math.max(lo, at)) : at, y: bottom - r - 3 }
  })
}

/** Small diamonds along the bottom edge of the selected item, at its keys (only this item's are worked out). A light
 *  line on a dark one round each, so they show on any picture, a green one too. */
function drawKeys(ctx: CanvasRenderingContext2D, view: View, item: Item, bottom: number, pal: Palette, times?: readonly number[]): void {
  const marks = keyMarks(view, item, bottom, times)
  if (marks.length === 0) return
  const r = KEY_R
  ctx.fillStyle = pal.key
  for (const { x, y: cy } of marks) {
    ctx.beginPath()
    ctx.moveTo(x, cy - r)
    ctx.lineTo(x + r, cy)
    ctx.lineTo(x, cy + r)
    ctx.lineTo(x - r, cy)
    ctx.closePath()
    ctx.strokeStyle = pal.keyEdge
    ctx.lineWidth = 3
    ctx.stroke()
    ctx.fill()
    ctx.strokeStyle = pal.ink
    ctx.lineWidth = 1
    ctx.stroke()
  }
}

/** A video's frames along its clip, each as wide as its shape makes it, from its thumbnail sheets. `at`: where the
 *  clip starts, on or off the screen; drawn between `l` and `r`. */
function drawThumbs(f: Frame, src: (t: number) => number, at: number, l: number, r: number, y: number, h: number, t: NonNullable<AssetImages['thumbs']>): void {
  const { ctx, view, fps, snap } = f
  const { meta, sheets } = t
  const dw = Math.max(1, snap((meta.tileWidth * h) / meta.tileHeight))
  const from = snap(at)
  for (let x = from + Math.max(0, Math.floor((l - from) / dw)) * dw; x < r; x += dw) {
    const sec = src((x - from) * view.framesPerPx) / fps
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

/** A picture clip: its picture at the row's height, repeated along the clip (as a video's frames are). */
function drawPicture(f: Frame, at: number, l: number, r: number, y: number, h: number, picture: CanvasImageSource): void {
  const { ctx, snap } = f
  const im = picture as Partial<HTMLImageElement>
  if ('naturalWidth' in im && (!im.complete || !im.naturalWidth || !im.naturalHeight)) return // loading or broken
  // An image element by its natural size; one made small (ImageBitmap) by its own.
  const pw = im.naturalWidth ?? (picture as { width?: number }).width ?? 16
  const ph = im.naturalHeight ?? (picture as { height?: number }).height ?? 9
  const dw = Math.max(1, snap((pw * h) / ph))
  const from = snap(at)
  for (let x = from + Math.max(0, Math.floor((l - from) / dw)) * dw; x < r; x += dw) {
    try {
      ctx.drawImage(picture, x, y, dw, h)
    } catch {
      return /* undecodable image */
    }
  }
}

/** The clip's sound: one filled shape around the middle of its box, a thin line where it is silent. */
function drawWave(f: Frame, src: (t: number) => number, at: number, l: number, r: number, y: number, h: number, peaks: number[], colour: string, duck?: (t: number) => number): void {
  const { ctx, view, fps, hair } = f
  const x0 = Math.floor(Math.max(l, 0))
  const x1 = Math.ceil(Math.min(r, f.opts.width))
  if (x1 <= x0 || h <= 0) return
  const mid = y + h / 2
  const reach: number[] = []
  for (let x = x0; x < x1; x++) {
    // The source this pixel covers (a reversed clip's runs backwards).
    const s0 = src((x - at) * view.framesPerPx) / fps
    const s1 = src((x + 1 - at) * view.framesPerPx) / fps
    const i0 = Math.max(0, Math.floor(Math.min(s0, s1) * PEAKS_PER_SEC))
    const m = loudest(peaks, i0, Math.max(i0 + 1, Math.ceil(Math.max(s0, s1) * PEAKS_PER_SEC)))
    // Quiet speech still shows as speech: loudness is not linear to the ear either.
    const heard = duck ? m * 10 ** (duck((x + 0.5 - at) * view.framesPerPx) / 20) : m
    reach.push(Math.max(hair / 2, (Math.min(1, heard) ** 0.7 * h) / 2))
  }
  ctx.fillStyle = colour
  ctx.beginPath()
  ctx.moveTo(x0, mid - reach[0]!)
  for (let k = 0; k < reach.length; k++) ctx.lineTo(x0 + k + 0.5, mid - reach[k]!)
  ctx.lineTo(x1, mid)
  for (let k = reach.length - 1; k >= 0; k--) ctx.lineTo(x0 + k + 0.5, mid + reach[k]!)
  ctx.lineTo(x0, mid + reach[0]!)
  ctx.closePath()
  ctx.fill()
}

/** The clip's marked beats: short strokes up from its lower edge. Where they would stand closer than BEAT_GAP, every
 *  second, fourth… one. */
const BEAT_GAP = 5
function drawBeats(f: Frame, item: ClipItem, at: number, l: number, r: number, bottom: number, h: number, colour: string): void {
  const beats = item.beats ? (f.opts.beats?.(item) ?? []) : []
  if (beats.length < 2 || h < 8) return
  const { ctx, view, hair, snap } = f
  const gap = (beats.at(-1)! - beats[0]!) / (beats.length - 1) / view.framesPerPx
  let every = 1
  while (gap * every < BEAT_GAP) every *= 2
  const tall = Math.min(10, Math.round(h / 3))
  ctx.fillStyle = colour
  for (let k = 0; k < beats.length; k += every) {
    const x = snap(at + (beats[k]! - item.start) / view.framesPerPx)
    if (x >= Math.max(l, 0) && x < Math.min(r, f.opts.width)) ctx.fillRect(x, bottom - tall, hair, tall)
  }
}

/** How far a line of -30 dB or less stands from the top of the clip's sound: all of it. */
const DUCK_FULL = 30
/** The level of a ducked clip: a line along the top of its sound, down where it steps back. */
function drawDuck(f: Frame, duck: (t: number) => number, points: DuckPoints, start: number, at: number, l: number, r: number, y: number, h: number, colour: string): void {
  const { ctx, view, hair } = f
  const [x0, x1] = [Math.max(l, 0), Math.min(r, f.opts.width)]
  if (x1 <= x0 || h < 6) return
  const xs = [x0, ...points.map(([p]) => at + (p - start) / view.framesPerPx).filter((x) => x > x0 && x < x1), x1]
  ctx.beginPath()
  xs.forEach((x, i) => ctx[i ? 'lineTo' : 'moveTo'](x, y + Math.min(1, -duck((x - at) * view.framesPerPx) / DUCK_FULL) * h))
  ctx.strokeStyle = colour
  ctx.lineWidth = Math.max(hair, 1.25)
  ctx.stroke()
  ctx.lineWidth = 1
}

/** A rounded rectangle as the current path (a plain one where the canvas has no roundRect). */
function rounded(ctx: CanvasRenderingContext2D, x: number, y: number, w: number, h: number, r: number | number[]): void {
  ctx.beginPath()
  const most = Math.max(0, Math.min(w, h) / 2)
  if (typeof ctx.roundRect === 'function') ctx.roundRect(x, y, w, h, typeof r === 'number' ? Math.max(0, Math.min(r, most)) : r.map((c) => Math.min(c, most)))
  else ctx.rect(x, y, w, h)
}

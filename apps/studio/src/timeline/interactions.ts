// Hand-edit logic for the timeline: pure op builders, drag locking and undo/redo. No DOM here.
import { isKeyed, itemEnd, type Actor, type Item, type Op, type Track } from '@ovs/project'
import { itemKeyFrame } from '@ovs/project/resolve'
import { clipSpeedMap, isReverse, keyTime, shownFrame } from '@ovs/project/timemap'
import { editKeyed } from '../keyed'
import type { Api } from '../api'
import { ApiError } from '../api'
import type { HistoryEntry } from '../store'
import { HISTORY_URL, HUMAN } from '../store'
import { t, type Messages } from '../i18n'
import type { Zone } from './hitTest'

export const LOCK_RENEW_MS = 5000

export interface DragPlan {
  sequence: string
  item: Item
  zone: Zone
  dxPx: number
  framesPerPx: number
  /** Set only when the pointer ended over a different (compatible) track. */
  targetTrack?: string
  /** The frames of a clip's source (its asset's `durationFrames`; leave out for a still): an end trimmed outward, and a
   *  reversed speed clip's start, are held at the source's end. */
  sourceFrames?: number
}

/** The earliest frame a clip's start may be trimmed back out to: where the source begins. A clip with speed goes through
 *  its map: the start moves back `k` frames as its `speedCut` does, and is held at the last `k` whose first shown
 *  frame is still in the source (forward: >= 0; reversed: below `sourceFrames`, when known). */
function startTrimLower(item: Item, sourceFrames?: number): number {
  if (item.type === 'clip') {
    const map = clipSpeedMap(item)
    if (map) {
      const rev = isReverse(map.speed)
      const ok = (k: number): boolean => {
        try {
          const f = shownFrame(rev, keyTime({ ...map, cut: map.cut - k }, 0))
          return rev ? sourceFrames === undefined || f <= sourceFrames - 1 : f >= 0
        } catch {
          return false
        }
      }
      // The first shown frame moves monotonically with k: the largest k (up to the timeline's start) that keeps it in.
      let lo = 0
      let hi = item.start
      if (ok(hi)) return 0
      while (hi - lo > 1) {
        const mid = lo + Math.floor((hi - lo) / 2)
        if (ok(mid)) lo = mid
        else hi = mid
      }
      return item.start - lo
    }
  }
  return item.type === 'clip' || item.type === 'sequence' ? Math.max(0, item.start - item.in) : 0
}

/** The latest frame a clip's end may be trimmed out to: where its source ends (`sourceFrames`). A clip with speed goes
 *  through its map: the largest length whose last shown frame is still in the source (forward: below `sourceFrames`,
 *  when known; reversed: >= 0). Other items, and a clip whose source length is not given, are not held. */
function endTrimUpper(item: Item, sourceFrames?: number): number {
  if (item.type !== 'clip') return Infinity
  const map = clipSpeedMap(item)
  if (!map) return sourceFrames === undefined ? Infinity : item.start + (sourceFrames - item.in)
  const rev = isReverse(map.speed)
  if (!rev && sourceFrames === undefined) return Infinity
  const ok = (len: number): boolean => {
    try {
      const f = shownFrame(rev, keyTime(map, len - 1))
      return rev ? f >= 0 : f <= (sourceFrames as number) - 1
    } catch {
      return false
    }
  }
  const len = itemEnd(item) - item.start
  if (!ok(len)) return itemEnd(item) // already at (or past) the edge: never shrink it here
  // The last shown frame moves monotonically with the length: double past the edge, then halve back to it.
  let lo = len
  let hi = len * 2
  while (ok(hi) && hi < 2 ** 31) {
    lo = hi
    hi *= 2
  }
  while (hi - lo > 1) {
    const mid = lo + Math.floor((hi - lo) / 2)
    if (ok(mid)) lo = mid
    else hi = mid
  }
  return item.start + lo
}

/** The op a finished drag produces, or null when nothing changed. `expect` is the version the user saw. */
export function planDrag(p: DragPlan): Op | null {
  const { item, sequence } = p
  const df = p.dxPx * p.framesPerPx
  const end = itemEnd(item)
  if (p.zone === 'body') {
    const start = Math.max(0, Math.round(item.start + df))
    if (start === item.start && !p.targetTrack) return null
    return { op: 'moveItem', sequence, item: item.id, start, ...(p.targetTrack ? { track: p.targetTrack } : {}), expect: item.version }
  }
  if (p.zone === 'startEdge') {
    const lower = startTrimLower(item, p.sourceFrames)
    const to = Math.min(end - 1, Math.max(lower, Math.round(item.start + df)))
    return to === item.start ? null : { op: 'trimItem', sequence, item: item.id, edge: 'start', to, expect: item.version }
  }
  const to = Math.min(Math.max(end, endTrimUpper(item, p.sourceFrames)), Math.max(item.start + 1, Math.round(end + df)))
  return to === end ? null : { op: 'trimItem', sequence, item: item.id, edge: 'end', to, expect: item.version }
}

/** R16: which track kinds an item may live on. */
export function canDropOn(item: Item, kind: Track['kind']): boolean {
  switch (item.type) {
    case 'clip':
      return kind === 'video' || kind === 'audio'
    case 'scene':
    case 'sequence':
    case 'blur':
      return kind === 'video'
    case 'caption':
      return kind === 'caption'
  }
}

const selectedItems = (tracks: readonly Track[], selection: readonly string[]): Item[] => {
  const want = new Set(selection)
  const out: Item[] = []
  for (const t of tracks) for (const it of t.items) if (want.has(it.id)) out.push(it)
  return out
}

/** S: split each selected item the playhead is strictly inside. A linked copy whose original is split too is left out:
 *  the original's split splits its copies. */
export function splitOps(sequence: string, tracks: readonly Track[], selection: readonly string[], playhead: number): Op[] {
  const inside = selectedItems(tracks, selection).filter((it) => playhead > it.start && playhead < itemEnd(it))
  const split = new Set(inside.map((it) => it.id))
  return inside
    .filter((it) => !(it.type === 'clip' && it.linkedTo !== undefined && it.linkedTo !== it.id && split.has(it.linkedTo)))
    .map((it): Op => ({ op: 'splitItem', sequence, item: it.id, at: playhead, expect: it.version }))
}

/** Delete: remove every selected item. */
export function deleteOps(sequence: string, tracks: readonly Track[], selection: readonly string[]): Op[] {
  return selectedItems(tracks, selection).map((it): Op => ({ op: 'deleteItem', sequence, item: it.id, expect: it.version }))
}

/**
 * Volume slider: only clips carry volumeDb. As in the Properties section, a keyed volume gets its key at the playhead (never
 * flattened); with the playhead off that clip there is no frame to key, so it is left alone.
 */
export function volumeOps(sequence: string, tracks: readonly Track[], selection: readonly string[], volumeDb: number, playhead: number): Op[] {
  return selectedItems(tracks, selection).flatMap((it): Op[] => {
    if (it.type !== 'clip') return []
    if (isKeyed(it.volumeDb) && (playhead < it.start || playhead >= itemEnd(it))) return []
    const next = editKeyed(it.volumeDb, itemKeyFrame(it, playhead - it.start), volumeDb)
    return [{ op: 'setItem', sequence, item: it.id, patch: { volumeDb: next }, expect: it.version }]
  })
}

/** Locks one item for the length of a drag: acquired on start, renewed every 5 s, released once on end/cancel. */
export class DragSession {
  private timer: ReturnType<typeof setInterval> | undefined
  private ended = false
  private held = false

  constructor(
    private readonly api: Api,
    readonly itemId: string,
    private readonly actor: Actor,
    private readonly onFail: (message: string) => void,
  ) {}

  async start(): Promise<boolean> {
    try {
      await this.api.post('/api/locks', { item: this.itemId, actor: this.actor })
    } catch (e) {
      this.ended = true
      this.onFail(e instanceof ApiError ? e.error.message : t().timeline.lockFailed(e instanceof Error ? e.message : String(e)))
      return false
    }
    this.held = true
    if (this.ended) {
      this.release()
      return false
    }
    this.timer = setInterval(() => {
      this.api.post('/api/locks', { item: this.itemId, actor: this.actor }).catch((e) => {
        this.onFail(e instanceof ApiError ? e.error.message : t().timeline.lockLost)
      })
    }, LOCK_RENEW_MS)
    return true
  }

  /** Drop or cancel (Escape) or unmount. Safe to call repeatedly. */
  end(): void {
    this.ended = true
    clearInterval(this.timer)
    this.timer = undefined
    if (this.held) this.release()
  }

  private release(): void {
    this.held = false
    this.api.delete(`/api/locks/${encodeURIComponent(this.itemId)}`, { actor: this.actor }).catch(() => undefined)
  }
}

const isHuman = (e: HistoryEntry) => e.actor.kind === HUMAN.kind && e.actor.name === HUMAN.name

/**
 * R31: how many undo layers sit on top of an entry (0 = normal edit, 1 = plain Undo, 2 = redo, ...).
 * Even depth re-applies the edit's effect (edit, redo); odd depth reverts it (undo).
 */
function depthOf(e: HistoryEntry, byId: Map<string, HistoryEntry>): number {
  let d = 0
  let cur: HistoryEntry | undefined = e
  while (cur?.undoOf) {
    d++
    cur = 'entryId' in cur.undoOf ? byId.get(cur.undoOf.entryId) : undefined // a run target is made of normal edits
    if (!cur) break
  }
  return d
}

const CONFLICT_KINDS: [prefix: string, kind: keyof Messages['timeline']['count']][] = [
  ['', 'item'],
  ['track:', 'track'],
  ['comment:', 'comment'],
  ['marker:', 'marker'],
  ['sequence:', 'sequence'],
  ['asset:', 'asset'],
]

/**
 * Undo conflict ids counted by kind (R35): item ids are bare, other effects are `track:<id>`, `comment:<id>`, … .
 * `['a', 'b', 'track:t', 'comment:c']` -> `2 items, 1 track and 1 comment`.
 */
export function conflictSummary(conflicts: readonly string[]): string {
  const kindOf = (id: string) => CONFLICT_KINDS.findIndex(([p]) => p !== '' && id.startsWith(p))
  const counts = CONFLICT_KINDS.map(() => 0)
  for (const id of conflicts) counts[Math.max(0, kindOf(id))]!++
  const tl = t().timeline
  const parts = CONFLICT_KINDS.flatMap(([, kind], i) => (counts[i] ? [tl.count[kind](counts[i]!)] : []))
  return parts.length ? tl.list(parts) : tl.count.item(0)
}

let queue: Promise<void> = Promise.resolve()
/** One undo/redo at a time, so rapid key presses see each other's history. */
const serialized = (fn: () => Promise<void>): Promise<void> => {
  const run = queue.then(fn, fn)
  queue = run.catch(() => undefined)
  return run
}

async function pick(api: Api, toast: (m: string) => void, parity: 0 | 1, none: string): Promise<void> {
  const { entries } = await api.get<{ entries: HistoryEntry[] }>(HISTORY_URL)
  const byId = new Map(entries.map((x) => [x.id, x]))
  const e = [...entries].reverse().find((x) => isHuman(x) && !x.undone && depthOf(x, byId) % 2 === parity)
  if (!e) return toast(none)
  try {
    const r = await api.post<{ undone: number; conflicts: string[] }>('/api/undo', { entryId: e.id, actor: HUMAN })
    if (r.conflicts.length > 0) toast(t().timeline.notUndone(conflictSummary(r.conflicts), r.conflicts.length))
  } catch (err) {
    toast(t().timeline.undoFailed(err instanceof Error ? err.message : String(err)))
  }
}

/** Ctrl+Z: undo the human's latest not-undone normal edit or redo (R31). */
export const undoLast = (api: Api, toast: (m: string) => void): Promise<void> => serialized(() => pick(api, toast, 0, t().timeline.nothingToUndo))

/** Ctrl+Shift+Z: undo the human's latest not-undone plain Undo entry (R31). */
export const redoLast = (api: Api, toast: (m: string) => void): Promise<void> => serialized(() => pick(api, toast, 1, t().timeline.nothingToRedo))

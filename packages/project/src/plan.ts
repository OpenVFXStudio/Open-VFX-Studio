// Planning timeline edits: snapping, ripple, moving many items, trims, paste, reorder, detached sound and links. Pure and
// browser-safe. A plan is a list of ops that `applyOps` takes as one batch, in an order in which no op meets an overlap
// on the way; it never throws, and `stopped` says why it does less than was asked.
//
// What holds for every plan:
// - Items on a locked track are left out (`stopped` locked, with the track) and the rest is done.
// - A Subject-on-top copy (`linkedTo`) comes along with its original; clips that share a `link` come along only when the
//   caller passes them (`withLinked`), so the UI's linking switch is the caller's.
// - Nothing is overwritten and nothing is deleted but what was named, and what a ripple cuts out of the captions.
// - Markers and review comments (resolved ones too) follow a ripple by one rule, and no other plan.
// - A ripple takes the unlocked tracks along, but for those with `ripple: false` ("Follow cuts" off): they neither move
//   nor hold it up. The tracks the edit is made on always take part. What belongs to something that goes (a linked
//   partner, a Subject-on-top copy or its original) goes along on such a track where there is room, else it stays and has
//   `drifted`.
// - A ripple never pulls apart what belongs together: a clip that goes takes its sound along though that begins before the
//   cut (a J cut), and one that stays keeps it. The picture decides (`leadsOf`).
// - Captions never hold a ripple up: they are words over the picture, so the frames that close are cut out of them, and one
//   of which next to nothing is left goes (`CAPTION_MIN`). The items the edit is made on are left as the edit makes them.
// - The first op on an item carries `expect`, the version the plan was made for.
// The Rust plans (ovs-project plan.rs) follow the same rules; conformance/plan/plan-cases.json pins both.
// Runtime imports: schema.ts and timemap.ts only.
import type { NewItem, Op } from './ops.js'
import { DEFAULT_TRANSFORM, itemEnd, newId as randomId, type ClipItem, type Item, type Sequence, type Track } from './schema.js'
import { DURATION_MAX, FRAME_LIMIT, clipSpeedMap, isReverse, keyTime, shownFrame, withShownRange } from './timemap.js'
import { isKeyed } from './keys.js'
import { cutWords, type CaptionWord } from './caption-words.js'

/** `locked`: items on a locked track were left out. `noRoom`: the source, frame 0, one frame or the last track was
 *  reached. `collision`: another item is in the way. `drifted`: a partner of something that went (on a track that does not follow
 *  cuts, or before the place where room was made) had no room to go along and is out of step now. `track` is where (of several, the one with the least room). `held`: the collision
 *  held a ripple up. */
export type Stop = { why: 'locked' | 'noRoom' | 'collision' | 'drifted'; track?: string; held?: Held }
/** All the tracks that hold a ripple up, but for those it is made on. `linked`: where the item in the way belongs to one the
 *  edit is made on, so it should go along. `tracks`: the others, which could stay out of it ("Follow cuts" off). */
export type Held = { tracks: string[]; linked: string[] }
/** A caption that a ripple cuts shorter than this many frames goes: it would only flash (0.2 s at 30 fps). */
export const CAPTION_MIN = 6
export type Plan = { ops: Op[]; stopped?: Stop }
type Kind = Track['kind']
/** Makes the ids of new items ('i'), tracks ('t') and links ('l'); random when left out. */
export type IdMaker = (prefix: string) => string
type Ids = { newId?: IdMaker }

const whole = (n: number): number => (Number.isFinite(n) ? Math.round(n) + 0 : 0)
const clamp = (n: number, lo: number, hi: number): number => Math.min(hi, Math.max(lo, n))

// The board: a sequence as the plan's ops leave it -----------------------------------------------------------------

type Cell = {
  item: Item
  row: Row
  start: number
  len: number
  /** Where a ripple is taking it; `place` makes it so. */
  to: number
  /** An op names it already, so the next one carries no `expect`. */
  named: boolean
  /** The ripple is made on it: it does not lead its partners. */
  edited: boolean
  /** A caption: the frames a ripple is cutting out of it, how many and which (as the sequence has them, the last first). */
  lost: number
  cuts: [from: number, to: number][]
}
/** `ripples`: a ripple moves its items and is held up by them. `own`: the ripple is made on it. */
type Row = { id: string; kind: Kind; locked: boolean; muted: boolean; solo: boolean; ripples: boolean; own: boolean; cells: Cell[] }
/** A caption makes way for a ripple, unless the ripple is made on it. */
const givesWay = (c: Cell): boolean => c.item.type === 'caption' && !c.edited
/** An item that begins on another frame than the partner it goes with. */
type Uneven = { c: Cell; lead: Cell }
/** A marker or review comment of the sequence: its frame, and where a ripple is taking it. */
type Mark = { of: 'marker' | 'comment'; id: string; at: number; to: number }

/** The first cell of the row that starts at or after `frame`. */
function firstFrom(row: Row, frame: number): number {
  let lo = 0
  let hi = row.cells.length
  while (lo < hi) {
    const mid = (lo + hi) >>> 1
    if (row.cells[mid]!.start < frame) lo = mid + 1
    else hi = mid
  }
  return lo
}

/** The first cell overlapping [start, start + len) that `skip` does not pass over. */
function inTheWay(row: Row, start: number, len: number, skip: (c: Cell) => boolean): Cell | undefined {
  const i = firstFrom(row, start)
  const before = row.cells[i - 1]
  if (before && before.start + before.len > start && !skip(before)) return before
  for (let j = i; j < row.cells.length && row.cells[j]!.start < start + len; j++) if (!skip(row.cells[j]!)) return row.cells[j]
  return undefined
}

class Board {
  readonly rows: Row[]
  readonly cells = new Map<string, Cell>()
  readonly ops: Op[] = []
  readonly marks: Mark[]
  private stopped: Stop | undefined
  private readonly edited: Cell[] = []
  private readonly held = { tracks: new Set<Row>(), linked: new Set<Row>() }
  private uneven: Uneven[] | undefined

  constructor(
    readonly seq: Sequence,
    private readonly newId: IdMaker = randomId,
  ) {
    this.rows = seq.tracks.map((t) => {
      const row: Row = { id: t.id, kind: t.kind, locked: t.locked === true, muted: t.muted, solo: t.solo === true, ripples: !t.locked && t.ripple !== false, own: false, cells: [] }
      row.cells = t.items.map((item) => ({ item, row, start: item.start, len: itemEnd(item) - item.start, to: item.start, named: false, edited: false, lost: 0, cuts: [] }))
      for (const c of row.cells) this.cells.set(c.item.id, c)
      return row
    })
    const mark = (of: Mark['of']) => ({ id, at }: { id: string; at: number }): Mark => ({ of, id, at, to: at })
    this.marks = [...seq.markers.map(mark('marker')), ...seq.comments.map(mark('comment'))]
  }

  /** The first reason stays. */
  stop(why: Stop['why'], row?: Row) {
    this.stopped ??= { why, ...(row ? { track: row.id } : {}) }
  }

  plan(): Plan {
    const { held } = this
    const ids = (rows: (r: Row) => boolean) => this.rows.filter(rows).map((r) => r.id)
    if (held.tracks.size + held.linked.size > 0 && this.stopped?.why === 'collision') this.stopped.held = { tracks: ids((r) => held.tracks.has(r) && !held.linked.has(r)), linked: ids((r) => held.linked.has(r)) }
    return { ops: this.ops, ...(this.stopped ? { stopped: this.stopped } : {}) }
  }

  id(prefix: string): string {
    return this.newId(prefix)
  }

  /** The cells of these ids that may be edited, in the sequence's order; locked ones stop the plan. */
  pick(ids: Iterable<string>): Cell[] {
    const want = new Set(ids)
    const out: Cell[] = []
    for (const row of this.rows)
      for (const c of row.cells) {
        if (!want.has(c.item.id)) continue
        if (row.locked) this.stop('locked', row)
        else out.push(c)
      }
    return out
  }

  ofKind(kind: Kind): Row[] {
    return this.rows.filter((r) => r.kind === kind)
  }

  /** The op fields that name an item: `expect` on the first op only (each op raises the version). */
  name(c: Cell): { sequence: string; item: string; expect?: number } {
    const first = !c.named
    c.named = true
    return { sequence: this.seq.id, item: c.item.id, ...(first ? { expect: c.item.version } : {}) }
  }

  /** A new track, in front of the last one of its kind. A video track goes right after the last video track in the file,
   *  so it does not cover the captions; the others go to the end. */
  addRow(kind: Kind, solo = false): Row {
    const n = this.ofKind(kind).length + 1
    const row: Row = { id: this.newId('t'), kind, locked: false, muted: false, solo, ripples: true, own: false, cells: [] }
    const name = kind === 'video' ? `V${n}` : kind === 'audio' ? `A${n}` : n === 1 ? 'Captions' : `Captions ${n}`
    this.ops.push({ op: 'addTrack', sequence: this.seq.id, kind, name, id: row.id })
    if (solo) this.ops.push({ op: 'setTrack', sequence: this.seq.id, track: row.id, patch: { solo } })
    let at = this.rows.length
    if (kind === 'video') {
      while (at > 0 && this.rows[at - 1]!.kind !== 'video') at--
      if (at < this.rows.length) this.ops.push({ op: 'moveTrack', sequence: this.seq.id, track: row.id, index: at })
    }
    this.rows.splice(at, 0, row)
    return row
  }

  /** The row of `kind` with this index among its kind, made when it is not there. */
  rowAt(kind: Kind, index: number): Row {
    let rows = this.ofKind(kind)
    while (rows.length <= index) {
      this.addRow(kind)
      rows = this.ofKind(kind)
    }
    return rows[index]!
  }

  remove(c: Cell) {
    this.ops.push({ op: 'deleteItem', ...this.name(c) })
    c.row.cells.splice(c.row.cells.indexOf(c), 1)
    this.cells.delete(c.item.id)
  }

  trim(c: Cell, edge: 'start' | 'end', to: number) {
    this.ops.push({ op: 'trimItem', ...this.name(c), edge, to })
    const end = c.start + c.len
    if (edge === 'start') c.start = to
    c.len = (edge === 'start' ? end : to) - c.start
    c.to = c.start
  }

  add(row: Row, item: NewItem & { id: string }) {
    this.ops.push({ op: 'addItem', sequence: this.seq.id, track: row.id, item })
    const made = { ...item, version: 1 } as Item
    const c: Cell = { item: made, row, start: item.start, len: itemEnd(made) - item.start, to: item.start, named: true, edited: false, lost: 0, cuts: [] }
    row.cells.splice(firstFrom(row, c.start), 0, c)
    this.cells.set(item.id, c)
  }

  private move(c: Cell, row: Row, to: number) {
    this.ops.push({ op: 'moveItem', ...this.name(c), start: to, ...(row === c.row ? {} : { track: row.id }) })
    c.row.cells.splice(c.row.cells.indexOf(c), 1)
    c.row = row
    c.start = c.to = to
    row.cells.splice(firstFrom(row, to), 0, c)
  }

  /** Moves cells to where they are to go. The places must be free once all have moved; the order is such that each is free
   *  when its op comes: to the left from the first, to the right from the last, and what is still in a place goes
   *  first. In a ring (each waits for the next) one steps aside past the end and comes back. */
  place(targets: ReadonlyMap<Cell, { row: Row; to: number }>) {
    const left = new Map([...targets].filter(([c, t]) => t.row !== c.row || t.to !== c.start))
    let aside = 0
    for (const row of this.rows) for (const c of row.cells) aside = Math.max(aside, c.start + c.len)
    for (const [c, t] of left) aside = Math.max(aside, t.to + c.len)
    const waiting = new Set<Cell>()
    const go = (c: Cell) => {
      const t = left.get(c)!
      waiting.add(c)
      for (;;) {
        const other = inTheWay(t.row, t.to, c.len, (x) => x === c)
        if (!other || !left.has(other)) break
        if (waiting.has(other)) {
          const past = aside
          aside += other.len
          this.move(other, other.row, past)
        } else go(other)
      }
      waiting.delete(c)
      left.delete(c)
      if (t.row !== c.row || t.to !== c.start) this.move(c, t.row, t.to)
    }
    const back = [...left].filter(([c, t]) => t.to <= c.start).map(([c]) => c)
    const on = [...left].filter(([c, t]) => t.to > c.start).map(([c]) => c)
    back.sort((a, b) => a.start - b.start)
    on.sort((a, b) => b.start - a.start)
    for (const c of [...back, ...on]) if (left.has(c)) go(c)
  }

  /** The items a ripple is made on: their tracks take part in it, whatever `ripple` says. */
  edit(cells: readonly Cell[]) {
    for (const c of cells) c.edited = c.row.ripples = c.row.own = true
    this.edited.push(...cells)
  }

  /** Those on `rows` whose partner there begins on another frame. Of a group, the items on one track decide for the others,
   *  each for those nearest to it: on a track the ripple is made on, else on a video track, the first of these in the file.
   *  A group with an edited item has none: the edit is about where its other half stays. */
  private leadsOf(rows: readonly Row[]): Uneven[] {
    const groupOf = partnersOf(this.seq)
    const edited = new Set(this.edited.map((c) => groupOf(c.item)))
    const groups = new Map<string, Cell[]>()
    for (const row of rows)
      for (const c of row.cells) {
        const g = groupOf(c.item)
        if (g === undefined || edited.has(g)) continue
        const list = groups.get(g)
        if (list) list.push(c)
        else groups.set(g, [c])
      }
    const out: Uneven[] = []
    for (const cells of groups.values()) {
      const rank = (r: Row) => (r.own ? 2 : 0) + (r.kind === 'video' ? 1 : 0)
      const { row } = cells.reduce((m, c) => (rank(c.row) > rank(m.row) ? c : m))
      const leads = cells.filter((c) => c.row === row)
      for (const c of cells) {
        if (c.row === row) continue
        const lead = leads.reduce((m, x) => (Math.abs(x.start - c.start) < Math.abs(m.start - c.start) ? x : m))
        if (lead.start !== c.start) out.push({ c, lead })
      }
    }
    return out
  }

  /** The items that do not go by their own place when a ripple takes along what starts at or after `from`: the partner
   *  they go with is on the other side of it. */
  private odd(from: number, rows?: readonly Row[]): Set<Cell> {
    const all = rows ? this.leadsOf(rows) : (this.uneven ??= this.leadsOf(this.rows.filter((r) => r.ripples)))
    return new Set(all.filter(({ c, lead }) => c.start >= from !== lead.start >= from).map(({ c }) => c))
  }

  /** On the tracks a ripple leaves alone, what belongs to an item that goes (of several to the one that starts nearest) goes
   *  by the same frames, so the two stay in step. Where it would land on something that stays, it stays itself. */
  private takePartners() {
    const rows = this.rows.filter((r) => !r.locked && !r.ripples)
    if (rows.length === 0) return
    const groupOf = partnersOf(this.seq)
    const leads = new Map<string, Cell[]>()
    for (const row of this.rows)
      if (row.ripples)
        for (const c of row.cells) {
          const g = c.edited ? undefined : groupOf(c.item)
          if (g !== undefined) leads.set(g, [...(leads.get(g) ?? []), c])
        }
    for (const row of rows) {
      const amounts = new Set([0])
      const [back, on]: [Cell[], Cell[]] = [[], []]
      for (const c of row.cells) {
        const [first, ...more] = leads.get(groupOf(c.item) ?? '') ?? []
        if (!first) continue
        const lead = more.reduce((m, x) => (Math.abs(x.start - c.start) < Math.abs(m.start - c.start) ? x : m), first)
        if (lead.to === lead.start) continue
        c.to += lead.to - lead.start
        amounts.add(c.to - c.start)
        if (c.to < c.start) back.push(c)
        else on.unshift(c)
      }
      // From the one that goes first, so that what stays for it is known; again when one stayed that others were clear of.
      let stayed = true
      while (stayed) {
        stayed = false
        for (const c of [...back, ...on]) {
          if (c.to === c.start) continue
          if (c.to >= 0 && ![...amounts].some((by) => inTheWay(row, c.to - by, c.len, (x) => x === c || x.to - x.start !== by))) continue
          c.to = c.start
          stayed = true
          this.stop('drifted', row)
        }
      }
    }
  }

  /** Makes the ripple so far (`to`) real. `alone`: it was made on some rows only, and the others keep still. */
  settle(alone = false) {
    if (!alone) this.takePartners()
    for (const row of this.rows) for (const c of [...row.cells].reverse()) if (givesWay(c)) this.shorten(c)
    const targets = new Map<Cell, { row: Row; to: number }>()
    for (const row of this.rows) for (const c of row.cells) if (c.to !== c.start) targets.set(c, { row, to: c.to })
    this.place(targets)
    for (const m of this.marks) {
      if (m.to === m.at) continue
      const [sequence, patch] = [this.seq.id, { at: m.to }]
      this.ops.push(m.of === 'marker' ? { op: 'setMarker', sequence, marker: m.id, patch } : { op: 'setComment', sequence, comment: m.id, patch })
    }
  }

  /** Makes what a ripple cut out of a caption real, where it is; it moves after that. */
  private shorten(c: Cell) {
    const { to } = c
    // Gaps that lie over each other can take what follows it further than its own end.
    const next = c.row.cells[c.row.cells.indexOf(c) + 1]
    const len = Math.min(c.len - c.lost, next ? next.to - to : Infinity)
    if (len >= c.len) return
    if (len < CAPTION_MIN) this.remove(c)
    else {
      this.trim(c, 'end', c.start + len)
      const words = c.item.type === 'caption' ? c.item.words : undefined
      if (words && c.cuts.length) this.words(c, c.cuts.reduce((w, [a, b]) => cutWords(w, Math.max(0, a - c.start), b - c.start), words))
    }
    c.to = to
  }

  /** Gives a caption's words the times they have now. */
  words(c: Cell, words: CaptionWord[]) {
    this.ops.push({ op: 'setItem', ...this.name(c), patch: { words } })
  }

  /** Takes everything that starts at or after `from` along by `by` frames on the rows that ripple, and the markers and
   *  comments from there on; or on the unlocked ones of the rows named, and those stay. What belongs together goes, or
   *  stays, together; to the right only where nothing that stays is in its way. */
  shift(from: number, by: number, named?: readonly Row[]) {
    const rows = named?.filter((r) => !r.locked) ?? this.rows.filter((r) => r.ripples)
    const odd = this.odd(from, named && rows)
    for (const row of rows) for (let i = firstFrom(row, from); i < row.cells.length; i++) row.cells[i]!.to += by
    const other = (c: Cell, back = false) => (c.to += c.start >= from !== back ? -by : by)
    for (const c of odd) other(c)
    if (by > 0)
      for (const row of new Set([...odd].map((c) => c.row))) {
        const stay = (c: Cell) => {
          other(c, true)
          odd.delete(c)
          this.stop('drifted', row)
        }
        // The items of an edit need the places they had.
        if (row.own) for (const c of row.cells) if (odd.has(c)) stay(c)
        for (let hit = true; hit; ) {
          hit = false
          let next: Cell | undefined
          for (const c of [...row.cells].reverse()) {
            if (c.start >= from === odd.has(c)) next = c
            else if (next && c.to + c.len > next.to) {
              hit = true
              stay(odd.has(c) ? c : next)
              break
            }
          }
        }
      }
    if (!named) for (const m of this.marks) if (m.at >= from) m.to += by
  }

  /** How many frames may close before `end` on a row, and the item that holds it to that. `odd`: see there. */
  private roomAt(row: Row, end: number, odd: ReadonlySet<Cell>): { room: number; by?: Cell } {
    if (row.cells.some((c) => odd.has(c))) {
      let out: { room: number; by?: Cell } = { room: Infinity }
      let before: Cell | undefined
      for (const c of row.cells) {
        if (c.start >= end === odd.has(c)) before = c
        else {
          const room = c.to - (before ? before.to + before.len : 0)
          if (room < out.room) out = { room, ...(before ? { by: before } : {}) }
        }
      }
      return out
    }
    const i = firstFrom(row, end)
    let next = row.cells[i]
    for (let j = i - 1; j >= 0; j--) {
      const c = row.cells[j]!
      if (!givesWay(c)) return next ? { room: (next.start < end ? end : next.to) - c.to - c.len, by: c } : { room: Infinity }
      next = c
    }
    return { room: row.cells[i]?.to ?? Infinity }
  }

  /** Cuts the `by` frames before `end` out of the captions of the rows that ripple: both ends go where a marker there goes. */
  private cutCaptions(end: number, by: number) {
    for (const row of this.rows) {
      if (!row.ripples) continue
      for (let i = firstFrom(row, end) - 1; i >= 0; i--) {
        const c = row.cells[i]!
        if (c.start + c.len <= end - by) break
        if (!givesWay(c)) continue
        const until = c.to + c.len - c.lost
        const to = c.start + c.len >= end ? until - by : Math.min(until, end - by)
        c.to = Math.min(c.to, end - by)
        c.lost = c.len - (to - c.to)
        c.cuts.push([end - by, end])
      }
    }
  }

  /** Closes one gap. `ends` are the frames it may end at (one, unless what leaves the gap ends on different frames), `want`
   *  how much there is to close before each. Everything from the end on moves left by one amount, at most as far as every
   *  row that ripples has room; of several ends one that parts no pair is taken where anything closes, of these the one
   *  that closes most, the earliest on a tie. Markers and comments in the frames that go (those right before the end) go
   *  to where they began, and captions lose those frames. Close the last gap first. `gone`: the frames that were taken out
   *  of a row in this gap, and where they end; frames of a picture that stay open there are told. */
  close(ends: readonly number[], want: (end: number) => number, gone: ReadonlyMap<Row, { frames: number; end: number }> = new Map()) {
    const tries = [...new Set([...ends].sort((a, b) => a - b))].map((end) => {
      const odd = this.odd(end)
      const w = want(end)
      let by = w
      let at: Row | undefined
      for (const row of this.rows) {
        if (!row.ripples) continue
        const { room } = this.roomAt(row, end, odd)
        if (room < by) {
          by = room
          at = row
        }
      }
      return { end, by, want: w, row: at, odd }
    })
    if (!tries.length) return
    const parts = (t: (typeof tries)[number]) => (t.by > 0 && t.odd.size === 0 ? 0 : 1)
    const best = tries.reduce((m, t) => (parts(t) < parts(m) || (parts(t) === parts(m) && t.by > m.by) ? t : m))
    const { end, by } = best
    let short = by < best.want ? best : undefined
    for (const [row, g] of gone) if (!short && row.kind === 'video' && by < g.frames && firstFrom(row, g.end) < row.cells.length) short = tries.find((t) => t.end === g.end)
    if (short) {
      this.stop('collision', short.row ?? [...short.odd][0]?.row)
      this.hold(short)
    }
    if (by <= 0) return
    this.cutCaptions(end, by)
    for (const m of this.marks) if (m.at < end) m.to = Math.min(m.to, end - by)
    this.shift(end, -by)
  }

  /** Notes every row that has less than `want` frames of room before `end`. */
  private hold({ end, want, odd }: { end: number; want: number; odd: ReadonlySet<Cell> }) {
    let mine: { of: (item: Item) => string | undefined; groups: Set<string | undefined> } | undefined
    for (const row of this.rows) {
      if (!row.ripples || row.own) continue
      const { room, by } = this.roomAt(row, end, odd)
      if (!by || room >= want) continue
      if (!mine) {
        const of = partnersOf(this.seq)
        mine = { of, groups: new Set(this.edited.map((c) => of(c.item))) }
      }
      const group = mine.of(by.item)
      ;(group !== undefined && mine.groups.has(group) ? this.held.linked : this.held.tracks).add(row)
    }
  }
}

/** The smallest number of tracks to go on (towards the front, or down) so that nothing is hit: every entry at `index` +
 *  that number is free, on an unlocked track or on one that is not there yet. The entries keep their shape. */
function freeShift(rows: readonly Row[], entries: readonly { index: number; start: number; len: number }[], skip: (c: Cell) => boolean = () => false): number {
  for (let up = 0; ; up++) {
    const free = entries.every(({ index, start, len }) => {
      const row = rows[index + up]
      return !row || (!row.locked && !inTheWay(row, start, len, skip))
    })
    if (free) return up
  }
}

const KINDS: readonly Kind[] = ['video', 'audio', 'caption']

// Links ------------------------------------------------------------------------------------------------------------

/** Which items belong together, over any number of links and Subject-on-top copies: a name for each such group, undefined
 *  for an item that belongs to nothing. */
function partnersOf(seq: Sequence): (item: Item) => string | undefined {
  const up = new Map<string, string>()
  const root = (k: string): string => {
    let r = k
    for (let n = up.get(r); n !== undefined; n = up.get(r)) r = n
    return r
  }
  const join = (a: string, b: string) => {
    const [x, y] = [root(a), root(b)]
    if (x !== y) up.set(x, y)
  }
  const names = new Set<string>()
  for (const t of seq.tracks)
    for (const it of t.items) {
      if (it.type !== 'clip') continue
      const own = `item ${it.id}`
      if (it.link !== undefined) join(own, `link ${it.link}`)
      if (it.linkedTo !== undefined) join(own, `item ${it.linkedTo}`)
      if (it.link !== undefined || it.linkedTo !== undefined) names.add(own)
      if (it.linkedTo !== undefined) names.add(`item ${it.linkedTo}`)
    }
  return (item) => (names.has(`item ${item.id}`) ? root(`item ${item.id}`) : undefined)
}

/** `ids` (those in the sequence, once each) followed by what belongs to them. */
function together(seq: Sequence, ids: readonly string[], link: boolean): string[] {
  const items = new Map<string, Item>()
  const byLink = new Map<string, string[]>()
  const copies = new Map<string, string[]>()
  const put = (m: Map<string, string[]>, k: string, id: string) => {
    const list = m.get(k)
    if (list) list.push(id)
    else m.set(k, [id])
  }
  for (const t of seq.tracks)
    for (const it of t.items) {
      items.set(it.id, it)
      if (it.type !== 'clip') continue
      if (it.link !== undefined) put(byLink, it.link, it.id)
      if (it.linkedTo !== undefined) put(copies, it.linkedTo, it.id)
    }
  // A Set grows while it is walked: what is added brings its own along.
  const out = new Set(ids.filter((id) => items.has(id)))
  for (const id of out) {
    const it = items.get(id)!
    if (it.type !== 'clip') continue
    if (link && it.link !== undefined) for (const x of byLink.get(it.link)!) out.add(x)
    for (const x of copies.get(id) ?? []) out.add(x)
  }
  return [...out]
}

/** `ids` with the clips linked to them (`link`) and the Subject-on-top copies of all of these. A copy does not bring its
 *  original. The given ids come first; ids that are not in the sequence are dropped. */
export function withLinked(seq: Sequence, ids: readonly string[]): string[] {
  return together(seq, ids, true)
}

/** `ids` with their Subject-on-top copies only: what every plan takes along by itself. */
export function withCopies(seq: Sequence, ids: readonly string[]): string[] {
  return together(seq, ids, false)
}

/** Links clips under one new id, whatever they were linked to before. Items that are no clips are passed over; fewer than
 *  two clips, or clips that share one link already, make no ops. */
export function linkItems(seq: Sequence, ids: readonly string[], o: Ids = {}): Plan {
  const b = new Board(seq, o.newId)
  const clips = b.pick(ids).filter((c) => c.item.type === 'clip')
  const links = new Set(clips.map((c) => (c.item as ClipItem).link))
  if (clips.length < 2 || (links.size === 1 && !links.has(undefined))) return b.plan()
  const link = b.id('l')
  for (const c of clips) b.ops.push({ op: 'setItem', ...b.name(c), patch: { link } })
  return b.plan()
}

/** Takes these clips out of their links. A clip that would be left alone in one loses it too. */
export function unlinkItems(seq: Sequence, ids: readonly string[]): Plan {
  const b = new Board(seq)
  const off = new Set(b.pick(ids).filter((c) => c.item.type === 'clip' && c.item.link !== undefined))
  const linkOf = (c: Cell) => (c.item.type === 'clip' ? c.item.link : undefined)
  const rest = new Map<string, Cell[]>()
  const touched = new Set([...off].map(linkOf))
  for (const c of b.cells.values()) {
    const link = linkOf(c)
    if (link !== undefined && touched.has(link) && !off.has(c)) rest.set(link, [...(rest.get(link) ?? []), c])
  }
  for (const cells of rest.values()) if (cells.length === 1 && !cells[0]!.row.locked) off.add(cells[0]!)
  for (const c of off) b.ops.push({ op: 'setItem', ...b.name(c), patch: { link: null } })
  return b.plan()
}

/** How many frames later clip `a` is than clip `b` of the same source would have it (negative: earlier). */
function laterBy(a: ClipItem, b: ClipItem): number {
  const [ma, mb] = [clipSpeedMap(a), clipSpeedMap(b)]
  const speed = JSON.stringify(ma?.speed ?? 1)
  if (ma && mb && ma.from === mb.from && speed === JSON.stringify(mb.speed)) return a.start - ma.cut - (b.start - mb.cut)
  // The source frames the two show at one moment, counted in frames of the timeline when both run at one speed.
  const t = Math.max(a.start, b.start)
  const at = (c: ClipItem, m: typeof ma) => (m ? keyTime(m, t - c.start) : c.in + t - c.start)
  const rate = speed === JSON.stringify(mb?.speed ?? 1) && !(ma && isKeyed(ma.speed)) ? ((ma?.speed as number | undefined) ?? 1) : ma && isReverse(ma.speed) ? -1 : 1
  return Math.round((at(b, mb) - at(a, ma)) / rate)
}

/** Frames a linked clip is out of step with its partner: positive when it is the later one, 0 in sync, without a partner
 *  or when the two show different sources (nothing says where they belong). A trim is no drift. Of several partners the
 *  one furthest off counts. `moveItems(seq, [id], { delta: -drift, trackDelta: 0 })` puts it back. */
export function drift(seq: Sequence, id: string): number {
  const clips = seq.tracks.flatMap((t) => t.items).filter((i): i is ClipItem => i.type === 'clip' && i.link !== undefined)
  const me = clips.find((c) => c.id === id)
  let most = 0
  if (me)
    for (const c of clips) {
      if (c === me || c.link !== me.link || c.asset !== me.asset) continue
      const n = laterBy(me, c)
      if (Math.abs(n) > Math.abs(most)) most = n
    }
  return most + 0
}

// Snapping ---------------------------------------------------------------------------------------------------------

/** Where an edge may catch: frame 0, every cut (of all tracks, but for the items in `exclude`), the markers, the playhead
 *  and the ends of the range. Sorted, once each. */
export function snapPoints(seq: Sequence, o: { exclude: ReadonlySet<string>; playhead?: number; range?: { in: number; out: number } | null }): number[] {
  const at = new Set([0])
  for (const t of seq.tracks)
    for (const it of t.items)
      if (!o.exclude.has(it.id)) {
        at.add(it.start)
        at.add(itemEnd(it))
      }
  for (const m of seq.markers) at.add(m.at)
  if (o.playhead !== undefined) at.add(o.playhead)
  if (o.range) at.add(o.range.in).add(o.range.out)
  return [...at].sort((a, b) => a - b)
}

/** The nearest catch for any of `edges` (where the dragged edges are now) at most `within` frames away: `delta` is what to
 *  add to them, `at` the point caught. On a tie the first edge wins, then the earlier point. */
export function snap(points: readonly number[], edges: readonly number[], within: number): { delta: number; at: number } | null {
  let best: { delta: number; at: number } | null = null
  for (const e of edges) {
    let lo = 0
    let hi = points.length
    while (lo < hi) {
      const mid = (lo + hi) >>> 1
      if (points[mid]! < e) lo = mid + 1
      else hi = mid
    }
    for (const at of [points[lo - 1], points[lo]]) {
      if (at === undefined) continue
      const d = Math.abs(at - e)
      if (d <= within && (!best || d < Math.abs(best.delta))) best = { delta: at - e, at }
    }
  }
  return best
}

// Moving -----------------------------------------------------------------------------------------------------------

/**
 * Moves items by `delta` frames and `trackDelta` tracks. `trackDelta` counts the tracks of an item's own kind in the file's
 * order: positive is towards the front for video, down for sound and captions. With `kind` only items on tracks of that
 * kind change tracks (a picture dragged up leaves its sound where it is).
 *
 * All move by one amount and stop together at frame 0 and at the last track. Where one would land on an item that stays,
 * the moved items of its kind go on together to the next tracks where all of them are free (locked ones are not), and to
 * new tracks when there are none, so what lies over what stays the same. With `keepTracks` they stay on their tracks and
 * go as far as their neighbours let them (a nudge).
 */
export function moveItems(seq: Sequence, ids: readonly string[], o: { delta: number; trackDelta: number; kind?: Kind; keepTracks?: boolean } & Ids): Plan {
  const b = new Board(seq, o.newId)
  const cells = b.pick(withCopies(seq, ids))
  if (cells.length === 0) return b.plan()
  const moved = new Set(cells)
  const first = cells.reduce((m, c) => (c.start < m.start ? c : m))
  const asked = whole(o.delta)
  let delta = Math.max(asked, -first.start)
  if (delta !== asked) b.stop('noRoom', first.row)
  const targets = new Map<Cell, { row: Row; to: number }>()
  if (o.keepTracks) {
    let at: Row | undefined
    const limit = (room: number, row: Row) => {
      if (room < Math.abs(delta)) {
        delta = Math.sign(delta) * room
        at = row
      }
    }
    for (const row of b.rows) {
      let stays: number | undefined
      const list = delta > 0 ? [...row.cells].reverse() : row.cells
      for (const c of list) {
        if (!moved.has(c)) stays = delta > 0 ? c.start : c.start + c.len
        else if (stays !== undefined) limit(delta > 0 ? stays - c.start - c.len : c.start - stays, row)
      }
    }
    if (at) b.stop('collision', at)
    for (const c of cells) targets.set(c, { row: c.row, to: c.start + delta })
    b.place(targets)
    return b.plan()
  }
  for (const kind of KINDS) {
    const rows = b.ofKind(kind)
    const mine = cells.filter((c) => c.row.kind === kind).map((c) => ({ c, index: rows.indexOf(c.row), start: c.start + delta, len: c.len }))
    if (mine.length === 0) continue
    const low = mine.reduce((m, e) => (e.index < m.index ? e : m))
    const high = mine.reduce((m, e) => (e.index > m.index ? e : m))
    const want = o.kind === undefined || o.kind === kind ? whole(o.trackDelta) : 0
    const by = clamp(want, -low.index, rows.length - 1 - high.index)
    if (by !== want) b.stop('noRoom', (want < 0 ? low : high).c.row)
    for (const e of mine) e.index += by
    const up = freeShift(rows, mine, (c) => moved.has(c))
    for (const e of mine) targets.set(e.c, { row: b.rowAt(kind, e.index + up), to: e.start })
  }
  b.place(targets)
  return b.plan()
}

/**
 * Magnetic order: takes the item out and puts it in at the cut of its track nearest to `at` (a frame of the sequence as it
 * is now, so the pointer's). The items between move by its length; gaps keep their length. Whatever moves takes its
 * linked partners and copies on other tracks along by the same frames (`linked: false`: only the copies), on their own
 * track when they are free there, else on the next free one, else on a new one. Everything else stays. The item's own
 * cuts are the nearest: no ops.
 */
export function reorderItem(seq: Sequence, id: string, at: number, o: { linked?: boolean } & Ids = {}): Plan {
  const b = new Board(seq, o.newId)
  const [me] = b.pick([id])
  if (!me) return b.plan()
  const end = me.start + me.len
  const frame = whole(at)
  let cut = Math.abs(end - frame) < Math.abs(me.start - frame) ? end : me.start
  for (const c of me.row.cells) for (const x of [c.start, c.start + c.len]) if (Math.abs(x - frame) < Math.abs(cut - frame)) cut = x
  if (cut === me.start || cut === end) return b.plan()

  const by = new Map<Cell, number>([[me, cut > end ? cut - me.len - me.start : cut - me.start]])
  for (const c of me.row.cells) {
    if (c === me) continue
    if (cut > end ? c.start >= end && c.start < cut : c.start >= cut && c.start < me.start) by.set(c, cut > end ? -me.len : me.len)
  }
  const targets = new Map<Cell, { row: Row; to: number }>()
  for (const [c, d] of by) {
    c.to = c.start + d
    targets.set(c, { row: c.row, to: c.to })
  }
  const partners: Cell[] = []
  for (const [c, d] of [...by].sort((x, y) => x[0].start - y[0].start))
    for (const pid of together(seq, [c.item.id], o.linked !== false)) {
      const p = b.cells.get(pid)!
      if (p.row === me.row || by.has(p)) continue
      if (p.row.locked) {
        b.stop('locked', p.row)
        continue
      }
      by.set(p, d)
      p.to = Math.max(0, p.start + d)
      if (p.to !== p.start + d) b.stop('noRoom', p.row)
      partners.push(p)
    }
  const order = new Map(b.rows.map((r, i) => [r, i]))
  partners.sort((x, y) => order.get(x.row)! - order.get(y.row)! || x.to - y.to)
  const taken = new Map<Row, Cell[]>([[me.row, [...targets.keys()]]])
  for (const p of partners) {
    const rows = b.ofKind(p.row.kind)
    const free = (r: Row) => !r.locked && !inTheWay(r, p.to, p.len, (c) => by.has(c)) && !(taken.get(r) ?? []).some((c) => c.to < p.to + p.len && p.to < c.to + c.len)
    const row = rows.slice(rows.indexOf(p.row)).find(free) ?? b.addRow(p.row.kind)
    taken.set(row, [...(taken.get(row) ?? []), p])
    targets.set(p, { row, to: p.to })
  }
  b.place(targets)
  return b.plan()
}

// Trims and slips --------------------------------------------------------------------------------------------------

/** The earliest frame a clip's start may be trimmed back out to: where the source begins. A clip with speed goes through
 *  its map: the start moves back `k` frames as its `speedCut` does, and is held at the last `k` whose first shown
 *  frame is still in the source (forward: >= 0; reversed: below `sourceFrames`, when known). */
export function startTrimLower(item: Item, sourceFrames?: number): number {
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
export function endTrimUpper(item: Item, sourceFrames?: number): number {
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

type Source = { sourceFrames: (asset: string) => number | undefined }

/** Far enough from frame 0 that a start trimmed back is held by its source alone (a ripple makes the room). */
const FAR = 2 ** 31

const framesOf = (item: Item, o: Source): number | undefined => (item.type === 'clip' ? o.sourceFrames(item.asset) : undefined)

/** The gaps a ripple trim makes or closes: the items one gap serves, in time order, the first of each being where it is
 *  (`at` its trimmed edge). A gap serves an item when it is at its edge or less than the item's length before it, and
 *  after the start of the item before it on the track: so a pair that has drifted has one gap, and items that come one
 *  after the other have one each. */
function gapsOf(cells: readonly Cell[], edge: 'start' | 'end'): { at: number; cells: Cell[] }[] {
  const reach = (c: Cell) => {
    const at = edge === 'start' ? c.start : c.start + c.len
    const before = edge === 'start' ? c.row.cells[c.row.cells.indexOf(c) - 1] : undefined
    return { c, at, after: Math.max(at - c.len, before ? before.start : -1) }
  }
  const out: { at: number; cells: Cell[] }[] = []
  for (const { c, at, after } of cells.map(reach).sort((a, b) => a.at - b.at)) {
    const last = out[out.length - 1]
    if (last && last.at > after) last.cells.push(c)
    else out.push({ at, cells: [c] })
  }
  return out
}

/**
 * Moves one edge of items by `delta` frames, all by the smallest amount any of them allows: the ends of the source
 * (`sourceFrames`: a clip's source length, undefined for a still), a neighbour (without ripple) and one frame are the
 * limits. A Subject-on-top copy whose edge is where its original's is comes along.
 *
 * With `ripple` everything after follows on every track that follows cuts: an end moved in pulls it up, one moved out pushes it on;
 * a start keeps the clip where it began and changes what it shows first. Items trimmed at the same time (a pair, also one
 * that has drifted) make one gap. An item spanning the gap stays; when the rest would run into it, that closes up as far as
 * it can (`collision`). Markers and comments follow as in `rippleDelete`.
 */
export function trimItems(seq: Sequence, ids: readonly string[], edge: 'start' | 'end', delta: number, o: { ripple: boolean } & Source): Plan {
  const b = new Board(seq)
  const given = new Set(ids)
  const at = (c: Cell) => (edge === 'start' ? c.start : c.start + c.len)
  const all = withCopies(seq, ids).filter((id) => {
    const c = b.cells.get(id)!
    if (given.has(id)) return true
    const original = b.cells.get((c.item as ClipItem).linkedTo!)
    return original !== undefined && at(original) === at(c)
  })
  const cells = b.pick(all)
  const asked = whole(delta)
  if (cells.length === 0 || asked === 0) return b.plan()
  let by = asked
  let held: { why: Stop['why']; row: Row } | undefined
  const limit = (room: number, why: Stop['why'], row: Row) => {
    if (Math.max(0, room) < Math.abs(by)) {
      by = Math.sign(asked) * Math.max(0, room)
      held = { why, row }
    }
  }
  for (const c of cells) {
    const { row, len } = c
    const shorter = edge === 'start' ? asked > 0 : asked < 0
    if (shorter) {
      limit(len - 1, 'noRoom', row)
      continue
    }
    const frames = framesOf(c.item, o)
    if (c.item.type === 'clip' && c.item.speed !== undefined) limit(DURATION_MAX - len, 'noRoom', row)
    if (edge === 'end') limit(endTrimUpper(c.item, frames) - at(c), 'noRoom', row)
    else if (o.ripple) limit(FAR - startTrimLower({ ...c.item, start: FAR }, frames), 'noRoom', row)
    else limit(c.start - startTrimLower(c.item, frames), 'noRoom', row)
    if (o.ripple) continue
    const i = row.cells.indexOf(c)
    const next = row.cells[i + 1]
    const before = row.cells[i - 1]
    if (edge === 'end' && next) limit(next.start - at(c), 'collision', row)
    if (edge === 'start' && before) limit(c.start - before.start - before.len, 'collision', row)
  }
  if (held) b.stop(held.why, held.row)
  if (by === 0) return b.plan()
  const n = Math.abs(by)
  if (!o.ripple) {
    for (const c of cells) b.trim(c, edge, at(c) + by)
    return b.plan()
  }
  b.edit(cells)
  const gaps = gapsOf(cells, edge)
  if (edge === 'start' ? by > 0 : by < 0) {
    const ends = gaps.map((g) => g.cells.map((c) => (edge === 'start' ? c.start + n : c.start + c.len)))
    for (const c of cells) b.trim(c, edge, at(c) + by)
    for (const g of ends.reverse()) b.close(g, () => n)
    b.settle()
    return b.plan()
  }
  // The room first, then the trims into it.
  for (const g of gaps) b.shift(g.at, n)
  b.settle()
  for (const c of cells) b.trim(c, edge, at(c) + by)
  return b.plan()
}

/** A clip slipped by `d` source frames, or null when its map cannot start there. */
function slipped(c: ClipItem, d: number): ClipItem | null {
  if (c.speed === undefined || c.speedFrom === undefined) return { ...c, in: c.in + d, out: c.out + d }
  const from = c.speedFrom + d
  if (from >= 0 && from <= FRAME_LIMIT) return withShownRange({ ...c, speedFrom: from })
  // The map of a clip cut off the front starts before its first frame, here before the source: start it at the clip's
  // first frame instead (its keys keep their frames of the timeline).
  if (from > FRAME_LIMIT || isReverse(c.speed) || c.in + d < 0) return null
  const cut = c.speedCut ?? 0
  const { speedCut: _cut, ...rest } = c
  const speed = isKeyed(c.speed) ? { keys: c.speed.keys.map((k) => ({ ...k, f: k.f - cut })) } : c.speed
  return withShownRange({ ...rest, speed, speedFrom: c.in + d })
}

/**
 * Changes what items show without moving them: `delta` source frames later (positive) or earlier, all by the smallest
 * amount any of them allows. For clips with a source length (`sourceFrames`) and scenes (their `in`); stills, captions,
 * blurs and nested sequences have nothing to slip and are passed over. Keys are on source frames, so they go with the
 * footage.
 */
export function slipItems(seq: Sequence, ids: readonly string[], delta: number, o: Source): Plan {
  const b = new Board(seq)
  const cells = b.pick(withCopies(seq, ids)).filter(({ item }) => item.type === 'scene' || framesOf(item, o) !== undefined)
  const asked = whole(delta)
  let by = asked
  let held: Row | undefined
  const limit = (room: number, row: Row) => {
    if (Math.max(0, room) < Math.abs(by)) {
      by = Math.sign(asked) * Math.max(0, room)
      held = row
    }
  }
  for (const { item, row } of cells) {
    if (item.type === 'scene') {
      if (asked < 0) limit(item.in ?? 0, row)
    } else if (item.type === 'clip') {
      limit(asked < 0 ? item.in : framesOf(item, o)! - item.out, row)
      if (item.speedFrom !== undefined && by !== 0 && slipped(item, by) === null) limit(asked < 0 ? item.speedFrom : FRAME_LIMIT - item.speedFrom, row)
    }
  }
  if (held) b.stop('noRoom', held)
  if (by === 0) return b.plan()
  for (const c of cells) {
    if (c.item.type === 'scene') b.ops.push({ op: 'setItem', ...b.name(c), patch: { in: (c.item.in ?? 0) + by } })
    if (c.item.type !== 'clip') continue
    const next = slipped(c.item, by)
    if (!next) continue
    const patch = { asset: next.asset, in: next.in, out: next.out }
    if (next.speedFrom === undefined) b.ops.push({ op: 'setItem', ...b.name(c), patch })
    else {
      const map = next.speedCut === c.item.speedCut ? {} : { speed: next.speed, speedCut: null }
      b.ops.push({ op: 'setItem', ...b.name(c), patch: { ...patch, speedFrom: next.speedFrom, ...map } })
    }
  }
  return b.plan()
}

// Ripple -----------------------------------------------------------------------------------------------------------

/**
 * Deletes items (with their copies) and closes the gaps: everything at or after a gap's end moves left on every track
 * that follows cuts by one amount. Deleted items that overlap or touch in time leave one gap, others one each. An item spanning a gap
 * stays, and when the rest would run into it, that closes up as far as it can (`collision`, with all that holds it up in
 * `held`); captions lose the frames that close instead. Items that end on different
 * frames (a drifted pair, a J cut) leave a gap that can be taken to end at any of them: at one where no pair that stays is
 * cut in two, of these where most closes, the earliest on a tie. Markers and comments from the gap's end on move by the same amount, whatever is locked; one in the
 * closed part goes to its start.
 */
export function rippleDelete(seq: Sequence, ids: readonly string[]): Plan {
  const b = new Board(seq)
  const cells = b.pick(withCopies(seq, ids))
  const gaps: { start: number; end: number; ends: number[]; gone: Map<Row, { frames: number; end: number }> }[] = []
  for (const c of [...cells].sort((x, y) => x.start - y.start)) {
    const end = c.start + c.len
    let last = gaps[gaps.length - 1]
    if (last && c.start <= last.end) {
      last.end = Math.max(last.end, end)
      last.ends.push(end)
    } else gaps.push((last = { start: c.start, end, ends: [end], gone: new Map() }))
    last.gone.set(c.row, { frames: (last.gone.get(c.row)?.frames ?? 0) + c.len, end })
  }
  b.edit(cells)
  for (const c of cells) b.remove(c)
  for (const g of gaps.reverse()) b.close(g.ends, (end) => end - g.start, g.gone)
  b.settle()
  return b.plan()
}

/** Closes the empty place at frame `at` of a track, as a ripple over it and every track that follows cuts, markers and
 *  comments too. No ops when an item is there or none follows. */
export function closeGap(seq: Sequence, track: string, at: number): Plan {
  const b = new Board(seq)
  const row = b.rows.find((r) => r.id === track)
  if (!row) return b.plan()
  if (row.locked) {
    b.stop('locked', row)
    return b.plan()
  }
  const i = firstFrom(row, whole(at) + 1)
  const next = row.cells[i]
  const before = row.cells[i - 1]
  const start = before ? before.start + before.len : 0
  if (!next || start > whole(at)) return b.plan()
  row.ripples = row.own = true
  b.close([next.start], (end) => end - start)
  b.settle()
  return b.plan()
}

/** Takes a sequence to where a ripple would have left it (`target`), after one that got less far: the same items on the same
 *  tracks, moved, and captions cut to another length or gone, or back. */
export function rippleOn(seq: Sequence, target: Sequence): Plan {
  const b = new Board(seq)
  const items = new Map(target.tracks.flatMap((t) => t.items).map((i) => [i.id, i]))
  for (const c of [...b.cells.values()]) {
    const i = items.get(c.item.id)
    if (i) [c.to, c.lost] = [i.start, c.len - (itemEnd(i) - i.start)]
    else b.remove(c)
  }
  const marks = new Map([...target.markers, ...target.comments].map((m) => [m.id, m.at]))
  for (const m of b.marks) m.to = marks.get(m.id) ?? m.at
  b.settle(true)
  for (const c of [...b.cells.values()]) if (c.lost < 0) b.trim(c, 'end', c.start + c.len - c.lost)
  for (const c of b.cells.values()) {
    const i = items.get(c.item.id)
    if (i?.type === 'caption' && i.words && c.item.type === 'caption' && JSON.stringify(i.words) !== JSON.stringify(c.item.words)) b.words(c, i.words)
  }
  for (const row of b.rows)
    for (const { version: _version, ...i } of target.tracks.find((t) => t.id === row.id)?.items ?? []) if (i.type === 'caption' && !b.cells.has(i.id)) b.add(row, i)
  return b.plan()
}

/** Opens `length` empty frames at `at`: everything that starts there or later moves right on every track that
 *  follows cuts (and on the track `on`, which the edit is made on, unless it is locked), and the markers and comments with it; or on `tracks` only, and those stay. An item spanning `at` stays whole where it is. */
export function insertGap(seq: Sequence, at: number, length: number, o: { tracks?: readonly string[]; on?: string } = {}): Plan {
  const b = new Board(seq)
  const n = whole(length)
  if (n <= 0) return b.plan()
  for (const r of b.rows) if (!r.locked && r.id === o.on) r.ripples = r.own = true
  const rows = o.tracks && b.rows.filter((r) => o.tracks!.includes(r.id))
  for (const r of rows ?? []) if (r.locked) b.stop('locked', r)
  b.shift(whole(at), n, rows)
  b.settle(rows !== undefined)
  return b.plan()
}

// Copies ----------------------------------------------------------------------------------------------------------

type Bare = Item extends infer T ? (T extends unknown ? Omit<T, 'id' | 'version' | 'start'> : never) : never

/** Copied items as plain data (JSON): `at` counts from the first one's start, `row` is the track's index among those of
 *  its kind, `id` the item it was copied from. */
export type Clipboard = { length: number; items: { id: string; kind: Kind; row: number; at: number; item: Bare }[] }

/** Copies items with their Subject-on-top copies, in the sequence's order. Items on locked tracks can be copied. */
export function copyItems(seq: Sequence, ids: readonly string[]): Clipboard {
  const want = new Set(withCopies(seq, ids))
  const items: Clipboard['items'] = []
  let end = 0
  const rows: Record<Kind, number> = { video: 0, audio: 0, caption: 0 }
  for (const t of seq.tracks) {
    const row = rows[t.kind]++
    for (const it of t.items) {
      if (!want.has(it.id)) continue
      const { id, version: _version, start, ...item } = structuredClone(it)
      items.push({ id, kind: t.kind, row, at: start, item })
      end = Math.max(end, itemEnd(it))
    }
  }
  const first = items.reduce((m, i) => Math.min(m, i.at), Infinity)
  for (const i of items) i.at -= first
  return { length: items.length ? end - first : 0, items }
}

/**
 * Puts a clipboard's items in with the first one at `at`, on the tracks they were copied from. Where they would land on
 * others, those of a kind go on together to the next tracks where all are free, or to new ones. Links and `linkedTo`
 * among the copied items are tied anew between the new ones, transitions too; one whose other end was not copied is
 * dropped. `created`
 * holds the new ids in the clipboard's order. The ids are made in this order: items, links, tracks.
 */
export function pasteItems(seq: Sequence, clip: Clipboard, at: number, o: Ids = {}): Plan & { created: string[] } {
  const b = new Board(seq, o.newId)
  const start = Math.max(0, whole(at))
  const ids = new Map(clip.items.map((i) => [i.id, b.id('i')]))
  const linkOf = (i: Clipboard['items'][number]) => (i.item.type === 'clip' ? i.item.link : undefined)
  const members = new Map<string, number>()
  for (const i of clip.items) if (linkOf(i) !== undefined) members.set(linkOf(i)!, (members.get(linkOf(i)!) ?? 0) + 1)
  const links = new Map<string, string>()
  for (const [link, n] of members) if (n > 1) links.set(link, b.id('l'))
  const rows = new Map<Clipboard['items'][number], Row>()
  for (const kind of KINDS) {
    const mine = clip.items.filter((i) => i.kind === kind)
    if (mine.length === 0) continue
    const there = b.ofKind(kind)
    const low = Math.min(...mine.map((i) => i.row))
    const high = Math.max(...mine.map((i) => i.row))
    // A sequence with fewer tracks: down onto those there are, as far as the shape allows.
    const by = clamp(there.length - 1 - high, -low, 0)
    const entries = mine.map((i) => ({ index: i.row + by, start: start + i.at, len: itemEnd({ ...i.item, id: i.id, version: 1, start: 0 } as Item) }))
    const up = freeShift(there, entries)
    mine.forEach((i, n) => rows.set(i, b.rowAt(kind, entries[n]!.index + up)))
  }
  for (const i of clip.items) {
    const item = { ...structuredClone(i.item), id: ids.get(i.id)!, start: start + i.at } as NewItem & { id: string }
    if (item.type === 'clip') {
      const link = links.get(item.link ?? '')
      const original = ids.get(item.linkedTo ?? '')
      if (link !== undefined) item.link = link
      else delete item.link
      if (original !== undefined) item.linkedTo = original
      else delete item.linkedTo
    }
    if ((item.type === 'clip' || item.type === 'scene') && item.transition !== undefined) {
      const to = ids.get(item.transition.to)
      if (to !== undefined) item.transition = { ...item.transition, to }
      else delete item.transition
    }
    b.add(rows.get(i)!, item)
  }
  return { ...b.plan(), created: [...ids.values()] }
}

/** Copies items to right after the last of them ends, as a paste there: nothing makes way. */
export function duplicateItems(seq: Sequence, ids: readonly string[], o: Ids = {}): Plan & { created: string[] } {
  const clip = copyItems(seq, ids)
  const first = clip.items[0]
  if (!first) return { ops: [], created: [] }
  const from = seq.tracks.flatMap((t) => t.items).find((i) => i.id === first.id)!.start - first.at
  return pasteItems(seq, clip, from + clip.length, o)
}

/**
 * Takes the sound of clips on video tracks out onto sound tracks: the clip gets `audio: false`, and a clip of its own
 * with the same source range, speed, volume, sound settings, marked beats and fades (and crossfade, when both clips of a
 * cut are taken) goes on the first sound track that is free there (not a locked or a muted one, where it would fall
 * silent, and one on solo only if the picture's is), else on a new one. Both get one new `link`. `hasAudio` says whether an asset is a
 * video with sound; clips without, and those whose sound is out already, are passed over. `created` holds the new clips in
 * the sequence's order. The ids are made in this order, clip by clip: link, item, track.
 */
export function detachAudio(seq: Sequence, ids: readonly string[], hasAudio: (asset: string) => boolean, o: Ids = {}): Plan & { created: string[] } {
  const b = new Board(seq, o.newId)
  const created: string[] = []
  const soundOf = new Map<string, Cell>()
  for (const c of b.pick(ids)) {
    const it = c.item
    if (it.type !== 'clip' || c.row.kind !== 'video' || it.audio === false || !hasAudio(it.asset)) continue
    const link = b.id('l')
    const id = b.id('i')
    b.ops.push({ op: 'setItem', ...b.name(c), patch: { audio: false, link } })
    const row = b.ofKind('audio').find((r) => !r.locked && !r.muted && r.solo === c.row.solo && !inTheWay(r, c.start, c.len, () => false)) ?? b.addRow('audio', c.row.solo)
    const speed = it.speed === undefined ? {} : { speed: it.speed, speedFrom: it.speedFrom, ...(it.speedCut === undefined ? {} : { speedCut: it.speedCut }), duration: it.duration }
    b.add(row, { id, type: 'clip', start: it.start, asset: it.asset, in: it.in, out: it.out, ...speed, volumeDb: it.volumeDb, transform: { ...DEFAULT_TRANSFORM }, link, ...(it.sound === undefined ? {} : { sound: it.sound }), ...(it.beats === undefined ? {} : { beats: it.beats }), ...(it.fadeIn === undefined ? {} : { fadeIn: it.fadeIn }), ...(it.fadeOut === undefined ? {} : { fadeOut: it.fadeOut }), ...(it.soundFadeIn === undefined ? {} : { soundFadeIn: it.soundFadeIn }), ...(it.soundFadeOut === undefined ? {} : { soundFadeOut: it.soundFadeOut }) })
    created.push(id)
    soundOf.set(it.id, b.cells.get(id)!)
  }
  for (const [id, from] of soundOf) {
    const t = (b.cells.get(id)!.item as ClipItem).transition
    const to = t && t.sound !== false ? soundOf.get(t.to) : undefined
    if (t && to && to.row === from.row && to.start === from.start + from.len)
      b.ops.push({ op: 'setItem', ...b.name(from), patch: { transition: { to: to.item.id, kind: 'dissolve', length: t.length, ...(t.align ? { align: t.align } : {}) } } })
  }
  return { ...b.plan(), created }
}

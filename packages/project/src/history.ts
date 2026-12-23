// Edit history, agent runs and per-run undo. Pure and browser-safe: imports only ./ops and ./schema.
import { applyOps, inversePhase, type Actor, type Op, type OpState, type RestoreEntry } from './ops.js'
import { newId, type Item } from './schema.js'

export type UndoTarget = { runId: string } | { entryId: string }

/** The name OVS's own edits carry (an agent's, as actors go): a preview is ready, a comment was sent. */
const OWN_NAME = 'ovs-core'

export type Entry = {
  id: string
  actor: Actor
  runId: string | null
  description: string
  ops: Op[]
  inverse: Op[]
  /** itemId → version after this entry (from applyOps). */
  touched: Record<string, number>
  at: string
  undone: boolean
  /** Set on the entry that records an undo: what it undid. */
  undoOf?: UndoTarget
}

/** An entry without its ops (I6): what lists and the UI need. */
export type EntrySummary = Omit<Entry, 'ops' | 'inverse' | 'touched'>

export type Run = { id: string; actor: Actor; description: string; startedAt: string; endedAt: string | null }

/**
 * One line of the append-only history log (I6, history/history.jsonl): a new entry, a run's current state (the
 * latest line for a run id wins), or entries marked undone.
 */
export type HistoryRecord = { t: 'entry'; entry: Entry } | { t: 'run'; run: Run } | { t: 'undone'; ids: string[] }

export function summarize(e: Entry): EntrySummary {
  const { ops: _o, inverse: _i, touched: _t, ...rest } = e
  return structuredClone(rest)
}

export type UndoPlan = { ops: Op[]; conflicts: string[] }

type PinOp = Extract<Op, { op: `${'set' | 'remove'}${'Look' | 'Technique' | 'Style'}Pin` }>
const isPin = (op: Op): op is PinOp => /^(set|remove)(Look|Technique|Style)Pin$/.test(op.op)
/** The pin an op sets or removes; a project has one style. */
const pinOf = (op: PinOp): string => ('look' in op ? `look:${op.look}` : 'technique' in op ? `technique:${op.technique}` : 'style')

/** The file lengths a `setProject` puts back with a frame rate, as `asset:<id>:durationFrames`. */
const lengths = (op: Op): string[] => (op.op === 'setProject' ? Object.keys(op.durations ?? {}).map((id) => `asset:${id}:durationFrames`) : [])

/** What an `editBins` changes: folders as `bin:<id>`, the files whose folder it sets as `filed:<asset>`. */
const filed = (op: Op): string[] =>
  op.op === 'editBins' ? [...(op.removed ?? []).map((id) => `bin:${id}`), ...(op.bins ?? []).map((b) => `bin:${b.id}`), ...(op.put ?? []).map((p) => `filed:${p.asset}`)] : []

/** What the target did to one item, merged over all its entries (oldest first). */
type ItemTrail = {
  sequence: string
  /** State before the target's first touch; null = the target created the item. */
  first: { track: string; item: Item } | null
  /** Version after the target's last touch; undefined = the target's last touch deleted it. */
  last: number | undefined
  /** Highest version the item ever had inside the target (keeps re-created items monotonic, R14). */
  maxVersion: number
  /** Index in the history of the target's first entry touching the item. */
  firstIndex: number
  /** Someone outside the target wrote the item after the target first touched it. */
  interfered: boolean
}

/** Item ids an entry wrote: its `touched` plus every id its inverse restores (covers deletes). */
function idsWritten(e: Entry): string[] {
  const ids = Object.keys(e.touched)
  for (const op of e.inverse) if (op.op === 'restoreItems') for (const r of op.items) ids.push(r.id)
  return ids
}

/** The version an entry found an item at (its inverse's `put`), or undefined when it made the item. */
function foundVersion(e: Entry, id: string): number | undefined {
  for (const op of e.inverse) if (op.op === 'restoreItems') for (const r of op.items) if (r.id === id) return r.put?.item.version
  return undefined
}

export class History {
  private readonly list: Entry[]
  private readonly runList: Run[]
  private readonly byId = new Map<string, Entry>()
  /** Changes not yet handed out by drain() (the persistence log). */
  private log: HistoryRecord[] = []

  constructor(entries: Entry[] = [], runs: Run[] = []) {
    this.list = structuredClone(entries)
    this.runList = structuredClone(runs)
    for (const e of this.list) this.byId.set(e.id, e)
  }

  /** Rebuilds a history from its log lines (later lines win). */
  static fromRecords(records: Iterable<HistoryRecord>): History {
    const h = new History()
    const runs = new Map<string, Run>()
    for (const r of records) {
      if (r.t === 'entry') {
        if (h.byId.has(r.entry.id)) continue
        h.list.push(r.entry)
        h.byId.set(r.entry.id, r.entry)
      } else if (r.t === 'run') runs.set(r.run.id, r.run)
      else for (const id of r.ids) {
        const e = h.byId.get(id)
        if (e) e.undone = true
      }
    }
    h.runList.push(...runs.values())
    return h
  }

  /** Every line needed to rebuild this history from scratch (runs first). */
  snapshotRecords(): HistoryRecord[] {
    return [...this.runList.map((run): HistoryRecord => ({ t: 'run', run: structuredClone(run) })), ...this.list.map((entry): HistoryRecord => ({ t: 'entry', entry: structuredClone(entry) }))]
  }

  /** The changes since the last drain, oldest first, for an append-only log. */
  drain(): HistoryRecord[] {
    const out = this.log
    this.log = []
    return out
  }

  beginRun(actor: Actor, description: string): Run {
    const run: Run = { id: newId('r'), actor: { ...actor }, description, startedAt: new Date().toISOString(), endedAt: null }
    this.runList.push(run)
    this.log.push({ t: 'run', run: { ...run } })
    return { ...run }
  }

  endRun(runId: string): void {
    const run = this.runList.find((r) => r.id === runId)
    if (!run) throw new Error(`run ${runId} not found`)
    if (run.endedAt === null) {
      run.endedAt = new Date().toISOString()
      this.log.push({ t: 'run', run: { ...run } })
    }
  }

  /** Records an applied batch. An undo is recorded like any other edit (description `Undo: …`, `undoOf` set). */
  record(entry: Omit<Entry, 'id' | 'at' | 'undone'>): Entry {
    if (entry.runId !== null && !this.runList.some((r) => r.id === entry.runId)) throw new Error(`run ${entry.runId} not found`)
    const e: Entry = { ...structuredClone(entry), id: newId('h'), at: new Date().toISOString(), undone: false }
    this.list.push(e)
    this.byId.set(e.id, e)
    this.log.push({ t: 'entry', entry: structuredClone(e) })
    return structuredClone(e)
  }

  entries(): Entry[] {
    return structuredClone(this.list)
  }

  /** All entries without their ops (cheap; I6). */
  summaries(): EntrySummary[] {
    return this.list.map(summarize)
  }

  /** One entry by id (a copy), or undefined. */
  entry(id: string): Entry | undefined {
    const e = this.byId.get(id)
    return e && structuredClone(e)
  }

  runs(): Run[] {
    return structuredClone(this.runList)
  }

  /**
   * Ops that undo the target as one unit, merged per item over all the target's entries: each item
   * goes back to the state before the target first touched it (`put`, absent = delete), guarded by
   * `expect` = the newest version the target left it at, in ONE atomic restoreItems. Versions only
   * climb, so replaying each entry's inverse in turn would fail; merging avoids that.
   *
   * Entries already undone count as part of the target together with the entries that undid them:
   * their item versions are "ours", while their non-item effects cancel out and are skipped.
   *
   * An item is a conflict (dropped from the plan, listed in `conflicts`) when someone else wrote it
   * after the target first touched it: another history entry wrote that id (between or after the
   * target's entries), an entry of the target found it at a version its previous entry did not
   * leave, its current version differs from the newest the target recorded (or it is gone), or the
   * target deleted it and the id exists again.
   *
   * With `state` (the current project), non-item effects are guarded too (R35, see guardNonItem).
   */
  undoPlan(target: UndoTarget, currentVersions: (itemId: string) => number | undefined, state?: OpState): UndoPlan {
    const own = this.targetEntries(target)
    if (own.every((e) => e.undone)) return { ops: [], conflicts: [] }
    const undoneIds = new Set(own.filter((e) => e.undone).map((e) => e.id))
    const undoers = this.list.filter((e) => e.undoOf !== undefined && this.undoesAny(e.undoOf, undoneIds))
    const chain = [...own, ...undoers].sort((a, b) => this.list.indexOf(a) - this.list.indexOf(b))

    // Items, oldest first.
    const trails = new Map<string, ItemTrail>()
    for (const e of chain) {
      const index = this.list.indexOf(e)
      for (const op of e.inverse) {
        if (op.op !== 'restoreItems') continue
        for (const r of op.items) {
          const last = e.touched[r.id]
          let t = trails.get(r.id)
          if (!t) {
            t = { sequence: r.sequence, first: r.put ? structuredClone(r.put) : null, last, maxVersion: 0, firstIndex: index, interfered: false }
            trails.set(r.id, t)
          } else if (t.last === undefined ? r.put !== undefined : r.put?.item.version !== t.last) {
            // This entry found the item in a state the target's previous entry did not leave it in:
            // someone else wrote it in between (even if that write is not in this history).
            t.interfered = true
          }
          t.last = last
          t.maxVersion = Math.max(t.maxVersion, r.put?.item.version ?? 0, last ?? 0)
        }
      }
    }

    // Any other entry that wrote the item after the target first touched it is someone else's edit,
    // even if versions happen to line up again (an id deleted and re-added restarts at version 1).
    // Except a cancelled pair: an edit E that is undone together with the entry U that undid it (Ctrl+Z twice on one
    // clip), when E found the item where we expect it and U put it back at the version E left (or, when E deleted it,
    // brought it back). Pairs nest (E2, E3, U3, U2); the version we expect moves on to the version U left. An undo that
    // was undone (a redo) has closed its pair; the redo is a pair with what undid it, or an edit in effect.
    const inChain = new Set(chain)
    const from = Math.min(...[...trails.values()].map((t) => t.firstIndex))
    const pairs = new Map<string, { cur: number | undefined; open: { undoer: Entry }[] }>()
    for (let i = from + 1; i < this.list.length; i++) {
      const e = this.list[i]!
      if (inChain.has(e)) continue
      for (const id of new Set(idsWritten(e))) {
        const t = trails.get(id)
        if (!t || i <= t.firstIndex || t.interfered) continue
        let p = pairs.get(id)
        if (!p) pairs.set(id, (p = { cur: t.last, open: [] }))
        const found = foundVersion(e, id)
        const left = e.touched[id]
        const ok = found === p.cur
        t.maxVersion = Math.max(t.maxVersion, left ?? 0)
        const top = p.open.at(-1)
        const undoer = e.undone ? this.undoerOf(e, i) : undefined
        if (ok && top && top.undoer === e) {
          while (p.open.at(-1)?.undoer === e) p.open.pop()
          if (p.open.some((o) => o.undoer === e)) t.interfered = true
          p.cur = left
        } else if (ok && undoer) {
          p.open.push({ undoer })
          p.cur = left
        } else t.interfered = true
      }
    }
    for (const [id, p] of pairs) {
      const t = trails.get(id)!
      if (p.open.length) t.interfered = true
      if (t.interfered) continue
      t.last = p.cur
      t.maxVersion = Math.max(t.maxVersion, p.cur ?? 0)
    }

    const items: RestoreEntry[] = []
    const conflicts: string[] = []
    for (const [id, t] of trails) {
      const now = currentVersions(id)
      if (t.interfered) {
        conflicts.push(id)
        continue
      }
      if (t.last !== undefined) {
        if (now !== t.last) {
          conflicts.push(id)
          continue
        }
        const e: RestoreEntry = { sequence: t.sequence, id, expect: t.last }
        if (t.first) e.put = t.first
        items.push(e)
      } else if (t.first) {
        if (now !== undefined) {
          conflicts.push(id)
          continue
        }
        // Re-created at maxVersion + 1, above any version the id had before (R14, R17).
        items.push({ sequence: t.sequence, id, put: { track: t.first.track, item: { ...t.first.item, version: t.maxVersion } } })
      }
      // else: created and deleted inside the target; nothing to undo.
    }

    // Non-item ops of entries still in effect, newest entry first (each inverse is already reversed).
    const before: Op[] = []
    const after: Op[] = []
    for (const e of [...own].reverse()) {
      if (e.undone) continue
      for (const op of e.inverse) {
        if (op.op === 'restoreItems') continue
        ;(inversePhase(op) === 'after' ? after : before).push(structuredClone(op))
      }
    }
    const restore: Op | null = items.length ? { op: 'restoreItems', items } : null
    if (!state) return { ops: restore ? [...before, restore, ...after] : [...before, ...after], conflicts }
    return this.guardNonItem(own, inChain, before, restore, after, conflicts, state)
  }

  /**
   * R35: a non-item inverse whose target changed since the target's entries is a conflict, listed as
   * `<kind>:<id>` and left out of the plan (so `force` skips it instead of failing the whole undo):
   *  - a field of a comment, track or marker, or a track's place, that an entry outside the target set afterwards (the
   *    agent resolved the comment, Send to agent marked it sent); and removing one of which it set anything (a track's
   *    height and place aside);
   *  - a field of a file's entry (a relink, a mark), a pin, a folder or the folder a file is in, that one set afterwards;
   *  - a sequence in which an entry outside the target edited anything afterwards;
   *  - a track the target added that still has items: removing it would delete them;
   *  - any inverse that no longer applies to the current state once the items are restored (an asset still used by an
   *    item, an id that exists again, ...). Checked by applying the plan op by op to a scratch copy of `state`.
   * Edits undone since do not count (`foreignEntries`). An item whose track is gone is a conflict too (its id).
   */
  private guardNonItem(own: Entry[], inChain: Set<Entry>, before: Op[], restore: Op | null, after: Op[], conflicts: string[], state: OpState): UndoPlan {
    const live = own.filter((e) => !e.undone)
    const from = live.length ? Math.min(...live.map((e) => this.list.indexOf(e))) : this.list.length
    const label = (op: Op): string => {
      switch (op.op) {
        case 'setComment':
        case 'removeComment':
          return `comment:${op.comment}`
        case 'addComment':
          return `comment:${op.comment.id ?? '?'}`
        case 'addTrack':
          return `track:${op.id ?? '?'}`
        case 'removeTrack':
        case 'setTrack':
        case 'moveTrack':
          return `track:${op.track}`
        case 'setMaster':
          return `master:${op.sequence}`
        case 'setLoudness':
          return 'loudness'
        case 'addMarker':
          return `marker:${op.marker.id ?? '?'}`
        case 'removeMarker':
        case 'setMarker':
          return `marker:${op.marker}`
        case 'addSequence':
          return `sequence:${op.sequence.id}`
        case 'removeSequence':
        case 'setSequence':
          return `sequence:${op.sequence}`
        case 'addAsset':
          return `asset:${op.asset.id}`
        case 'removeAsset':
        case 'setAsset':
          return `asset:${op.asset}`
        case 'setLookPin':
        case 'removeLookPin':
          return `look:${op.look}`
        case 'setTechniquePin':
        case 'removeTechniquePin':
          return `technique:${op.technique}`
        case 'setStylePin':
          return `style:${op.style}`
        case 'removeStylePin':
          return 'style'
        case 'editBins':
          return 'folders'
        case 'setProject':
          return 'project'
        default:
          return op.op
      }
    }
    // What those entries wrote: `<kind>:<id>`, and `<kind>:<id>:<field>` for the fields of tracks, markers and comments.
    const foreign = new Set<string>()
    for (const e of this.foreignEntries(from, inChain)) {
      for (const op of e.ops) {
        if (op.op === 'removeComment') foreign.add(`comment:${op.comment}`)
        else if (op.op === 'addComment' && op.comment.id) foreign.add(`comment:${op.comment.id}`)
        else if (op.op === 'moveTrack') foreign.add(`track:${op.track}:index`)
        else if (op.op === 'setMaster') foreign.add(`master:${op.sequence}`)
        else if (op.op === 'setLoudness') foreign.add('loudness')
        // What OVS notes of a file by itself (its preview is ready, it is missing) is nobody's edit.
        else if (op.op === 'setAsset' && e.actor.name !== OWN_NAME) {
          foreign.add(label(op))
          for (const k of Object.keys(op.patch)) foreign.add(`${label(op)}:${k}`)
        }
        else if (isPin(op)) foreign.add(pinOf(op))
        // Its inverse names the files that were in a folder it removed.
        else if (op.op === 'editBins') for (const o of [op, ...e.inverse]) for (const k of filed(o)) foreign.add(k)
        else if (op.op === 'setProject' || op.op === 'setSequence') {
          for (const k of Object.keys(op.patch)) foreign.add(`${label(op)}:${k}`)
          // A frame rate counts the files' lengths again.
          for (const i of e.inverse) for (const k of lengths(i)) foreign.add(k)
          // A size takes the looks of caption tracks along, and that of nested sequences: its inverse says which.
          for (const i of e.inverse) if (i.op === 'setTrack' || i.op === 'setSequence') for (const k of Object.keys(i.patch)) foreign.add(`${label(i)}:${k}`)
        }
        else if (op.op === 'setTrack' || op.op === 'setMarker' || op.op === 'setComment') {
          const id = op.op === 'setTrack' ? `track:${op.track}` : op.op === 'setMarker' ? `marker:${op.marker}` : `comment:${op.comment}`
          for (const k of Object.keys(op.patch)) {
            foreign.add(`${id}:${k}`)
            if (k !== 'height') foreign.add(id)
          }
        }
        if (op.op === 'restoreItems') for (const r of op.items) foreign.add(`sequence:${r.sequence}`)
        else if ('sequence' in op && typeof op.sequence === 'string') foreign.add(`sequence:${op.sequence}`)
      }
    }
    const changedSince = (op: Op): boolean => {
      switch (op.op) {
        case 'removeComment':
        case 'removeSequence':
        case 'removeTrack':
        case 'removeMarker':
        case 'removeAsset':
        case 'setMaster':
        case 'setLoudness':
          return foreign.has(label(op))
        case 'setProject':
        case 'setSequence':
        case 'setTrack':
        case 'setMarker':
        case 'setComment':
        case 'setAsset':
          return Object.keys(op.patch).some((k) => foreign.has(`${label(op)}:${k}`)) || lengths(op).some((k) => foreign.has(k))
        case 'setLookPin':
        case 'removeLookPin':
        case 'setTechniquePin':
        case 'removeTechniquePin':
        case 'setStylePin':
        case 'removeStylePin':
          return foreign.has(pinOf(op))
        case 'editBins': {
          // A folder that goes takes along what was put in it since.
          const held = (op.removed ?? []).flatMap((id) => state.project.bins?.find((b) => b.id === id)?.assets ?? [])
          return [...filed(op), ...held.map((a) => `filed:${a}`)].some((k) => foreign.has(k))
        }
        case 'moveTrack':
          return foreign.has(`${label(op)}:index`)
        default:
          return false
      }
    }

    const SIM: Actor = { kind: 'human', name: '' }
    let cur = state
    let simulate = true
    const keep = (list: Op[]): Op[] =>
      list.filter((op) => {
        let ok = !changedSince(op)
        if (ok && simulate && op.op === 'removeTrack') ok = !cur.sequences.get(op.sequence)?.tracks.find((t) => t.id === op.track)?.items.length
        if (ok && simulate) {
          const r = applyOps(cur, [op], SIM, new Map())
          if (r.ok) cur = r.state
          else ok = false
        }
        if (!ok) conflicts.push(label(op))
        return ok
      })
    const b = keep(before)
    if (restore?.op === 'restoreItems') {
      const items = restore.items.filter((r) => {
        const ok = r.put === undefined || cur.sequences.get(r.sequence)?.tracks.some((t) => t.id === r.put!.track)
        if (!ok) conflicts.push(r.id)
        return ok
      })
      restore = items.length ? { op: 'restoreItems', items } : null
    }
    if (restore) {
      const r = applyOps(cur, [restore], SIM, new Map())
      // If the items cannot be restored the real apply reports that; the after-phase cannot be judged then.
      if (r.ok) cur = r.state
      else simulate = false
    }
    const a = keep(after)
    return { ops: restore ? [...b, restore, ...a] : [...b, ...a], conflicts }
  }

  /** Marks the target's entries undone; returns the summaries of the entries that changed. */
  markUndone(target: UndoTarget): EntrySummary[] {
    const changed = this.targetEntries(target).filter((e) => !e.undone)
    for (const e of changed) e.undone = true
    if (changed.length) this.log.push({ t: 'undone', ids: changed.map((e) => e.id) })
    return changed.map(summarize)
  }

  toJSON(): { entries: Entry[]; runs: Run[] } {
    return { entries: this.entries(), runs: this.runs() }
  }

  /** The live entries of a target, oldest first. */
  private targetEntries(target: UndoTarget): Entry[] {
    if ('runId' in target) {
      if (!this.runList.some((r) => r.id === target.runId)) throw new Error(`run ${target.runId} not found`)
      return this.list.filter((e) => e.runId === target.runId)
    }
    const e = this.byId.get(target.entryId)
    if (!e) throw new Error(`entry ${target.entryId} not found`)
    return [e]
  }

  /** The entry that undid `e` (at `index`): the first later entry whose `undoOf` covers it. */
  private undoerOf(e: Entry, index: number): Entry | undefined {
    for (let i = index + 1; i < this.list.length; i++) {
      const u = this.list[i]!.undoOf
      if (u && ('entryId' in u ? u.entryId === e.id : e.runId === u.runId)) return this.list[i]
    }
    return undefined
  }

  /**
   * The entries after index `from`, outside the target's chain, whose edits are in effect: an edit undone since and the
   * undo that took it back cancel out (Ctrl+Z twice on one track is not someone else's edit), unless that undo was
   * itself undone.
   */
  private foreignEntries(from: number, inChain: Set<Entry>): Entry[] {
    const inEffect = (i: number): boolean => {
      const e = this.list[i]!
      if (!e.undone) return true
      const u = this.undoerOf(e, i)
      return u === undefined || !inEffect(this.list.indexOf(u))
    }
    const later = new Set(this.list.slice(from + 1).filter((e) => !inChain.has(e)))
    return [...later].filter((e) => inEffect(this.list.indexOf(e)) && !(e.undoOf && this.targetEntries(e.undoOf).every((t) => later.has(t))))
  }

  private undoesAny(undoOf: UndoTarget, ids: Set<string>): boolean {
    if ('entryId' in undoOf) return ids.has(undoOf.entryId)
    return this.list.some((e) => e.runId === undoOf.runId && ids.has(e.id))
  }
}

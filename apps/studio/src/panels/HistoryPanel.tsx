// Agent runs and edits, newest first, with one-click undo. Undo that would clobber someone else's later edit
// opens a dialog; "Undo the rest" re-sends with force:true (applies only the non-conflicting part).
import { useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { agentName } from '../agents'
import { api } from '../api'
import { plainError } from '../errors'
import type { Actor } from '@ovs/project'
import { t as words, useT, type Messages } from '../i18n'
import { formats } from '../i18n/format'
import { agentBusy, HUMAN, useStudio, type HistoryEntry, type HistoryRun } from '../store'
import { assetName } from '../media'
import { editNamed } from '../timeline/editNames'
import { conflictSummary } from '../timeline/interactions'
import { EmptyState } from './EmptyState'
import { Leave, useFocusBack } from '../ui/Leave'
import { Skeleton } from '../ui/Skeleton'
import { Backdrop } from '../ui/Backdrop'

type Target = { runId: string } | { entryId: string }
type UndoResult = { undone: number; conflicts: string[] }
type Row = { key: string; at: string; target: Target; text: string; done: boolean; extra?: string; nothing?: boolean }

const hidden = (a: { kind: string; name: string }) => a.kind === 'agent' && a.name === 'ovs-core' // R24: system updates

type Undoable = { id: string; undone: boolean; runId?: string | null; undoOf?: { entryId: string } | { runId: string } }

/**
 * Whether each entry's change is in effect now. The core marks an entry `undone` once and keeps it so; a redo is an
 * undo of that undo. So an entry is in effect unless it was undone by an undo that is itself still in effect.
 */
export function activeRows(entries: readonly Undoable[]): Map<string, boolean> {
  const undoers = (x: Undoable) =>
    entries.filter((u) => u.undoOf && ('entryId' in u.undoOf ? u.undoOf.entryId === x.id : !!x.runId && u.undoOf.runId === x.runId))
  const memo = new Map<string, boolean>()
  const active = (x: Undoable, seen: Set<string>): boolean => {
    const known = memo.get(x.id)
    if (known !== undefined) return known
    if (seen.has(x.id)) return !x.undone
    seen.add(x.id)
    const on = !x.undone || undoers(x).every((u) => !active(u, seen))
    memo.set(x.id, on)
    return on
  }
  for (const x of entries) active(x, new Set())
  return memo
}

/** The person at the keyboard is "You"; agents keep their names. */
export const actorName = (a: Actor, m: Messages): string =>
  a.kind === 'human' && a.name === 'user' ? m.history.you : a.kind === 'agent' ? agentName(a.name, m) : a.name

/** The core's own labels (`crates/ovs-core`: looks, control maps), by kind: the text after a prefix is a name or a map
 *  kind, kept (a kind in words). */
function coreLabel(label: string, m: Messages): string | null {
  const c = m.history.core
  const kinds = m.generate.guides.kinds as Record<string, string>
  const after = (prefix: string) => (label.startsWith(prefix) ? label.slice(prefix.length) : null)
  let x: string | null
  if ((x = after('Look references: ')) !== null) return c.lookRefs(x)
  if ((x = after('Update look ')) !== null) return c.updateLook(x)
  if ((x = after('Update technique ')) !== null) return c.updateTechnique(x)
  if ((x = after('Use style ')) !== null) return c.useStyle(x)
  if ((x = after('Update style ')) !== null) return c.updateStyle(x)
  if ((x = after('Stop using style ')) !== null) return c.stopUsingStyle(x)
  if ((x = after('Control map: ')) !== null) return c.controlMapOf(kinds[x] ?? formats().quote(x))
  const tl = m.timelines.edit
  if ((x = after('New timeline ')) !== null) return tl.add(x)
  if ((x = after('Duplicate timeline ')) !== null) return tl.duplicate(x)
  if ((x = after('Size of timeline ')) !== null) return tl.size(x)
  if ((x = after('Rename timeline ')) !== null) return tl.rename(x)
  if ((x = after('Delete timeline ')) !== null) return tl.delete(x)
  if (label === 'Control map') return c.controlMap
  if (label === 'Control map again') return c.controlMapAgain
  if (label === 'Reference picture') return c.referencePicture
  return null
}

/**
 * The core's description in words: op lists (`addItem ×2, moveItem`) by what they did, `Import a, b` as an import (its
 * files from the core's list when given, so a name with ", " in it is one file), the core's own labels by kind, a named timeline command (editNames.ts), and
 * `Undo: ` chains as Undo (odd) or Redo (even). Anything else (an agent's own words) is shown as written.
 */
/** The files an entry imported, as the core listed them; an Undo or Redo of an import has the files of the import it
 *  goes back to. */
export function filesOf(e: HistoryEntry, entries: readonly HistoryEntry[]): string[] | undefined {
  let at: HistoryEntry | undefined = e
  for (let hops = 0; at && hops < 64; hops++) {
    if (at.files?.length) return at.files
    const of: HistoryEntry['undoOf'] = at.undoOf
    at = of && 'entryId' in of ? entries.find((x) => x.id === of.entryId) : undefined
  }
  return undefined
}

export function describeEdit(description: string, m: Messages, files?: readonly string[]): string {
  let depth = 0
  let rest = description
  while (rest.startsWith('Undo: ')) {
    depth++
    rest = rest.slice(6)
  }
  const ops = m.history.op as Record<string, string>
  const parts = rest.split(', ').map((p) => /^([a-zA-Z]+)( ×\d+)?$/.exec(p))
  let what = rest
  const core = coreLabel(rest, m) ?? editNamed(rest, m)
  if (rest.startsWith('Import ')) what = m.history.imported(files?.length ? [...files] : rest.slice(7).split(', '))
  else if (core !== null) what = core
  else if (parts.every((p) => p && Object.hasOwn(ops, p[1]!))) what = formats().list(parts.map((p) => ops[p![1]!] + (p![2] ?? '')))
  return depth === 0 ? what : depth % 2 ? m.history.undoOf(what) : m.history.redoOf(what)
}

export function HistoryPanel() {
  const history = useStudio((s) => s.history)
  // While an agent works, undo waits (the bar above the timeline offers Stop).
  const held = useStudio(agentBusy)
  const sequences = useStudio((s) => s.sequences)
  // A newly opened project's history is on its way: its rows' shape, not the last project's rows or "no edits".
  const waiting = useStudio((s) => s.historyWaiting)
  const [dialog, setDialog] = useState<{ target: Target; conflicts: string[] } | null>(null)
  const m = useT()

  const on = activeRows(history.entries)
  const runs = history.runs.filter((r) => !hidden(r.actor)).sort((a, b) => a.startedAt.localeCompare(b.startedAt))
  const rows: Row[] = [
    ...runs.map((r: HistoryRun, i) => {
      const mine = history.entries.filter((e) => e.runId === r.id)
      return {
        key: `r:${r.id}`,
        at: r.startedAt,
        target: { runId: r.id },
        text: m.history.run(r.actor.kind === 'agent', i + 1, actorName(r.actor, m), r.description),
        done: mine.length > 0 && mine.every((e) => !on.get(e.id)),
        extra: m.history.edits(mine.length),
        // A run that changed nothing has nothing to undo.
        nothing: mine.length === 0,
      }
    }),
    ...history.entries
      .filter((e: HistoryEntry) => e.runId === null && !hidden(e.actor))
      .map((e) => ({ key: `e:${e.id}`, at: e.at, target: { entryId: e.id }, text: `${actorName(e.actor, m)}: ${describeEdit(e.description, m, filesOf(e, history.entries))}`, done: !on.get(e.id) })),
  ].sort((a, b) => b.at.localeCompare(a.at))

  // The clips and captions by name; anything else (a track, what was deleted since) by how many there are.
  const assets = useStudio((s) => s.project?.assets)
  const nameOf = (id: string): string | undefined => {
    const it = [...sequences.values()].flatMap((s) => s.tracks.flatMap((t) => t.items)).find((i) => i.id === id)
    if (it?.type === 'caption') return it.text.trim() || undefined
    const asset = it?.type === 'clip' ? assets?.[it.asset] : undefined
    return asset && assetName(asset)
  }
  const labels = (ids: readonly string[]): string[] => {
    const names = [...new Set(ids.flatMap((id) => nameOf(id) ?? []))]
    const others = ids.filter((id) => !nameOf(id))
    return [...names, ...(others.length ? [conflictSummary(others)] : [])]
  }

  const undo = async (target: Target, force: boolean) => {
    try {
      const r = await api.post<UndoResult>('/api/undo', { ...target, ...(force ? { force: true } : {}), actor: HUMAN })
      if (!force && r.conflicts.length > 0 && r.undone === 0) {
        setDialog({ target, conflicts: r.conflicts })
        return
      }
      setDialog(null)
      await useStudio.getState().refreshSide()
    } catch (e) {
      setDialog(null)
      useStudio.getState().showToast(plainError(e, words()))
    }
  }

  return (
    <div className="history-panel">
      {waiting && <Skeleton kind="rows" count={3} className="rows" label={m.loading.history} />}
      {!waiting && rows.length === 0 && <EmptyState icon="history" text={m.history.empty} />}
      <ul className="rows">
        {(waiting ? [] : rows).map((r) => (
          <li key={r.key} data-testid="history-row" className={`row${r.done ? ' undone' : ''}`}>
            <span className="row-text" title={r.text}>
              {r.text}
            </span>
            {r.extra && <span className="muted">{r.extra}</span>}
            {!r.nothing && (
              <button disabled={r.done || held} onClick={() => void undo(r.target, false)}>
                {m.history.undo}
              </button>
            )}
          </li>
        ))}
      </ul>
      {/* Over the whole window, not inside the side panel (its backdrop-filter would hold and clip a fixed dialog). */}
      {createPortal(
        <Leave>
          {dialog && (
            <ConflictsDialog conflicts={labels(dialog.conflicts)} onUndoRest={() => void undo(dialog.target, true)} onCancel={() => setDialog(null)} />
          )}
        </Leave>,
        document.body,
      )}
    </div>
  )
}

/** Undo would overwrite later edits: which ones, then Cancel (focused first) or Undo the rest. */
function ConflictsDialog({ conflicts, onUndoRest, onCancel }: { conflicts: string[]; onUndoRest: () => void; onCancel: () => void }) {
  const m = useT()
  const box = useRef<HTMLDivElement>(null)
  const cancelRef = useRef<HTMLButtonElement>(null)
  useFocusBack(box, () => cancelRef.current)
  return (
    <Backdrop onClose={onCancel}>
      <div
        ref={box}
        role="dialog"
        aria-modal="true"
        aria-label={m.history.conflictsTitle}
        className="dialog confirm conflicts"
        onClick={(e) => e.stopPropagation()}
        onKeyDown={(e) => {
          if (e.key !== 'Escape') return
          e.stopPropagation()
          onCancel()
        }}
      >
        <p>{m.history.conflictsBody}</p>
        {/* A long list scrolls; the answers stay (DESIGN.md §5). */}
        <ul className="dialog-body scroll-area conflicts-list">
          {conflicts.map((c, i) => (
            <li key={i}>{c}</li>
          ))}
        </ul>
        <div className="confirm-actions">
          <button ref={cancelRef} type="button" onClick={onCancel}>
            {m.history.cancel}
          </button>
          <button type="button" className="primary" onClick={onUndoRest}>
            {m.history.undoRest}
          </button>
        </div>
      </div>
    </Backdrop>
  )
}

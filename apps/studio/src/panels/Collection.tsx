// What the public model collection adds to the library (spec: Open-VFX-Studio-dev
// specs/2026-12-23-model-connections-design.md): whether an entry was tried on this kind of PC, that it was taken back
// or has a newer version, the question before one nobody tried is installed, and what is to say of the list itself.
import { useT } from '../i18n'
import '../styles/collection.css'

type Tried = { date: string; system: string; card: string; work: string; seconds?: number; note?: string }
/** `collection` of a library card (crates/ovs-core/src/models/collection.rs, `Info`). */
export type Entry = {
  build?: { state: 'tried' | 'not-tried' | 'does-not-run'; tried?: Tried; why?: string; limits?: string }
  page?: string
  newer?: boolean
  withdrawn?: { id: string; why: string }
}
/** `list` of the library's answer: the collection's list as this PC has it. `coming`: a new one is on its way. */
export type CollectionList = { generated: string | null; at: number; coming: boolean; leftOut: { id: string }[]; needsNewer?: boolean }

export const untried = (e: Entry | null | undefined) => e?.build?.state === 'not-tried'
/** Not to be called verified: nobody tried it here, or OVS took it back. */
export const unproven = (e: Entry | null | undefined) => untried(e) || !!e?.withdrawn

/** On the card: only what changes what the person does. */
export function EntryLines({ entry, installed }: { entry: Entry; installed: boolean }) {
  const c = useT().collection
  return (
    <>
      {entry.withdrawn && <p className="store-error">{c.withdrawn(entry.withdrawn.why)}</p>}
      {entry.newer && <p className="store-because">{c.newer}</p>}
      {untried(entry) && !installed && !entry.withdrawn && <p className="store-because">{c.untried}</p>}
      {entry.build?.state === 'does-not-run' && !installed && entry.build.why && <p className="store-because">{entry.build.why}</p>}
    </>
  )
}

/** Under Details: the record of its try, its limits and its page. */
export function EntryDetails({ entry }: { entry: Entry }) {
  const c = useT().collection
  const b = entry.build
  const t = b?.tried
  const said = t && (t.seconds ? c.triedTook(t.work, t.seconds, t.card, t.date) : c.tried(t.work, t.card, t.date))
  return (
    <div className="collection-details">
      {said && (
        <p>
          {said}
          {b?.state === 'not-tried' && ` ${c.elsewhere}`}
        </p>
      )}
      {b?.limits && <p>{b.limits}</p>}
      {entry.page && (
        <p className="store-meta">
          <a href={entry.page} target="_blank" rel="noopener noreferrer">
            {c.page}
          </a>
        </p>
      )}
    </div>
  )
}

/** The question before an entry nobody tried on this kind of PC is installed. */
export function UntriedAsk({ name, onInstall, onCancel }: { name: string; onInstall: () => void; onCancel: () => void }) {
  const c = useT().collection
  return (
    <div role="alertdialog" aria-modal="true" aria-labelledby="collection-ask" className="store-confirm">
      <h3 id="collection-ask">{c.askTitle}</h3>
      <p>{c.askBody(name)}</p>
      <div className="actions">
        <button type="button" className="primary" onClick={onInstall}>
          {c.install}
        </button>
        <button type="button" onClick={onCancel}>
          {c.cancel}
        </button>
      </div>
    </div>
  )
}

/** Above the cards: models that are in the list and not here, because this OVS is too old for them. */
export function ListNote({ list }: { list: CollectionList | undefined }) {
  const c = useT().collection
  const said = list?.needsNewer ? c.needsNewer : list?.leftOut.length ? c.leftOut(list.leftOut.length) : null
  return said && <p className="muted collection-note">{said}</p>
}

/** Beside Refresh: the day the list was made, so that one that no longer changes can be seen. */
export function ListDate({ list }: { list: CollectionList | undefined }) {
  const c = useT().collection
  const day = list?.generated?.slice(0, 10)
  return day ? <p className="muted collection-date">{c.list(day)}</p> : null
}

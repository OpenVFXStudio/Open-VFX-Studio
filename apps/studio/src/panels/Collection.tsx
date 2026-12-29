// What the public model collection adds to the library (spec: Open-VFX-Studio-dev
// specs/2026-12-23-model-connections-design.md): whether an entry was tried on this kind of PC, that it was taken back
// or has a newer version, the question before one nobody tried is installed, and what is to say of the list itself.
import { useT } from '../i18n'
import { formats } from '../i18n/format'
import { newsText, type News } from '../modelUpdates'
import { useStudio } from '../store'
import { Ask } from '../ui/Ask'
import { sizeText } from '../downloadSize'
import '../styles/collection.css'

type Tried = { date: string; system: string; card: string; work: string; seconds?: number; note?: string }
/** One size of a model's weights: `fits` when this PC's card holds it. */
type Weights = { id: string; vramGb: number; diskGb: number; fits: boolean; limits?: string }
/** `collection` of a library card (crates/ovs-core/src/models/collection.rs, `Info`). */
export type Entry = {
  build?: { state: 'tried' | 'not-tried' | 'does-not-run'; tried?: Tried; why?: string; limits?: string; version?: string; versions?: Weights[] }
  page?: string
  newer?: boolean
  /** What the newer version brings, the newest first. */
  news?: News[]
  withdrawn?: { id: string; why: string }
}
/** `list` of the library's answer: the collection's list as this PC has it. `coming`: a new one is on its way. */
export type CollectionList = { generated: string | null; at: number; coming: boolean; leftOut: { id: string }[]; needsNewer?: boolean }

/** A day without a time, as the calendar has it wherever this PC is. */
const day = (d: string) => formats().date(`${d}T12:00`)

export const untried = (e: Entry | null | undefined) => e?.build?.state === 'not-tried'
/** Not to be called verified: nobody tried it here, or OVS took it back. */
export const unproven = (e: Entry | null | undefined) => untried(e) || !!e?.withdrawn

/** On the card: only what changes what the person does. */
export function EntryLines({ entry, installed }: { entry: Entry; installed: boolean }) {
  const c = useT().collection
  const lang = useStudio((s) => s.lang)
  return (
    <>
      {entry.withdrawn && <p className="store-error">{c.withdrawn(entry.withdrawn.why)}</p>}
      {entry.newer && <p className="store-because">{formats().sentences([c.newer, ...(entry.news ?? []).map((n) => newsText(n, lang))])}</p>}
      {entry.build?.state === 'does-not-run' && !installed && entry.build.why && <p className="store-because">{entry.build.why}</p>}
    </>
  )
}

/** Under Details: the record of its try, its limits and its page. */
export function EntryDetails({ entry, installed, onInstall }: { entry: Entry; installed?: boolean; onInstall?: (version: string) => void }) {
  const m = useT()
  const c = m.collection
  const b = entry.build
  const t = b?.tried
  const said = t && (t.seconds ? c.triedTook(t.work, formats().num(t.seconds), t.card, day(t.date)) : c.tried(t.work, t.card, day(t.date)))
  return (
    <div className="collection-details">
      {said && <p>{said}</p>}
      {b?.limits && <p>{b.limits}</p>}
      {!!b?.versions?.length && (
        <ul data-testid="store-versions" className="store-versions">
          {b.versions.map((v) => (
            <li key={v.id} className={v.id === b.version ? 'is-best' : undefined} title={v.limits}>
              <span className="store-version-name">{v.id}</span>
              <span className="store-version-size">{sizeText(v.diskGb)}</span>
              <span className={`store-version-status is-${v.fits ? 'installable' : 'tooBig'}`}>
                {installed && v.id === b.version ? m.modelStore.status.ready : !v.fits ? c.needs(formats().gb(v.vramGb, 2)) : v.id === b.version ? c.forThisPc : m.modelStore.status.installable}
              </span>
              {v.fits && v.id !== b.version && onInstall && (
                <button type="button" className="link" onClick={() => onInstall(v.id)}>
                  {c.install}
                </button>
              )}
            </li>
          ))}
        </ul>
      )}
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

/** Above the cards: models that are in the list and not here, because this OVS is too old for them. */
export function ListNote({ list }: { list: CollectionList | undefined }) {
  const c = useT().collection
  const said = list?.needsNewer ? c.needsNewer : list?.leftOut.length ? c.leftOut(list.leftOut.length) : null
  return said && <p className="muted collection-note">{said}</p>
}

/** Beside Refresh: the day the list was made, so that one that no longer changes can be seen. */
export function ListDate({ list }: { list: CollectionList | undefined }) {
  const c = useT().collection
  const made = list?.generated
  return made ? <p className="muted collection-date">{c.list(day(made.slice(0, 10)))}</p> : null
}

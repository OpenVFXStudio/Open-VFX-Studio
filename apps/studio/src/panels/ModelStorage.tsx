// Settings › Models › Storage: what every model, add-on and Python takes, largest first, removing one, and moving the
// models to another drive (DESIGN.md §5). The core does the work and keeps the old folder until every copy is checked.
import { useCallback, useEffect, useRef, useState } from 'react'
import { api } from '../api'
import { hasPickers, pick } from '../desktop'
import { plainError } from '../errors'
import { t as words, useT, type Messages } from '../i18n'
import { formats } from '../i18n/format'
import { adoptFolder, backToUsual, changed, deleteLeft, goOn, keepOld, lookAgain, MOVE, movingJob, sizeOf, startMove, toStorage, useFolderChanges, useModelsFolder, whyStopped, type FolderLeft, type FolderLook } from '../modelsFolder'
import { useStudio, type Job } from '../store'
import { askConfirm } from '../ui/ConfirmDialog'
import { Reason } from '../ui/Reason'
import { Skeleton } from '../ui/Skeleton'
import '../styles/storage.css'

type UsedBy = { looks: string[]; techniques: string[]; styles: string[] }
type Row = { kind: 'model' | 'addon' | 'shared' | 'python' | 'leftFiles' | 'leftPython' | 'other'; id: string; name: string; bytes: number; python: number; by?: string[]; remove: boolean; usedBy?: UsedBy; /** Cannot be downloaded again: the agent made it, or it came from a file. */ from?: 'agent' | 'file'; /** There, but not checked: Install does. */ unchecked?: boolean }
type Sizes = { measuring: boolean; free: number; homeFree?: number; sizes?: { rows: Row[]; total: number; python: number } }

/** How many rows show before Show all. */
const FIRST = 6
/** Jobs that change what is on the disk. */
const CHANGES = [MOVE, 'install-model', 'install-addon', 'agent-model']

const nameOf = (r: Row, m: Messages['storage']): string => (r.kind === 'python' ? m.pythonName : r.kind === 'other' ? m.other : r.kind === 'shared' ? m.sharedName : r.name)
function about(r: Row, m: Messages['storage']): string | null {
  const names = formats().list(r.by ?? [])
  if (r.kind === 'addon') return m.addon
  if (r.kind === 'shared') return m.shared(names)
  if (r.kind === 'leftFiles') return names ? m.leftOf(names) : m.leftFiles
  if (r.kind === 'leftPython') return m.leftPython
  if (r.unchecked) return m.notChecked
  return r.kind === 'model' && r.python > 0 ? m.withPython(sizeOf(r.python)) : null
}

/** What stops working without it, for the question. */
function stops(by: UsedBy | undefined, m: Messages['storage']): string[] {
  if (!by) return []
  const l = formats().list
  const parts = [by.looks.length ? m.looks(l(by.looks)) : '', by.techniques.length ? m.techniques(l(by.techniques)) : '', by.styles.length ? m.styles(l(by.styles)) : ''].filter(Boolean)
  return parts.length ? [m.stops, ...parts] : []
}

export function ModelStorage() {
  const all = useT()
  const m = all.storage
  const place = useModelsFolder()
  const job = useStudio((s) => movingJob(s.jobs))
  const ended = useStudio((s) => s.jobs.filter((j) => CHANGES.includes(j.kind) && j.state !== 'queued' && j.state !== 'running').length)
  const changes = useFolderChanges()
  const ref = useRef<HTMLFieldSetElement>(null)
  const [v, setV] = useState<Sizes | null>(null)
  const [more, setMore] = useState(false)
  const [note, setNote] = useState<string | null>(null)
  const [working, setWorking] = useState(false)
  const read = useCallback(async (again = false) => {
    try {
      const x = await api.get<Sizes>(`/api/models/storage${again ? '?again=1' : ''}`)
      if (typeof x?.free === 'number') setV(x)
    } catch (e) {
      setNote(plainError(e, words()))
    }
  }, [])
  // Measured anew each time it opens, and when something that changes it ended; the last sizes show meanwhile.
  useEffect(() => void read(true), [read, ended, changes])
  const measuring = v?.measuring === true
  useEffect(() => {
    if (!measuring) return
    const id = setInterval(() => void read(), 1000)
    return () => clearInterval(id)
  }, [measuring, read])

  const remove = async (r: Row) => {
    const own = r.kind === 'model' || r.kind === 'addon'
    const name = nameOf(r, m)
    const removeAsk = r.from === 'agent' ? m.removeAgentAsk : r.from === 'file' ? m.removeFileAsk : m.removeAsk
    const ask = own ? formats().sentences([removeAsk(name, sizeOf(r.bytes)), ...stops(r.usedBy, m)]) : m.clearAsk(name, sizeOf(r.bytes))
    if (!(await askConfirm(ask, m.remove, undefined, true))) return
    setNote(null)
    setWorking(true)
    try {
      if (own) await api.delete(`/api/${r.kind === 'model' ? 'models' : 'addons'}/${encodeURIComponent(r.id)}`)
      else await api.post('/api/models/storage/clear', { id: r.id, python: r.kind === 'leftPython' })
      // Gone at once; the sizes of the rest follow when measured again.
      setV((x) => (x?.sizes ? { ...x, sizes: { ...x.sizes, total: x.sizes.total - r.bytes, rows: x.sizes.rows.filter((y) => y.kind !== r.kind || y.id !== r.id) } } : x))
    } catch (e) {
      setNote(plainError(e, words()))
    }
    setWorking(false)
    changed()
  }

  const rows = v?.sizes?.rows ?? []
  const moving = job !== undefined || place?.moving === true
  const away = place?.there === false && !moving
  // Below the fold: who comes for this, or has to choose here, sees it at once.
  const shown = place !== null
  useEffect(() => {
    if (shown && (away || toStorage.wanted)) ref.current?.scrollIntoView?.({ block: 'start' })
    if (shown) toStorage.wanted = false
  }, [shown, away])
  return (
    <fieldset ref={ref} className="settings-field storage">
      <legend>{m.title}</legend>
      {place?.folder && (
        <p className="storage-folder" title={place.folder}>
          {place.folder}
        </p>
      )}
      {v?.sizes && !away && (
        <p className="settings-hint">
          {formats().sentences([m.used(sizeOf(v.sizes.total), sizeOf(v.free)), v.homeFree !== undefined && v.sizes.python > 0 && m.python(sizeOf(v.sizes.python), sizeOf(v.homeFree))])}
        </p>
      )}
      {moving ? <Moving job={job} /> : away ? <Away folder={place.folder} /> : place?.left ? <Left left={place.left} /> : place ? <MoveTo usual={place.usual} /> : null}
      {away ? null : !v?.sizes ? (
        <Skeleton kind="rows" count={3} className="settings-skel" label={m.measuring} />
      ) : rows.length === 0 ? (
        <p className="settings-hint">{m.nothing}</p>
      ) : (
        <>
          <ul className="storage-rows" aria-label={m.list}>
            {(more ? rows : rows.slice(0, FIRST)).map((r) => {
              const [name, hint] = [nameOf(r, m), about(r, m)]
              return (
                <li key={`${r.kind}/${r.id}`}>
                  <span className="storage-name" title={hint ? `${name}: ${hint}` : name}>
                    {name}
                    {hint && <span className="settings-hint">{hint}</span>}
                  </span>
                  <span className="storage-size">{sizeOf(r.bytes)}</span>
                  {r.remove && (
                    <button type="button" aria-label={m.removeOf(name)} disabled={moving || working} onClick={() => void remove(r)}>
                      {m.remove}
                    </button>
                  )}
                </li>
              )
            })}
          </ul>
          {rows.length > FIRST && (
            <button type="button" className="link" aria-expanded={more} onClick={() => setMore(!more)}>
              {more ? m.showLess : m.showAll}
            </button>
          )}
        </>
      )}
      {note && (
        <p className="settings-hint" role="alert">
          <Reason said={note} />
        </p>
      )}
    </fieldset>
  )
}

/** While they move: how far, and Cancel. `job` is missing when another OVS on this home moves them. */
function Moving({ job }: { job: Job | undefined }) {
  const m = useT().storage
  const cancel = (id: string) => void api.post(`/api/jobs/${encodeURIComponent(id)}/cancel`).catch((e) => useStudio.getState().showToast(plainError(e, words())))
  if (!job) return <p className="storage-state">{m.movingElse}</p>
  return (
    <div className="storage-state">
      <p>{m.moving(formats().percent(Math.floor(job.progress * 100)))}</p>
      <progress value={job.progress} max={1} aria-label={m.job(job.subject ?? '')} />
      <p className="settings-hint">{m.safe}</p>
      <div className="settings-dev-actions">
        <button type="button" onClick={() => cancel(job.id)}>
          {m.cancel}
        </button>
      </div>
    </div>
  )
}

function Away({ folder }: { folder: string | null }) {
  const m = useT().storage
  return (
    <div className="storage-state is-ask">
      <p>{folder ? m.away : m.lost}</p>
      {folder && <p className="settings-hint">{m.awayWhere(folder)}</p>}
      <div className="settings-dev-actions">
        <button type="button" className="primary" onClick={() => void lookAgain()}>
          {m.lookAgain}
        </button>
        <button type="button" onClick={() => void backToUsual()}>
          {m.useUsual}
        </button>
      </div>
    </div>
  )
}

/** The old folder after a move, or what a stopped one had copied. */
function Left({ left }: { left: FolderLeft }) {
  const all = useT()
  const m = all.storage
  if (left.there === false)
    return (
      <div className="storage-state is-ask">
        <p>{left.taken ? m.leftTaken(left.folder) : m.leftAway(left.folder)}</p>
        <div className="settings-dev-actions">
          {!left.taken && (
            <button type="button" onClick={() => void lookAgain()}>
              {m.lookAgain}
            </button>
          )}
          <button type="button" title={m.forgetHint} onClick={keepOld}>
            {m.forget}
          </button>
        </div>
      </div>
    )
  return left.state === 'old' ? (
    <div className="storage-state is-ask">
      <p>{m.moved(sizeOf(left.bytes))}</p>
      <p className="settings-hint">{left.folder}</p>
      <div className="settings-dev-actions">
        <button type="button" onClick={() => void deleteLeft(left)}>
          {m.deleteOld}
        </button>
        <button type="button" onClick={keepOld}>
          {m.keepOld}
        </button>
      </div>
    </div>
  ) : (
    <div className="storage-state is-ask">
      <p>{m.stopped}</p>
      <p className="settings-hint" title={left.file ?? undefined}>
        {whyStopped(left, all)}
      </p>
      <div className="settings-dev-actions">
        <button type="button" className="primary" onClick={() => void goOn(left)}>
          {m.goOn}
        </button>
        <button type="button" onClick={() => void deleteLeft(left)}>
          {m.deleteCopy}
        </button>
        <button type="button" title={m.forgetHint} onClick={keepOld}>
          {m.forget}
        </button>
      </div>
    </div>
  )
}

/** Move: the folder is picked, looked at, and what that means said before anything is copied. */
function MoveTo({ usual }: { usual: boolean }) {
  const m = useT().storage
  const [look, setLook] = useState<FolderLook | null>(null)
  const [looking, setLooking] = useState(false)
  /** The typed path, where there is no folder picker (a browser). */
  const [typing, setTyping] = useState<string | null>(null)
  const [why, setWhy] = useState<string | null>(null)
  /** Move pressed: the folder is looked at once more, and what has the models loaded is stopped, before it starts. */
  const [going, setGoing] = useState(false)

  /** No folder: the usual one. */
  const see = async (folder?: string) => {
    setWhy(null)
    setLooking(true)
    try {
      setLook(await api.post<FolderLook>('/api/models/folder/look', folder === undefined ? {} : { folder }))
      setTyping(null)
    } catch (e) {
      setWhy(plainError(e, words()))
    }
    setLooking(false)
  }
  const choose = async () => {
    if (!hasPickers()) return setTyping('')
    const [folder] = await pick({ kind: 'modelsFolder', lang: useStudio.getState().lang })
    if (folder) await see(folder)
  }
  const go = async (l: FolderLook) => {
    setGoing(true)
    if (l.holds !== undefined ? await adoptFolder(l.folder) : await startMove(l.usual ? undefined : l.folder)) setLook(null)
    setGoing(false)
  }
  if (look)
    return (
      <div className="storage-state" role="group" aria-label={m.move}>
        <p>{look.holds !== undefined ? look.folder : m.to(look.folder)}</p>
        <ul className="storage-facts">
          <li>{look.holds !== undefined ? m.holds(sizeOf(look.holds)) : m.toCopy(sizeOf(look.bytes), sizeOf(look.free))}</li>
          {look.resumes && <li>{m.resumes}</li>}
          {look.slow && <li className="is-warn">{m.slow[look.slow]}</li>}
          {look.detachable && <li className="is-warn">{m.detachable}</li>}
          {look.others.length > 0 && <li title={look.others.join('\n')}>{m.others(look.others.length)}</li>}
          <li>{m.stays}</li>
          {look.holds === undefined && <li>{m.safe}</li>}
        </ul>
        <div className="settings-dev-actions">
          <button type="button" className="primary" disabled={going} onClick={() => void go(look)}>
            {look.holds !== undefined ? m.use : m.move}
          </button>
          <button type="button" disabled={going} onClick={() => setLook(null)}>
            {m.cancel}
          </button>
        </div>
      </div>
    )
  return (
    <div className="storage-move">
      {typing !== null ? (
        <form
          className="settings-dev-actions"
          onSubmit={(e) => {
            e.preventDefault()
            void see(typing)
          }}
        >
          <input type="text" aria-label={m.path} placeholder={m.path} value={typing} autoFocus onChange={(e) => setTyping(e.target.value)} />
          <button type="submit" disabled={looking || typing.trim() === ''}>
            {m.check}
          </button>
          <button type="button" onClick={() => setTyping(null)}>
            {m.cancel}
          </button>
        </form>
      ) : (
        <div className="settings-dev-actions">
          <button type="button" title={m.moveHint} disabled={looking} onClick={() => void choose()}>
            {m.move}
          </button>
          {!usual && (
            <button type="button" disabled={looking} onClick={() => void see()}>
              {m.moveBack}
            </button>
          )}
        </div>
      )}
      {looking && (
        <p className="settings-hint" role="status">
          {m.checking}
        </p>
      )}
      {why && (
        <p className="settings-hint" role="alert">
          <Reason said={why} />
        </p>
      )}
    </div>
  )
}

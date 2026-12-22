// Settings › Models › Looks (model engine stage 3b, Decision 7): every look with its preview, its model and the
// versions kept; Rename (the name edited in the row: Enter or Save keeps it, Escape or Cancel leaves it) and Delete
// (only the user deletes looks; it asks first). Pictures made with a look keep their recipes.
import { useEffect, useRef, useState } from 'react'
import { useT } from '../i18n'
import { formats } from '../i18n/format'
import { deleteLook, isLook, renameLook, useLooks, type Look } from '../looks'
import { useModels } from './GeneratePanel'
import { LookPicture } from './GenerateLook'
import { Skeleton } from '../ui/Skeleton'

function LookRow({ look, modelName }: { look: Look; modelName: string }) {
  const m = useT().looks
  const [editing, setEditing] = useState(false)
  const [name, setName] = useState(look.name)
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const box = useRef<HTMLInputElement>(null)
  const renameBtn = useRef<HTMLButtonElement>(null)
  useEffect(() => {
    if (editing) {
      box.current?.focus()
      box.current?.select()
    }
  }, [editing])
  const start = () => {
    setName(look.name)
    setError(null)
    setEditing(true)
  }
  const stop = () => {
    setEditing(false)
    setError(null)
    setTimeout(() => renameBtn.current?.focus())
  }
  const save = async () => {
    const n = name.trim()
    if (!n || busy) return
    if (n === look.name) return stop()
    setBusy(true)
    const why = await renameLook(look, n)
    setBusy(false)
    if (why) setError(why)
    else stop()
  }
  return (
    <li className="look-row">
      <LookPicture look={look.id} file={look.preview} alt={m.preview(look.name)} className="look-row-thumb" text={modelName} />
      <div className="look-row-text">
        {editing ? (
          <input
            ref={box}
            type="text"
            aria-label={m.name}
            maxLength={80}
            value={name}
            aria-invalid={!!error}
            aria-describedby={error ? `look-rename-${look.id}` : undefined}
            onChange={(e) => setName(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === 'Enter') {
                e.preventDefault()
                void save()
              } else if (e.key === 'Escape') {
                // Escape leaves the edit, not Settings.
                e.stopPropagation()
                stop()
              }
            }}
          />
        ) : (
          <span className="look-row-name">{look.name}</span>
        )}
        {error && (
          <span id={`look-rename-${look.id}`} className="error-text look-row-error" role="alert">
            {error}
          </span>
        )}
        <span className="settings-hint">{m.modelVersion(modelName, look.version)}</span>
        <span className="settings-hint">{m.versions(formats().list(look.versions.map(String)))}</span>
      </div>
      {editing ? (
        <div className="look-row-actions">
          <button type="button" onClick={stop}>
            {m.cancel}
          </button>
          <button type="button" className="primary" disabled={!name.trim() || busy} onClick={() => void save()}>
            {m.renameSave}
          </button>
        </div>
      ) : (
        <div className="look-row-actions">
          <button ref={renameBtn} type="button" aria-label={m.renameOf(look.name)} onClick={start}>
            {m.rename}
          </button>
          <button type="button" aria-label={m.deleteOf(look.name)} onClick={() => void deleteLook(look)}>
            {m.delete}
          </button>
        </div>
      )}
    </li>
  )
}

export function LooksManager() {
  const t = useT()
  const m = t.looks
  const entries = useLooks()
  const { models } = useModels()
  const looks = entries?.filter(isLook) ?? null
  return (
    <fieldset className="settings-field">
      <legend>{m.manager}</legend>
      {looks === null && <Skeleton kind="rows" count={2} className="look-skel" label={t.loading.looks} />}
      {looks?.length === 0 && <p className="settings-hint">{m.managerNone}</p>}
      {!!looks?.length && (
        <ul aria-label={m.manager} className="look-manager">
          {looks.map((l) => (
            <LookRow key={l.id} look={l} modelName={models?.find((x) => x.id === l.model)?.name ?? l.model} />
          ))}
        </ul>
      )}
    </fieldset>
  )
}

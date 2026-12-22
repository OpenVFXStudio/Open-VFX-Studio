// Settings › Models › Techniques (model engine stage 3c, Decision 9), as the Looks manager: every technique with its
// preview (else its name), its newest version and models, the versions kept and each version's code (Show code under
// the versions, then the version as pills); Rename (the name edited in the row: Enter or Save keeps it, Escape or
// Cancel leaves it) and Delete (only the user deletes techniques; it asks first). Results made with a technique keep
// their recipes.
import { useEffect, useRef, useState } from 'react'
import { t as words, useT } from '../i18n'
import { plainError } from '../errors'
import { deleteTechnique, isTechnique, readCode, renameTechnique, useTechniques, type Technique } from '../techniques'
import { useModels } from './GeneratePanel'
import { TechniquePicture } from './GenerateTechnique'
import { Grow } from '../ui/Grow'
import { Skeleton } from '../ui/Skeleton'
import { Reason } from '../ui/Reason'

/** The code of one version at a time, the newest first. */
function VersionsCode({ x }: { x: Technique }) {
  const m = useT().techniques
  const [version, setVersion] = useState(x.version)
  const [got, setGot] = useState<{ version: number; code?: string; error?: string } | null>(null)
  useEffect(() => {
    let live = true
    readCode(x.id, version)
      .then((code) => live && setGot({ version, code }))
      .catch((e: unknown) => live && setGot({ version, error: plainError(e, words()) }))
    return () => {
      live = false
    }
  }, [x.id, version])
  const now = got?.version === version ? got : null
  return (
    <div className="tech-row-code">
      <p className="settings-hint">{m.codeNote}</p>
      {x.versions.length > 1 && (
        <div role="radiogroup" aria-label={m.version} className="gen-pills">
          {[...x.versions].reverse().map((v) => (
            <label key={v} className={v === version ? 'gen-pill on' : 'gen-pill'}>
              <input type="radio" name={`tech-version-${x.id}`} checked={v === version} onChange={() => setVersion(v)} />
              {v}
            </label>
          ))}
        </div>
      )}
      {now?.error ? (
        <p className="error-text"><Reason said={m.codeFailed(now.error)} /></p>
      ) : now?.code !== undefined ? (
        <pre className="code-view scroll-area loaded" aria-label={m.codeOf(x.name, version)} tabIndex={0}>
          {now.code}
        </pre>
      ) : (
        // The code box at its size, its lines in faint glass, until the code is read.
        <Skeleton kind="lines" count={8} className="code-view code-skel" label={m.codeLoading} />
      )}
    </div>
  )
}

function TechniqueRow({ x, models }: { x: Technique; models: string }) {
  const m = useT().techniques
  const [editing, setEditing] = useState(false)
  const [codeOpen, setCodeOpen] = useState(false)
  const [name, setName] = useState(x.name)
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
    setName(x.name)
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
    if (n === x.name) return stop()
    setBusy(true)
    const why = await renameTechnique(x, n)
    setBusy(false)
    if (why) setError(why)
    else stop()
  }
  return (
    <li className="tech-row" aria-label={x.name}>
      <div className="look-row">
        <TechniquePicture technique={x.id} file={x.preview} name={x.name} className="look-row-thumb" />
        <div className="look-row-text">
          {editing ? (
            <input
              ref={box}
              type="text"
              aria-label={m.name}
              maxLength={80}
              value={name}
              aria-invalid={!!error}
              aria-describedby={error ? `tech-rename-${x.id}` : undefined}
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
            <span className="look-row-name">{x.name}</span>
          )}
          {error && (
            <span id={`tech-rename-${x.id}`} className="error-text look-row-error" role="alert">
              <Reason said={error} />
            </span>
          )}
          <span className="settings-hint">{m.versionModels(x.version, models)}</span>
          <span className="settings-hint">{m.versions(x.versions.join(', '))}</span>
          {/* The code sits with the versions it belongs to, so the row keeps two actions as the Looks rows do. */}
          <button type="button" className="tech-row-code-toggle" aria-expanded={codeOpen} aria-label={m.codeOfRow(x.name)} onClick={() => setCodeOpen((o) => !o)}>
            {codeOpen ? m.hideCode : m.showCode}
          </button>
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
            <button ref={renameBtn} type="button" aria-label={m.renameOf(x.name)} onClick={start}>
              {m.rename}
            </button>
            <button type="button" aria-label={m.deleteOf(x.name)} onClick={() => void deleteTechnique(x)}>
              {m.delete}
            </button>
          </div>
        )}
      </div>
      <Grow open={codeOpen}>
        <VersionsCode x={x} />
      </Grow>
    </li>
  )
}

export function TechniquesManager() {
  const t = useT()
  const m = t.techniques
  const entries = useTechniques()
  const { models } = useModels()
  const list = entries?.filter(isTechnique) ?? null
  const names = (x: Technique) => x.models.map((id) => models?.find((y) => y.id === id)?.name ?? id).join(', ')
  return (
    <fieldset className="settings-field">
      <legend>{m.manager}</legend>
      <p className="settings-hint">{m.managerHint}</p>
      {list === null && <Skeleton kind="rows" count={2} className="look-skel" label={t.loading.techniques} />}
      {list?.length === 0 && <p className="settings-hint">{m.managerNone}</p>}
      {!!list?.length && (
        <ul aria-label={m.manager} className="look-manager">
          {list.map((x) => (
            <TechniqueRow key={x.id} x={x} models={names(x)} />
          ))}
        </ul>
      )}
    </fieldset>
  )
}

// Settings › Styles (spec 2026-12-11-styles-design.md, Studio): every style as a glass card whose header is the
// disclosure (a click on it, or its chevron button with aria-expanded): its first look picture (else its name's
// initial) top left; the name, description and one status line ("Used by this project · version N", with Update to
// version M when newer; else the version with Use in this project when a project is open); ⋯ opens the context menu
// (Rename in place, Export…, Stop using, Delete… which asks first) and the chevron turns at the far right. Open, the
// style grows under its card: the versions (newest first, each with its change and who made it), Use this version for
// an older version not in use, its document (Markdown shown as text with headings, never as HTML), its pictures and
// what it needs with what this PC has. Import… sits at the top. Export… and Import… use the desktop app's system
// dialogs, else a path typed in place.
import { useEffect, useId, useRef, useState, type FormEvent, type MouseEvent } from 'react'
import { useT, type Messages } from '../i18n'
import { plainError } from '../errors'
import { useStudio } from '../store'
import {
  askExportPath,
  askImportPath,
  deleteStyle,
  exportTo,
  getStyle,
  importFrom,
  OPEN_STYLE,
  openSaveStyle,
  refRoute,
  renameStyle,
  stopUsingStyle,
  forgetWantedStyle,
  useStyle,
  useStylesList,
  wantedStyle,
  type StyleActor,
  type StyleEntry,
  type StyleFull,
  type StylePin,
  type StyleRef,
} from '../styles'
import { ContextMenu, type MenuAt, type MenuItem } from '../ui/ContextMenu'
import { Grow } from '../ui/Grow'
import { Leave } from '../ui/Leave'
import { Skeleton } from '../ui/Skeleton'
import { usePreview } from './AddonStore'
import { EmptyState } from './EmptyState'
import { actorName } from './HistoryPanel'
import { Markdown } from './Markdown'
import { Reason } from '../ui/Reason'

/** A path typed in place, outside the desktop app (which uses its system dialogs). Escape or Cancel leaves it. */
function PathField({ label, ok, onPath, onCancel }: { label: string; ok: string; onPath: (path: string) => Promise<boolean>; onCancel: () => void }) {
  const m = useT().styles
  const [value, setValue] = useState('')
  const [busy, setBusy] = useState(false)
  const submit = async (e: FormEvent) => {
    e.preventDefault()
    const p = value.trim()
    if (!p || busy) return
    setBusy(true)
    const done = await onPath(p)
    setBusy(false)
    if (done) setValue('')
  }
  return (
    <form className="style-path" onSubmit={(e) => void submit(e)}>
      <input
        autoFocus
        type="text"
        aria-label={label}
        placeholder={label}
        value={value}
        onChange={(e) => setValue(e.target.value)}
        onKeyDown={(e) => {
          // Escape leaves the field, not Settings.
          if (e.key !== 'Escape') return
          e.stopPropagation()
          onCancel()
        }}
      />
      <button type="button" onClick={onCancel}>
        {m.cancel}
      </button>
      <button type="submit" disabled={!value.trim() || busy}>
        {ok}
      </button>
    </form>
  )
}

/** The first letter of a name (a whole character, Hangul included). */
const initial = (name: string) => [...name.trim()][0]?.toLocaleUpperCase() ?? '?'

/** The row's picture: the first look picture (small, fetched with the API token), else the name's initial on glass. */
function StyleThumb({ x }: { x: StyleEntry }) {
  const { src, ref } = usePreview(x.look ? refRoute(x.id, x.look, 160) : undefined)
  if (!x.look)
    return (
      <span className="look-row-thumb style-thumb text" aria-hidden="true">
        {initial(x.name)}
      </span>
    )
  return (
    <span ref={ref} className={`look-row-thumb style-thumb${src ? '' : ' empty'}`}>
      {src && <img src={src} alt="" />}
    </span>
  )
}

function StylePicture({ id, r, m }: { id: string; r: StyleRef; m: Messages['styles'] }) {
  const { src, ref } = usePreview(refRoute(id, r.file, 320))
  const kind = m.pictureKind[r.kind]
  return (
    <li className="style-picture">
      <span ref={ref} className={`style-picture-img${src ? '' : ' empty'}`}>
        {src && <img src={src} alt={r.label ?? kind} />}
      </span>
      <span className="style-picture-label">{r.label ?? kind}</span>
      {r.label && <span className="style-picture-kind">{kind}</span>}
    </li>
  )
}

/** What the style needs, by kind, each with whether this PC has it (voices are only named). */
function Needs({ s }: { s: StyleFull }) {
  const t = useT()
  const m = t.styles
  const has = (list: { name: string }[], i: number, name: string) => (list[i]?.name === name ? list[i] : list.find((y) => y.name === name))
  const groups = [
    { label: m.needModels, rows: s.needs.models.map((n, i) => ({ name: n.name, note: n.why, have: has(s.have.models, i, n.name) as { installed?: boolean } | undefined })).map((r) => ({ ...r, ok: r.have?.installed })) },
    { label: m.needLooks, rows: s.needs.looks.map((n, i) => ({ name: n.name, note: n.why, ok: (has(s.have.looks, i, n.name) as { have?: boolean } | undefined)?.have })) },
    { label: m.needTechniques, rows: s.needs.techniques.map((n, i) => ({ name: n.name, note: n.what, ok: (has(s.have.techniques, i, n.name) as { have?: boolean } | undefined)?.have })) },
    { label: m.needVoices, rows: s.needs.voices.map((n) => ({ name: n.name, note: n.what, ok: undefined as boolean | undefined })) },
  ].filter((g) => g.rows.length)
  if (!groups.length) return <p className="settings-hint">{m.noNeeds}</p>
  return (
    <ul aria-label={m.needs} className="style-needs">
      {groups.map((g) => (
        <li key={g.label}>
          <span className="style-needs-kind">{g.label}</span>
          <ul>
            {g.rows.map((r, i) => (
              <li key={`${r.name}-${i}`} className={r.ok === false ? 'lack' : undefined}>
                <span className="style-need-name">{r.name}</span>
                {r.note && <span className="style-need-note">{r.note}</span>}
                {r.ok !== undefined && <span className={r.ok ? 'style-need-have' : 'style-need-lack'}>{r.ok ? m.have : m.lack}</span>}
              </li>
            ))}
          </ul>
        </li>
      ))}
    </ul>
  )
}

/** A style opened under its row: the version chosen (the newest first), read when chosen. */
function StyleView({ x, pin, projectOpen }: { x: StyleEntry; pin: StylePin | null; projectOpen: boolean }) {
  const t = useT()
  const m = t.styles
  const lang = useStudio((s) => s.lang)
  const [version, setVersion] = useState(x.version)
  // A newer version arrives (the agent): it is the one shown.
  useEffect(() => setVersion(x.version), [x.version])
  const [got, setGot] = useState<{ key: string; style?: StyleFull; error?: string } | null>(null)
  const key = `${x.id}@${version}/${x.version}`
  useEffect(() => {
    let live = true
    getStyle(x.id, version === x.version ? undefined : version)
      .then((style) => live && setGot({ key, style }))
      .catch((e: unknown) => live && setGot({ key, error: plainError(e, t) }))
    return () => {
      live = false
    }
  }, [x.id, version, x.version, key])
  const now = got?.key === key ? got : null
  // The versions list stays while another version is read, so the pills do not jump.
  const [versions, setVersions] = useState<StyleFull['versions']>([])
  useEffect(() => {
    if (now?.style) setVersions(now.style.versions)
  }, [now?.style])
  const who = (by: StyleActor) => actorName(by as never, t)
  const when = (at?: string) => (at && !Number.isNaN(Date.parse(at)) ? new Date(at).toLocaleDateString(lang, { year: 'numeric', month: 'short', day: 'numeric' }) : '')
  // The newest is used from the card (Update to version N, Use in this project); here only an older version not in use.
  const inUse = !!pin && !pin.deleted && pin.id === x.id && pin.version === version
  const canUse = projectOpen && version !== x.version && !inUse
  return (
    <section aria-label={m.styleOf(x.name)} className="style-view">
      {versions.length > 0 && (
        <div role="radiogroup" aria-label={m.version} className="style-versions">
          {[...versions].reverse().map((v) => (
            <label key={v.version} className={v.version === version ? 'style-version on' : 'style-version'}>
              <input type="radio" name={`style-version-${x.id}`} checked={v.version === version} onChange={() => setVersion(v.version)} />
              <span className="style-version-n">{v.version}</span>
              <span className="style-version-change">{v.change ?? m.noChange}</span>
              <span className="style-version-by">{[v.by ? who(v.by) : '', when(v.at)].filter(Boolean).join(' · ')}</span>
            </label>
          ))}
        </div>
      )}
      {canUse && (
        <div className="style-view-actions">
          <button type="button" onClick={() => void useStyle(x.id, version)}>
            {m.useThisVersion}
          </button>
        </div>
      )}
      {now?.error ? (
        <p className="error-text"><Reason said={m.readFailed(now.error)} /></p>
      ) : now?.style ? (
        <div className="style-view-body loaded">
          <div role="document" aria-label={m.document} tabIndex={0} className="style-doc scroll-area">
            {now.style.doc.trim() ? <Markdown text={now.style.doc} headings /> : <p className="settings-hint">{m.emptyDoc}</p>}
          </div>
          {now.style.refs.length > 0 && (
            <ul aria-label={m.pictures} className="style-pictures">
              {now.style.refs.map((r) => (
                <StylePicture key={r.file} id={x.id} r={r} m={m} />
              ))}
            </ul>
          )}
          <Needs s={now.style} />
        </div>
      ) : (
        // The document box at its size, its lines in faint glass, until the style is read.
        <Skeleton kind="lines" count={6} className="style-doc style-doc-skel" label={m.loadingStyle} />
      )}
    </section>
  )
}

function StyleRow({ x, pin, open, onToggle, projectOpen }: { x: StyleEntry; pin: StylePin | null; open: boolean; onToggle: () => void; projectOpen: boolean }) {
  const m = useT().styles
  const [editing, setEditing] = useState(false)
  const [name, setName] = useState(x.name)
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const [menu, setMenu] = useState<MenuAt | null>(null)
  const [typing, setTyping] = useState(false)
  const box = useRef<HTMLInputElement>(null)
  const more = useRef<HTMLButtonElement>(null)
  const viewId = useId()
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
    setTimeout(() => more.current?.focus())
  }
  const save = async () => {
    const n = name.trim()
    if (!n || busy) return
    if (n === x.name) return stop()
    setBusy(true)
    const why = await renameStyle(x.id, n)
    setBusy(false)
    if (why) setError(why)
    else stop()
  }
  const doExport = async () => {
    const p = await askExportPath(x.name)
    if (p === 'type') setTyping(true)
    else if (p) await exportTo(x, x.version, p)
  }
  const used = pin && !pin.deleted && pin.id === x.id ? pin : null
  const items: MenuItem[] = [
    { id: 'rename', label: m.rename, run: start },
    { id: 'export', label: m.export, run: () => void doExport() },
    ...(used ? [{ id: 'stop', label: m.stopUsing, run: () => void stopUsingStyle() }] : []),
    { id: 'delete', label: m.deleteMenu, run: () => void deleteStyle(x), separatorBefore: true, danger: true },
  ]
  // The buttons inside the card do their own thing, never open or close it.
  const own = (f: () => void) => (e: MouseEvent) => {
    e.stopPropagation()
    f()
  }
  return (
    <li id={`style-${x.id}`} className="tech-row style-row" aria-label={x.name}>
      {/* The whole header opens and closes the style (a click anywhere on it); the chevron's button is its keyboard
          and screen-reader handle, with aria-expanded. */}
      <div className={open ? 'style-card open' : 'style-card'} onClick={() => !editing && onToggle()}>
        <StyleThumb x={x} />
        <div className="style-row-text">
          {editing ? (
            <input
              ref={box}
              type="text"
              aria-label={m.name}
              maxLength={80}
              value={name}
              aria-invalid={!!error}
              aria-describedby={error ? `style-rename-${x.id}` : undefined}
              onClick={(e) => e.stopPropagation()}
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
            <span id={`style-rename-${x.id}`} className="error-text look-row-error" role="alert">
              <Reason said={error} />
            </span>
          )}
          {editing && (
            <div className="style-rename-actions">
              <button type="button" onClick={own(stop)}>
                {m.cancel}
              </button>
              <button type="button" className="primary" disabled={!name.trim() || busy} onClick={own(() => void save())}>
                {m.renameSave}
              </button>
            </div>
          )}
          {x.description && <span className="settings-hint style-row-description">{x.description}</span>}
          {/* One status line: in use (brand dot; amber with Update when a newer version is kept), else the newest
              version with Use in this project when a project is open. The button wraps under the words if it must. */}
          <div className="style-status">
            {used ? (
              <span className={used.updateAvailable ? 'style-status-line used newer' : 'style-status-line used'}>{m.usedBy(used.version)}</span>
            ) : (
              <span className="style-status-line">{m.versionOf(x.version)}</span>
            )}
            {used?.updateAvailable && (
              <button type="button" className="small" onClick={own(() => void useStyle(x.id, x.version))}>
                {m.updateTo(x.version)}
              </button>
            )}
            {!used && projectOpen && (
              <button type="button" className="small" onClick={own(() => void useStyle(x.id))}>
                {m.useHere}
              </button>
            )}
          </div>
          <Grow open={typing}>
            <div onClick={(e) => e.stopPropagation()}>
              <PathField label={m.exportPath} ok={m.exportOk} onCancel={() => setTyping(false)} onPath={async (p) => (await exportTo(x, x.version, p)) && (setTyping(false), true)} />
            </div>
          </Grow>
        </div>
        <div className="style-card-tools">
          <button
            ref={more}
            type="button"
            className="style-more"
            aria-label={m.more(x.name)}
            aria-haspopup="menu"
            aria-expanded={!!menu}
            onClick={own(() => {
              const r = more.current!.getBoundingClientRect()
              setMenu({ x: r.left, y: r.bottom + 4, back: more.current })
            })}
          >
            <svg viewBox="0 0 16 16" aria-hidden="true">
              <circle cx="3.5" cy="8" r="1.3" />
              <circle cx="8" cy="8" r="1.3" />
              <circle cx="12.5" cy="8" r="1.3" />
            </svg>
          </button>
          <button
            type="button"
            className="style-toggle"
            aria-label={x.name}
            aria-expanded={open}
            aria-controls={viewId}
            onClick={own(() => !editing && onToggle())}
          >
            <svg viewBox="0 0 16 16" aria-hidden="true">
              <path d="M4 6l4 4 4-4" />
            </svg>
          </button>
        </div>
      </div>
      <Leave>{menu && <ContextMenu at={menu} label={m.more(x.name)} items={items} onClose={() => setMenu(null)} />}</Leave>
      <Grow open={open} id={viewId} className="style-row-view">
        <StyleView x={x} pin={pin} projectOpen={projectOpen} />
      </Grow>
    </li>
  )
}

export function StylesSettings() {
  const t = useT()
  const m = t.styles
  const list = useStylesList()
  const projectOpen = useStudio((s) => s.project !== null)
  // The style opened under its row (one at a time); the toast's Open may have asked for one before this was shown.
  const [open, setOpen] = useState<string | null>(wantedStyle)
  useEffect(() => {
    forgetWantedStyle()
    const on = (e: Event) => {
      forgetWantedStyle()
      setOpen((e as CustomEvent<string>).detail)
    }
    window.addEventListener(OPEN_STYLE, on)
    return () => window.removeEventListener(OPEN_STYLE, on)
  }, [])
  // The style asked for comes into view once its row is there.
  const styles = list?.styles ?? null
  const there = !!open && !!styles?.some((s) => s.id === open)
  useEffect(() => {
    if (there) document.getElementById(`style-${open}`)?.scrollIntoView?.({ block: 'nearest' })
  }, [there, open])
  const [typing, setTyping] = useState(false)
  const startImport = async () => {
    const p = await askImportPath()
    if (p === 'type') return setTyping(true)
    if (!p) return
    const id = await importFrom(p)
    if (id) setOpen(id)
  }
  const pin = list?.pin ?? null
  return (
    <fieldset className="settings-field styles-settings" aria-labelledby="settings-section-title">
      <div className="styles-top">
        <p className="settings-hint">{m.hint}</p>
        <button type="button" disabled={!projectOpen} onClick={openSaveStyle}>
          {m.saveProject}
        </button>
        <button type="button" onClick={() => void startImport()}>
          {m.import}
        </button>
      </div>
      <Grow open={typing}>
        <PathField
          label={m.importPath}
          ok={m.importOk}
          onCancel={() => setTyping(false)}
          onPath={async (p) => {
            const id = await importFrom(p)
            if (!id) return false
            setTyping(false)
            setOpen(id)
            return true
          }}
        />
      </Grow>
      {pin?.deleted && (
        <div className="style-pin style-pin-gone">
          <span className="settings-hint">{m.deletedPin(pin.name)}</span>
          <button type="button" onClick={() => void stopUsingStyle()}>
            {m.stopUsing}
          </button>
        </div>
      )}
      {styles === null && <Skeleton kind="rows" count={2} className="look-skel" label={t.loading.styles} />}
      {styles?.length === 0 && <EmptyState icon="sparkle" text={m.none} />}
      {!!styles?.length && (
        <ul aria-label={m.list} className="look-manager style-list">
          {styles.map((x) => (
            <StyleRow key={x.id} x={x} pin={pin} projectOpen={projectOpen} open={open === x.id} onToggle={() => setOpen((o) => (o === x.id ? null : x.id))} />
          ))}
        </ul>
      )}
    </fieldset>
  )
}

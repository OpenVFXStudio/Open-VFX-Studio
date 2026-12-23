// File > Save a copy: its name and folder, and whether the media files go along. Also for a project that is not open (a
// project's menu on the home screen): `useStudio.getState().setSaveCopyOf({ dir, name })`.
import { useEffect, useRef, useState, type FormEvent } from 'react'
import { api, ApiError } from '../api'
import { baseName, hasPickers, pick } from '../desktop'
import { plainError } from '../errors'
import { useT } from '../i18n'
import { HUMAN, useStudio } from '../store'
import { Backdrop } from '../ui/Backdrop'
import { useFocusBack } from '../ui/Leave'

export type ProjectAt = { dir: string; name: string }

const FORBIDDEN = /[<>:"/\\|?*]/g

/** The folder beside `dir` that is called `name`. */
export function beside(dir: string, name: string): string {
  const [, parent = '', sep = ''] = /^(.*?)([\\/])[^\\/]*[\\/]*$/.exec(dir) ?? []
  // A trailing dot or space is not kept in a Windows folder's name.
  return `${parent}${sep}${name.replace(FORBIDDEN, '-').replace(/[. ]+$/, '')}`
}

/** `Film copy`, `Film copy 2`…: the first whose folder beside `of` no recent project has. */
export function freeCopy(of: ProjectAt, copyOf: (name: string) => string, taken: readonly string[]): string {
  const same = (p: string) => p.replace(/\\/g, '/').toLowerCase()
  const all = new Set(taken.map(same))
  for (let n = 1; ; n++) {
    const name = n === 1 ? copyOf(of.name) : `${copyOf(of.name)} ${n}`
    if (!all.has(same(beside(of.dir, name)))) return name
  }
}

export function SaveCopyDialog({ of, onClose }: { of: ProjectAt; onClose: () => void }) {
  const m = useT()
  const w = m.timelines.saveCopy
  const lang = useStudio((s) => s.lang)
  const [name, setName] = useState(() => freeCopy(of, m.timelines.copyOf, []))
  /** The person gave it a name: none is put in its place any more. */
  const typed = useRef(false)
  /** The folder the person chose; until then the one beside the project, called as the copy is. */
  const [chosen, setChosen] = useState<string | null>(null)
  const [media, setMedia] = useState(false)
  const [busy, setBusy] = useState(false)
  const [problem, setProblem] = useState<string | null>(null)
  const ref = useRef<HTMLDivElement>(null)
  useFocusBack(ref, () => ref.current?.querySelector<HTMLInputElement>('input'))
  useEffect(() => {
    let here = true
    api
      .get<{ projects?: { dir: string }[] }>('/api/recent')
      .then((r) => here && !typed.current && setName(freeCopy(of, m.timelines.copyOf, (r.projects ?? []).map((p) => p.dir))))
      .catch(() => {})
    return () => {
      here = false
    }
    // Once, when it opens.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])

  const dir = chosen ?? beside(of.dir, name.trim())
  const ready = name.trim() !== '' && dir.trim() !== '' && !busy
  const choose = async () => {
    const [d] = await pick({ kind: 'newProject', lang })
    if (!d) return
    setChosen(d)
    if (!typed.current) setName(baseName(d))
  }
  const submit = async (e: FormEvent) => {
    e.preventDefault()
    if (!ready) return
    setBusy(true)
    setProblem(null)
    try {
      const st = useStudio.getState()
      if (st.dir === of.dir) await st.sendHeld()
      const made = await api.post<ProjectAt>('/api/project/copy', { dir: of.dir, to: dir.trim(), name: name.trim(), ...(media ? { media } : {}), actor: HUMAN })
      useStudio.getState().showToast(w.done(made.name), { open: { dir: made.dir } })
      onClose()
    } catch (err) {
      setProblem(err instanceof ApiError && err.error.code === 'NotEmpty' ? w.notEmpty : plainError(err, m))
      setBusy(false)
    }
  }

  return (
    <Backdrop onClose={onClose}>
      <div
        ref={ref}
        role="dialog"
        aria-modal="true"
        aria-labelledby="save-copy-title"
        tabIndex={-1}
        className="dialog new-project"
        onClick={(e) => e.stopPropagation()}
        onKeyDown={(e) => {
          if (e.key !== 'Escape') return
          e.stopPropagation()
          onClose()
        }}
      >
        <h2 id="save-copy-title">{w.title}</h2>
        <form onSubmit={(e) => void submit(e)}>
          <div className="dialog-body scroll-area np-fields">
            <label htmlFor="sc-name">{m.newProject.name}</label>
            <input
              id="sc-name"
              value={name}
              onChange={(e) => {
                setName(e.target.value)
                typed.current = true
              }}
            />
            <label htmlFor="sc-dir">{m.newProject.folder}</label>
            <div className="np-row">
              <input id="sc-dir" value={dir} placeholder={m.newProject.folderHint} onChange={(e) => setChosen(e.target.value)} />
              {hasPickers() && (
                <button type="button" onClick={() => void choose()}>
                  {m.newProject.choose}
                </button>
              )}
            </div>
            <label className="export-check" title={w.mediaHint}>
              <input type="checkbox" checked={media} onChange={(e) => setMedia(e.target.checked)} />
              {w.media}
            </label>
            {problem && <p role="alert">{problem}</p>}
          </div>
          <div className="np-actions">
            <button type="button" onClick={onClose}>
              {m.newProject.cancel}
            </button>
            <button type="submit" className="primary" disabled={!ready} aria-busy={busy}>
              {busy ? w.saving : w.save}
            </button>
          </div>
        </form>
      </div>
    </Backdrop>
  )
}

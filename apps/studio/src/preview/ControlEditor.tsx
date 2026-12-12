// The control editor (plan 2d, Decision 11): a tool over the preview with its own bar, like the subject picker. The bar
// has the kind, the guide's strength, Show map / Show reference, Make again with the kind's settings (depth, edges, soft
// edges, normals), Cancel and Done; Escape leaves and focus goes back to what opened it. A pose's joints are dots to drag
// (kept on the picture: 0–1), to remove (right-click, or choose and press Delete; a person with no joints left goes), and
// to place again (a missing joint in the side list, then a click on the picture); + Person and Remove person. Done
// sends the joints (the core draws the map again: one undo brings the old one back). Hands and face (DWPose) are kept
// as they were: only body joints are edited here.
import { useEffect, useRef, useState, type KeyboardEvent as ReactKeyboardEvent, type MouseEvent as ReactMouseEvent, type PointerEvent as ReactPointerEvent } from 'react'
import { api, assetUrl, getMediaToken } from '../api'
import { useT } from '../i18n'
import { useStudio } from '../store'
import { askConfirm } from '../ui/ConfirmDialog'
import {
  addPerson, closeControlEditor, COLORS, editFailText, failText, LIMBS, lonePerson, mapOrigin, moveJoint, onPicture, patchGuide, remake, removeJoint, removePerson, sendPose,
  type ControlInfo, type Pose,
} from '../controls'
import { MAX, num, STEP } from '../panels/GenerateAddons'

/** The settings Make again takes for a kind: number fields with their range. */
const SETTINGS: Record<string, { key: string; word: 'low' | 'high' | 'softness'; min: number; max: number; step: number }[]> = {
  edges: [
    { key: 'low', word: 'low', min: 0, max: 255, step: 1 },
    { key: 'high', word: 'high', min: 0, max: 255, step: 1 },
  ],
  softedge: [{ key: 'strength', word: 'softness', min: 0, max: 1, step: 0.05 }],
  depth: [],
  normal: [],
}
const NUDGE = 0.01
/** How far a held joint must move (px) before it is dragged rather than only chosen. */
const DRAG_PX = 3

export function ControlEditor() {
  const edit = useStudio((s) => s.controlEdit)
  if (!edit) return null
  return <Editor key={edit.asset} asset={edit.asset} model={edit.model} guideKey={edit.key} />
}

function Editor({ asset, model, guideKey }: { asset: string; model?: string; guideKey?: string }) {
  const t = useT()
  const m = t.control
  const map = useStudio((s) => s.project?.assets[asset])
  const assets = useStudio((s) => s.project?.assets)
  const guide = useStudio((s) => (model && guideKey ? s.guides[model]?.find((g) => g.key === guideKey) : undefined))
  const jobs = useStudio((s) => s.jobs)
  const [info, setInfo] = useState<ControlInfo | null>(null)
  const [pose, setPose] = useState<Pose | null>(null)
  const [changed, setChanged] = useState(false)
  const [person, setPerson] = useState(0)
  const [chosen, setChosen] = useState<{ person: number; joint: number } | null>(null)
  const [placing, setPlacing] = useState<number | null>(null)
  const [show, setShow] = useState<'map' | 'reference' | null>(null)
  const [settings, setSettings] = useState<Record<string, number | null>>({})
  const [remaking, setRemaking] = useState<string | null>(null)
  /** Done's post is on its way, then the redraw job it started (the editor leaves when it ends). */
  const [sending, setSending] = useState(false)
  const [saving, setSaving] = useState<string | null>(null)
  const [error, setError] = useState<string | null>(null)
  /** Asked to read the map again (its path changed from outside, or Load the new map). */
  const [reads, setReads] = useState(0)
  /** The map changed from outside while the person had edits of their own: they choose. */
  const [stale, setStale] = useState(false)
  /** The map's picture the editor read (its path): another one means an undo or another editor changed it. */
  const readPath = useRef<string | null>(null)
  const root = useRef<HTMLDivElement>(null)
  /** Leaving (Escape, Cancel) with pose edits not sent yet asks first; with none it leaves at once. */
  const dirty = useRef(false)
  const asking = useRef(false)
  const leave = async () => {
    if (asking.current) return
    if (dirty.current) {
      asking.current = true
      const go = await askConfirm(t.control.discard, t.control.discardOk, t.control.keepEditing, true)
      asking.current = false
      if (!go) return
    }
    closeControlEditor()
  }
  const leaveRef = useRef(leave)
  leaveRef.current = leave
  const [mt, setMt] = useState<string | null>(null)
  const box = useRef<HTMLDivElement>(null)
  const doneRef = useRef<HTMLButtonElement>(null)
  /** A joint held down: where the pointer went down, and whether it has moved past the threshold yet. */
  const drag = useRef<{ person: number; joint: number; x: number; y: number; moved: boolean } | null>(null)

  // Focus moves in; it goes back to what opened the editor when it closes.
  useEffect(() => {
    const before = document.activeElement as HTMLElement | null
    doneRef.current?.focus()
    return () => {
      if (before && before.isConnected) before.focus()
    }
  }, [])
  useEffect(() => {
    void getMediaToken().then(setMt).catch(() => undefined)
    // Escape from outside the editor leaves it, unless another dialog is open over it (Settings, the model library, the
    // agent window): that Escape is the dialog's.
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== 'Escape' || e.defaultPrevented) return
      const mine = root.current
      const target = e.target instanceof Element ? e.target : null
      const other = (d: Element | null) => !!d && d !== mine && !mine?.contains(d)
      if (other(target?.closest('[role="dialog"], [role="alertdialog"]') ?? null)) return
      if ([...document.querySelectorAll('[aria-modal="true"]')].some(other)) return
      void leaveRef.current()
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [])
  useEffect(() => {
    let live = true
    api
      .get<ControlInfo>(`/api/controls/${encodeURIComponent(asset)}`)
      .then((r) => {
        if (!live) return
        readPath.current = r.path
        setInfo(r)
        setPose(r.pose ?? null)
        setChanged(false)
        setStale(false)
        setChosen(null)
        setPlacing(null)
        setSettings(Object.fromEntries(Object.entries(r.settings ?? {}).filter(([, v]) => typeof v === 'number')) as Record<string, number>)
      })
      .catch((e) => {
        if (!live) return
        useStudio.getState().showToast(`${m.loadFailed} ${failText(e)}`)
        closeControlEditor()
      })
    return () => {
      live = false
    }
  }, [asset, m.loadFailed, reads])

  // The map changed from outside (an undo, the agent, another remake): read it again, or, with edits of its own, say so
  // and let the person choose (Done would draw stale joints over it). A map that is gone (its making undone) closes.
  const nowPath = map?.path
  const hasProject = useStudio((s) => !!s.project)
  useEffect(() => {
    if (hasProject && !nowPath) {
      closeControlEditor()
      return
    }
    if (!nowPath || readPath.current === null || nowPath === readPath.current || sending || saving) return
    readPath.current = nowPath
    if (changed) setStale(true)
    else setReads((n) => n + 1)
  }, [nowPath, hasProject, changed, sending, saving])
  // Pose edits not sent yet: Escape and Cancel ask first, and Generate for this model waits (the store says so).
  useEffect(() => {
    dirty.current = changed
    useStudio.setState((s) => (s.controlEdit?.asset === asset && !!s.controlEdit.dirty !== changed ? { controlEdit: { ...s.controlEdit, dirty: changed } } : {}))
  }, [changed, asset])
  // Its guide removed: the editor goes with it.
  const hadGuide = useRef(false)
  useEffect(() => {
    if (guide) hadGuide.current = true
    else if (hadGuide.current) closeControlEditor()
  }, [guide])

  const kind = info?.kind ?? ((map?.meta as { control?: { kind?: string } } | undefined)?.control?.kind as ControlInfo['kind'] | undefined)
  const isPose = kind === 'pose'
  const shown = show ?? (isPose ? 'reference' : 'map')
  const ref = info?.of ?? map?.of
  const pictureId = shown === 'reference' && ref ? ref : asset
  const picture = useStudio((s) => s.project?.assets[pictureId])
  const W = pose?.width ?? map?.width ?? 1
  const H = pose?.height ?? map?.height ?? 1
  const running = (id: string | null) => !!id && jobs.some((j) => j.id === id && (j.state === 'queued' || j.state === 'running'))
  const busy = running(remaking)
  const savingNow = sending || running(saving)

  // The jobs the editor started: a redraw that ends closes the editor; one that fails says why here.
  useEffect(() => {
    const s = saving ? jobs.find((j) => j.id === saving) : undefined
    if (s?.state === 'done') closeControlEditor()
    else if (s?.state === 'failed') {
      setError(s.error ?? '')
      setSaving(null)
    }
    const r = remaking ? jobs.find((j) => j.id === remaking) : undefined
    if (r?.state === 'failed') {
      setError(r.error ?? '')
      setRemaking(null)
    }
  }, [jobs, saving, remaking])

  const at = (e: { clientX: number; clientY: number }) => {
    const r = box.current!.getBoundingClientRect()
    return { x: onPicture((e.clientX - r.left) / (r.width || 1)), y: onPicture((e.clientY - r.top) / (r.height || 1)) }
  }
  const change = (next: Pose) => {
    setPose(next)
    setChanged(true)
  }
  const removeAt = (p: number, j: number) => {
    if (!pose) return
    const next = removeJoint(pose, p, j)
    change(next)
    setChosen(null)
    if (next.people.length !== pose.people.length) setPerson(Math.max(0, Math.min(person, next.people.length - 1)))
  }
  const down = (e: ReactPointerEvent, p: number, j: number) => {
    if (e.button !== 0) return
    e.preventDefault()
    e.stopPropagation()
    drag.current = { person: p, joint: j, x: e.clientX, y: e.clientY, moved: false }
    setChosen({ person: p, joint: j })
    setPerson(p)
    ;(e.currentTarget as Element & { setPointerCapture?: (id: number) => void }).setPointerCapture?.(e.pointerId)
  }
  const move = (e: ReactPointerEvent) => {
    const d = drag.current
    if (!d || !pose) return
    // A press that stays within a few pixels only chooses the joint.
    if (!d.moved && Math.hypot(e.clientX - d.x, e.clientY - d.y) < DRAG_PX) return
    d.moved = true
    const { x, y } = at(e)
    change(moveJoint(pose, d.person, d.joint, x, y))
  }
  const up = (e: ReactPointerEvent) => {
    if (drag.current) move(e)
    drag.current = null
  }
  const place = (e: ReactMouseEvent) => {
    if (placing === null || !pose) return
    const { x, y } = at(e)
    if (pose.people.length === 0) change(lonePerson(pose, placing, x, y))
    else change(moveJoint(pose, person, placing, x, y))
    setPlacing(null)
  }
  /** Every key pressed in the editor stays in it (the preview's arrows, J/K/L and Space must not act behind it): Tab
   *  keeps focus inside, Escape leaves, Delete and the arrows work on the chosen joint. */
  const key = (e: ReactKeyboardEvent) => {
    e.stopPropagation()
    if (e.key === 'Escape') {
      e.preventDefault()
      void leave()
      return
    }
    if (e.key === 'Tab') {
      const all = [...(root.current?.querySelectorAll<HTMLElement>('button:not([disabled]), input:not([disabled]), [tabindex="0"]') ?? [])]
      if (all.length === 0) return
      const i = all.indexOf(document.activeElement as HTMLElement)
      const next = e.shiftKey ? (i <= 0 ? all.length - 1 : i - 1) : i === -1 || i === all.length - 1 ? 0 : i + 1
      e.preventDefault()
      all[next]!.focus()
      return
    }
    const tag = (e.target as HTMLElement).tagName
    if (tag === 'INPUT' || !pose || !chosen) return
    if (e.key === 'Delete' || e.key === 'Backspace') {
      e.preventDefault()
      removeAt(chosen.person, chosen.joint)
      return
    }
    const step = e.shiftKey ? NUDGE * 5 : NUDGE
    const d = { ArrowLeft: [-step, 0], ArrowRight: [step, 0], ArrowUp: [0, -step], ArrowDown: [0, step] }[e.key]
    const pt = pose.people[chosen.person]?.body[chosen.joint]
    if (d && pt) {
      e.preventDefault()
      change(moveJoint(pose, chosen.person, chosen.joint, pt[0] + d[0]!, pt[1] + d[1]!))
    }
  }
  const done = async () => {
    if (savingNow) return
    if (!(isPose && changed && pose)) {
      closeControlEditor()
      return
    }
    setSending(true)
    setError(null)
    try {
      setSaving((await sendPose(asset, pose)).id)
    } catch (e) {
      useStudio.getState().showToast(editFailText(e))
    } finally {
      setSending(false)
    }
  }
  const again = async () => {
    const fields = SETTINGS[kind ?? ''] ?? []
    const body = Object.fromEntries(fields.filter((f) => settings[f.key] !== null && settings[f.key] !== undefined).map((f) => [f.key, settings[f.key]]))
    setError(null)
    try {
      setRemaking((await remake(asset, body)).id)
    } catch (e) {
      useStudio.getState().showToast(editFailText(e))
    }
  }

  const names = m.jointNames
  const current = pose?.people[person]
  const strengthMax = MAX[kind === 'reference' ? 'ipadapter' : 'controlnet']
  // Only kinds with settings have Make again: the same model on the same picture makes the same depth or normal map.
  const fields = kind && SETTINGS[kind]?.length ? SETTINGS[kind] : undefined
  const origin = mapOrigin(map, assets)
  const hint = placing !== null ? m.place(names[placing] ?? '') : busy ? m.making : savingNow ? m.saving : isPose ? m.hint : ''

  return (
    <div ref={root} data-testid="control-editor" className="control-editor" role="dialog" aria-modal="true" aria-label={m.title} onKeyDown={key}>
      <div className="control-main">
      <div className="control-stage">
        <div
          ref={box}
          data-testid="control-picture"
          className={placing !== null ? 'control-picture placing' : 'control-picture'}
          style={{ aspectRatio: `${W} / ${H}`, width: `min(100cqw, calc(100cqh * ${W / H}))` }}
          onPointerMove={move}
          onPointerUp={up}
          onClick={place}
        >
          {mt && picture && <img alt="" draggable={false} src={`${assetUrl(picture.id, 'original', mt)}&v=${encodeURIComponent(picture.path)}`} />}
          {pose && (
            <svg className="control-limbs" viewBox="0 0 1 1" preserveAspectRatio="none" aria-hidden="true">
              {pose.people.flatMap((p, pi) =>
                LIMBS.map(([a, b], li) => {
                  const pa = p.body[a]
                  const pb = p.body[b]
                  return pa && pb ? <line key={`${pi}-${li}`} x1={pa[0]} y1={pa[1]} x2={pb[0]} y2={pb[1]} stroke={COLORS[li]} /> : null
                }),
              )}
            </svg>
          )}
          {pose?.people.map((p, pi) =>
            p.body.map((pt, j) =>
              pt ? (
                <button
                  key={`${pi}-${j}`}
                  type="button"
                  className={chosen?.person === pi && chosen.joint === j ? 'control-joint on' : pi === person ? 'control-joint mine' : 'control-joint'}
                  style={{ left: `${pt[0] * 100}%`, top: `${pt[1] * 100}%`, background: COLORS[j] }}
                  aria-label={m.joint(names[j] ?? String(j), pi + 1)}
                  aria-pressed={chosen?.person === pi && chosen.joint === j}
                  onPointerDown={(e) => down(e, pi, j)}
                  onClick={(e) => {
                    e.stopPropagation()
                    setChosen({ person: pi, joint: j })
                    setPerson(pi)
                  }}
                  onContextMenu={(e) => {
                    e.preventDefault()
                    e.stopPropagation()
                    removeAt(pi, j)
                  }}
                />
              ) : null,
            ),
          )}
        </div>
      </div>
      {isPose && pose && (
        <aside className="control-side scroll-area" aria-label={m.people}>
          <div className="gen-pills" role="radiogroup" aria-label={m.people}>
            {pose.people.map((_, i) => (
              <label key={i} className={i === person ? 'gen-pill on' : 'gen-pill'}>
                <input type="radio" name="control-person" checked={i === person} onChange={() => setPerson(i)} />
                {m.person(i + 1)}
              </label>
            ))}
          </div>
          <div className="control-side-actions">
            <button
              type="button"
              onClick={() => {
                change(addPerson(pose))
                setPerson(pose.people.length)
              }}
            >
              {m.addPerson}
            </button>
            <button
              type="button"
              disabled={!current}
              onClick={() => {
                change(removePerson(pose, person))
                setPerson(Math.max(0, person - 1))
                setChosen(null)
              }}
            >
              {m.removePerson}
            </button>
          </div>
          {(!current || current.body.some((x) => !x)) && (
            <>
              <p className="control-side-title">{m.joints}</p>
              <ul className="control-missing">
                {names.map((n, j) =>
                  !current || !current.body[j] ? (
                    <li key={j}>
                      <button type="button" aria-pressed={placing === j} onClick={() => setPlacing(placing === j ? null : j)}>
                        {m.placeJoint(n)}
                      </button>
                    </li>
                  ) : null,
                )}
              </ul>
            </>
          )}
        </aside>
      )}
      </div>
      <div className={busy || savingNow ? 'control-bar sweep' : 'control-bar'} role="toolbar" aria-label={m.title}>
        <span className="control-kind">{kind ? t.generate.guides.kinds[kind] : ''}</span>
        {origin && <span className="control-from">{t.generate.guides.from(origin.name, origin.time)}</span>}
        {guide && model && guideKey && (
          <label className="control-strength">
            <span>{m.strength}</span>
            <input
              type="range"
              aria-label={m.strength}
              min={0}
              max={strengthMax}
              step={STEP}
              value={guide.strength ?? ''}
              onChange={(e) => patchGuide(model, guideKey, { strength: num(e.target.value) })}
            />
          </label>
        )}
        <div className="gen-pills" role="radiogroup" aria-label={m.showMap}>
          {(['map', 'reference'] as const).map((v) => (
            <label key={v} className={shown === v ? 'gen-pill on' : 'gen-pill'}>
              <input type="radio" name="control-show" checked={shown === v} disabled={v === 'reference' && !ref} onChange={() => setShow(v)} />
              {v === 'map' ? m.showMap : m.showReference}
            </label>
          ))}
        </div>
        {fields &&
          fields.map((f) => (
            <label key={f.key} className="control-setting">
              <span>{m[f.word]}</span>
              <input
                type="number"
                aria-label={m[f.word]}
                min={f.min}
                max={f.max}
                step={f.step}
                value={settings[f.key] ?? ''}
                onChange={(e) => setSettings((s) => ({ ...s, [f.key]: num(e.target.value) }))}
              />
            </label>
          ))}
        {fields && (
          <button type="button" disabled={busy} onClick={() => void again()}>
            {m.makeAgain}
          </button>
        )}
        <span className="control-hint">{hint}</span>
        {stale && (
          <span className="control-stale" role="alert">
            {m.changed}{' '}
            <button type="button" onClick={() => setReads((n) => n + 1)}>
              {m.loadNew}
            </button>
          </span>
        )}
        {error !== null && (
          <span className="control-error error-text" role="alert">
            {m.failed} {error}
          </span>
        )}
        <button type="button" onClick={() => void leave()}>
          {m.cancel}
        </button>
        <button ref={doneRef} type="button" className="primary" disabled={savingNow} onClick={() => void done()}>
          {m.done}
        </button>
      </div>
    </div>
  )
}

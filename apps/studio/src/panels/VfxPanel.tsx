// Masks and compositing, in the inspector's Effects tab under the clip's effects (spec: Open-VFX-Studio-dev specs/2026-12-07-vfx-compositing-design.md): for the selected clip, its mask
// (settings, range, remove), the ways to make one (Select subject on the preview, Cut out person, find by words),
// and the effects (Subject on top, Replace background, Remove object). The same core actions the agent's tools use.
import { useEffect, useState } from 'react'
import { api, ApiError } from '../api'
import { plainError, plainRefusal } from '../errors'
import { useT } from '../i18n'
import { displayName } from '../media'
import { agentBusy, HUMAN, useStudio, type FrameBox } from '../store'
import { cropStyle, removeTarget, startPick } from '../vfx'
import { addBlurOps, middleRegion } from '../blur'
import { clipLength, type BlurItem } from '@ovs/project'
import { openLibrary } from '../workspace/state'
import { EmptyState } from './EmptyState'
import { Thumb } from './MediaPanel'

type Found = { id: number; label: string; score: number; box: FrameBox; /** The object's box on the found picture (0..1). */ crop?: FrameBox }
type FoundSet = { item: string; objects: Found[]; image: string; /** The found picture's size. */ size?: { w: number; h: number } }

/** A found object's thumbnail box (px). */
const THUMB_W = 48
const THUMB_H = 36

const clock = (sec: number) => `${Math.floor(sec / 60)}:${String(Math.floor(sec % 60)).padStart(2, '0')}`

export function VfxPanel() {
  const m = useT()
  const s = useStudio()
  const [needs, setNeeds] = useState<{ id: string; message: string } | null>(null)
  const [query, setQuery] = useState('')
  const [foundSet, setFound] = useState<FoundSet | null>(null)
  const [running, setBusy] = useState(false)
  // A request in flight, or an agent at work (its edits come first; the bar offers Stop).
  const busy = useStudio(agentBusy) || running
  const [bg, setBg] = useState('')
  const selected = s.selection[0] ?? null

  // Leaving the clip (or the tab) takes its found object's mark off the preview, and what Remove object would act on.
  useEffect(
    () => () => useStudio.setState((st) => ({ vfxShow: null, vfxTarget: st.vfxTarget?.from === 'find' ? null : st.vfxTarget })),
    [selected],
  )

  const seq = s.currentSequence ? s.sequences.get(s.currentSequence) : undefined
  const item = seq?.tracks.flatMap((t) => t.items).find((i) => i.id === selected)
  if (!item || !s.project) return <EmptyState icon="wand" text={m.vfx.noClip} />
  if (item.type !== 'clip' || s.project.assets[item.asset]?.kind === 'audio') return <EmptyState icon="wand" text={m.vfx.notPicture} />
  const project = s.project
  const fps = project.fps
  const clip = item
  const atSec = s.playhead / fps
  const base = { item: clip.id, sequence: s.currentSequence, actor: HUMAN }

  const run = async (fn: () => Promise<unknown>, started = true) => {
    setNeeds(null)
    setBusy(true)
    try {
      await fn()
      if (started) s.showToast(m.vfx.started)
    } catch (e) {
      if (e instanceof ApiError && e.error.code === 'NeedsModel' && e.error.item) setNeeds({ id: e.error.item, message: plainRefusal(e.error, m) })
      else s.showToast(plainError(e, m))
    } finally {
      setBusy(false)
    }
  }

  const mask = clip.mask
  const maskAsset = mask ? project.assets[mask.asset] : undefined
  const shown = { from: clip.in / fps, to: clip.out / fps }
  const outside = !!maskAsset && project.assets[clip.asset]?.kind !== 'image' && (shown.from < (maskAsset.maskFromSec ?? 0) - 1e-6 || shown.to > (maskAsset.maskToSec ?? 0) + 1e-6)
  const setMask = (patch: Record<string, unknown>) => run(() => api.post('/api/vfx/mask/set', { ...base, ...patch }), false)
  const offers = s.vfxOffers.filter((o) => o.item === clip.id)
  // What can go behind the subject: pictures and videos (not masks, guide maps or the clip's own file).
  const pictures = Object.values(project.assets).filter((a) => (a.kind === 'image' || a.kind === 'video') && a.role !== 'mask' && a.role !== 'control' && a.id !== clip.asset)

  const found = foundSet?.item === clip.id ? foundSet : null
  const target = s.vfxTarget?.item === clip.id ? s.vfxTarget : null
  const chosen = target?.from === 'find' ? target.n : undefined
  const show = (o: Found) => useStudio.setState({ vfxShow: { item: clip.id, box: o.box, n: o.id } })
  // Back to the chosen object's mark, or none.
  const unshow = () => {
    const c = found?.objects.find((o) => o.id === chosen)
    useStudio.setState({ vfxShow: c ? { item: clip.id, box: c.box, n: c.id } : null })
  }
  const choose = (o: Found) => {
    useStudio.setState({ vfxTarget: { item: clip.id, target: { box: o.box }, atSec, from: 'find', n: o.id }, vfxShow: { item: clip.id, box: o.box, n: o.id } })
  }
  const thumb = (o: Found) => {
    if (!found?.image || !o.crop || !found.size) return null
    return <span data-testid={`found-thumb-${o.id}`} className="found-thumb" aria-hidden="true" style={{ backgroundImage: `url("data:image/png;base64,${found.image}")`, ...cropStyle(o.crop, found.size.w, found.size.h, THUMB_W, THUMB_H) }} />
  }

  return (
    <div className="vfx-panel">
      {offers.map((o) => (
        <div key={o.id} className="vfx-offer">
          <span>{m.vfx.offer(o.by)}</span>
          <button type="button" className="primary" onClick={() => void run(() => api.post(`/api/vfx/offers/${encodeURIComponent(o.id)}/apply`, {}), false)}>
            {m.vfx.applyOffer}
          </button>
          <button type="button" onClick={() => void api.post(`/api/vfx/offers/${encodeURIComponent(o.id)}/dismiss`, {}).catch(() => undefined)}>
            {m.vfx.dismiss}
          </button>
        </div>
      ))}

      {needs && (
        <div className="vfx-needs" role="alert">
          <span>{needs.message}</span>
          <button type="button" className="primary" onClick={() => void run(() => api.post(`/api/models/${encodeURIComponent(needs.id)}/install`, { actor: HUMAN }))}>
            {m.vfx.install}
          </button>
        </div>
      )}

      <section aria-label={m.vfx.mask}>
        <h3>{m.vfx.mask}</h3>
        {mask ? (
          <>
            {outside && maskAsset && <p className="vfx-warn">{m.vfx.range(clock(Math.max(shown.from, maskAsset.maskFromSec ?? 0)), clock(Math.min(shown.to, maskAsset.maskToSec ?? 0)))}</p>}
            <label className="vfx-row">
              <input type="checkbox" checked={mask.invert} onChange={(e) => void setMask({ invert: e.target.checked })} />
              {m.vfx.invert}
            </label>
            <label className="vfx-row">
              <span>{m.vfx.feather}</span>
              {/* Keyed by clip and value: switching clips or undoing shows the clip's own setting. */}
              <input key={`f-${clip.id}-${mask.asset}-${mask.feather}`} type="range" min={0} max={50} step={1} defaultValue={mask.feather} onPointerUp={(e) => void setMask({ feather: Number((e.target as HTMLInputElement).value) })} onKeyUp={(e) => void setMask({ feather: Number((e.target as HTMLInputElement).value) })} />
            </label>
            <label className="vfx-row">
              <span>{m.vfx.grow}</span>
              <input key={`g-${clip.id}-${mask.asset}-${mask.grow}`} type="range" min={-20} max={20} step={1} defaultValue={mask.grow} onPointerUp={(e) => void setMask({ grow: Number((e.target as HTMLInputElement).value) })} onKeyUp={(e) => void setMask({ grow: Number((e.target as HTMLInputElement).value) })} />
            </label>
            <button type="button" onClick={() => void setMask({ remove: true })}>
              {m.vfx.removeMask}
            </button>
          </>
        ) : (
          <p className="muted">{m.vfx.noMask}</p>
        )}
      </section>

      <section aria-label={m.vfx.makeMask}>
        <h3>{m.vfx.makeMask}</h3>
        <div className="vfx-actions">
          <button type="button" disabled={busy} onClick={() => void run(() => startPick(clip.id), false)}>
            {m.vfx.tool}
          </button>
          <button type="button" disabled={busy} onClick={() => void run(() => api.post('/api/vfx/mask', { ...base, method: 'cutout' }))}>
            {m.vfx.cutout}
          </button>
        </div>
        <form
          className="vfx-find"
          onSubmit={(e) => {
            e.preventDefault()
            if (!query.trim()) return
            void run(async () => {
              const r = await api.post<Omit<FoundSet, 'item'>>('/api/vfx/find', { item: clip.id, sequence: s.currentSequence, query: query.trim(), atSec })
              setFound({ ...r, item: clip.id })
              // A new search: the last one's choice and mark go.
              useStudio.setState((st) => ({ vfxShow: null, vfxTarget: st.vfxTarget?.from === 'find' ? null : st.vfxTarget }))
            }, false)
          }}
        >
          <input type="text" aria-label={m.vfx.findLabel} placeholder={m.vfx.findLabel} value={query} onChange={(e) => setQuery(e.target.value)} />
          <button type="submit" disabled={busy || !query.trim()}>
            {m.vfx.find}
          </button>
        </form>
        <p className="muted">{m.vfx.findHint}</p>
        {found && (
          <div className="vfx-found">
            {found.image && <img alt="" src={`data:image/png;base64,${found.image}`} />}
            {found.objects.length === 0 && <p className="muted">{m.vfx.nothingFound}</p>}
            <ul>
              {found.objects.map((o) => {
                const percent = Math.round(o.score * 100)
                return (
                  <li key={o.id} className={chosen === o.id ? 'chosen' : undefined} onMouseEnter={() => show(o)} onMouseLeave={unshow}>
                    <button type="button" className="found-pick" aria-pressed={chosen === o.id} aria-label={m.vfx.foundName(o.id, o.label, percent)} onClick={() => choose(o)} onFocus={() => show(o)} onBlur={unshow}>
                      {thumb(o)}
                      <span className="found-name">{m.vfx.match(o.id, o.label)}</span>
                      <span className="found-score">{percent}%</span>
                    </button>
                    <button type="button" disabled={busy} aria-label={m.vfx.maskN(o.id)} onClick={() => void run(() => api.post('/api/vfx/mask', { ...base, method: 'select', atSec, target: { box: o.box } }))}>
                      {m.vfx.mask}
                    </button>
                    <button type="button" disabled={busy} aria-label={m.vfx.removeN(o.id)} onClick={() => void run(() => api.post('/api/vfx/remove-object', { ...base, atSec, target: { box: o.box } }))}>
                      {m.vfx.removeOne}
                    </button>
                  </li>
                )
              })}
            </ul>
            <p className="muted">{m.vfx.flicker}</p>
          </div>
        )}
      </section>

      <section aria-label={m.vfx.effects}>
        <h3>{m.vfx.effects}</h3>
        <button type="button" disabled={busy} onClick={() => void run(() => api.post('/api/vfx/subject-on-top', base))}>
          {m.vfx.subjectOnTop}
        </button>
        <p className="muted">{m.vfx.subjectOnTopHint}</p>
        <div role="radiogroup" aria-label={m.vfx.background} className="vfx-bgs">
          {pictures.map((a) => (
            <button key={a.id} type="button" role="radio" aria-checked={bg === a.id} className="vfx-bg" title={a.path} onClick={() => setBg(a.id)}>
              <Thumb asset={a} />
              <span className="vfx-bg-name">{displayName(a)}</span>
            </button>
          ))}
        </div>
        {pictures.length === 0 && <p className="muted">{m.vfx.noBackgrounds}</p>}
        <div className="vfx-row">
          <button type="button" disabled={busy || !pictures.some((a) => a.id === bg)} onClick={() => void run(() => api.post('/api/vfx/replace-background', { ...base, asset: bg }))}>
            {m.vfx.replaceBg}
          </button>
          <button type="button" className="link" onClick={() => openLibrary('generate')}>
            {m.vfx.makeBg}
          </button>
        </div>
        <button type="button" disabled={busy || !target} onClick={() => void run(() => removeTarget(clip.id))}>
          {m.vfx.removeObject}
        </button>
        <p className="muted">{!target ? m.vfx.removeNone : target.from === 'pick' ? m.vfx.removePicked : m.vfx.removeFound(target.n ?? 0)}</p>
      </section>

      <section aria-label={m.vfx.hideArea}>
        <h3>{m.vfx.hideArea}</h3>
        <div className="vfx-actions">
          <button type="button" disabled={busy} onClick={() => hideArea('blur')}>
            {m.vfx.blurArea}
          </button>
          <button type="button" disabled={busy} onClick={() => hideArea('pixelate')}>
            {m.vfx.pixelateArea}
          </button>
        </div>
        <p className="muted">{m.vfx.hideAreaHint}</p>
      </section>
    </div>
  )

  /** A blur item over the clip's time, in the middle of the frame; selected, so the preview shows its box. */
  function hideArea(kind: BlurItem['kind']) {
    const { ops, id } = addBlurOps(s.currentSequence ?? '', seq?.tracks ?? [], { start: clip.start, duration: clipLength(clip) }, middleRegion(project), kind, 'Blur')
    void s.applyLocal(ops)
    s.setSelection([id])
  }
}

/** A selected blur item's settings: Blur | Pixelate, strength, delete. Its box is edited on the preview. */
export function BlurSettings({ item, sequence }: { item: BlurItem; sequence: string }) {
  const m = useT()
  const held = useStudio(agentBusy)
  const set = (patch: { kind?: BlurItem['kind']; strength?: number }) =>
    void useStudio.getState().applyLocal([{ op: 'setItem', sequence, item: item.id, patch, expect: item.version }])
  const commit = (v: number) => {
    if (v !== item.strength) set({ strength: v })
  }
  return (
    <div className="vfx-panel">
      <section aria-label={m.vfx.area}>
        <h3>{m.vfx.area}</h3>
        <div role="radiogroup" aria-label={m.vfx.areaKind} className="gen-pills">
          {(['blur', 'pixelate'] as const).map((k) => (
            <label key={k} className={item.kind === k ? 'gen-pill on' : 'gen-pill'}>
              <input type="radio" name={`blur-kind-${item.id}`} checked={item.kind === k} disabled={held} onChange={() => set({ kind: k })} />
              {m.timeline.blurKind[k]}
            </label>
          ))}
        </div>
        <label className="vfx-row">
          <span>{m.vfx.strength}</span>
          {/* Keyed by item and value: an undo or another item shows its own strength. */}
          <input
            key={`s-${item.id}-${item.strength}`}
            type="range"
            min={1}
            max={100}
            step={1}
            aria-label={m.vfx.strength}
            defaultValue={item.strength}
            disabled={held}
            onPointerUp={(e) => commit(Number((e.target as HTMLInputElement).value))}
            onKeyUp={(e) => commit(Number((e.target as HTMLInputElement).value))}
          />
        </label>
        <p className="muted">{m.vfx.areaHint}</p>
        <button type="button" disabled={held} onClick={() => void useStudio.getState().applyLocal([{ op: 'deleteItem', sequence, item: item.id, expect: item.version }])}>
          {m.vfx.deleteArea}
        </button>
      </section>
    </div>
  )
}

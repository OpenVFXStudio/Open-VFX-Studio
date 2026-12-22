// The Generate tab's Guides (plan 2d, Decisions 6, 9, 11): pictures that steer a generation. A pose, depth, edges, soft
// edges or normal map goes through a ControlNet; a reference picture through an IP-Adapter. Each guide shows the add-on
// the core says serves it (GET /api/controls/guides; else the verified one to install), takes its picture from the frame at the
// playhead, a picture in Media or a file, makes its map (a job; the map is a project asset, role "control"), and shows
// it with Edit (the control editor over the preview), its strength and, for a ControlNet, Start and End. Generate sends
// each guide as an add-on use whose image is the map. One ControlNet guide and one reference at a time (2c's limit).
import { memo, useEffect, useRef, useState } from 'react'
import type { Asset } from '@ovs/project'
import { api, ApiError, assetUrl, getMediaToken } from '../api'
import { useT, type Messages } from '../i18n'
import { HUMAN, useStudio, type Guide, type GuideKind, type Job } from '../store'
import {
  addJob, addonKindOf, failText, GUIDE_KINDS, mapOrigin, NON_COMMERCIAL_DETECTORS, openControlEditor, patchGuide, POSE_DETECTORS, setGuides,
  type GuideAddon, type GuideAddons,
} from '../controls'
import { hasPickers, pick } from '../desktop'
import { assetName } from '../media'
import { layersAt } from '../preview/player'
import { askConfirm } from '../ui/ConfirmDialog'
import { LicenceBadge, type Label } from '../ui/LicenceBadge'
import { DEFAULT, MAX, num, rangeOk, STEP, type AddonUse } from './GenerateAddons'
import type { ModelInfo } from './GeneratePanel'
import { openAddonStore } from './ModelStore'

const NONE: Guide[] = []
/** The detectors' names when the model list does not have them (a core without the recipes). */
const DETECTOR_NAMES: Record<string, string> = { vitpose: 'ViTPose', dwpose: 'DWPose' }
/** A model's guides (the same empty list when it has none, so a selector stays stable). */
export const useGuides = (model: string | undefined): Guide[] => useStudio((s) => (model ? s.guides[model] : undefined) ?? NONE)

const gb = (n: number) => (n >= 10 ? Math.round(n) : Math.round(n * 10) / 10)
let seq = 0
const newKey = () => `g${Date.now().toString(36)}${(seq++).toString(36)}`

/** The picture under the playhead: the selected clip there, else the top one. */
function clipAtPlayhead(s = useStudio.getState()): { item: string; asset: string; sec: number } | null {
  const layers = layersAt(s.playhead, s).filter((l) => l.type === 'video' || l.type === 'image')
  const l = layers.find((x) => s.selection.includes(x.itemId)) ?? [...layers].sort((a, b) => b.z - a.z)[0]
  if (!l || !('assetId' in l)) return null
  return { item: l.itemId, asset: l.assetId, sec: s.playhead / (s.project?.fps ?? 30) }
}
/** Which clip is under the playhead, as a string that only changes when the clip does (so a row does not draw again on
 *  every frame of playback). */
const clipKey = (s: Parameters<typeof clipAtPlayhead>[0]) => {
  const c = clipAtPlayhead(s)
  return c ? `${c.item} ${c.asset}` : ''
}

const controlLabel = (a: Asset | undefined): Label | undefined => (a?.meta as { control?: { label?: Label } } | undefined)?.control?.label
/** The kind of a control map asset (`meta.control.kind`). */
const controlKind = (a: Asset): string | undefined => (a.meta as { control?: { kind?: string } } | undefined)?.control?.kind

/** A guide's strength when it is added: a pose starts stronger (the live check, 2026-12-10: at 0.8 a union ControlNet
 *  leaves the arms where they were), the others at their add-on kind's default. */
export const POSE_STRENGTH = 1.2
export const startStrength = (k: GuideKind): number => (k === 'pose' ? POSE_STRENGTH : DEFAULT[addonKindOf(k)])

/** Scrolls the panel that holds a guide card so the card's top shows (never cut off at the top); then as much of the
 *  rest as fits. */
export function revealTop(el: HTMLElement | null, margin = 8): void {
  const box = el?.closest<HTMLElement>('.tab-body')
  if (!el || !box) return
  const b = box.getBoundingClientRect()
  const r = el.getBoundingClientRect()
  if (r.top < b.top) box.scrollTop -= b.top - r.top + margin
  else if (r.bottom > b.bottom) box.scrollTop += Math.max(0, Math.min(r.bottom - b.bottom + margin, r.top - b.top - margin))
}

/** Whether a card is (partly) inside the panel that scrolls it. */
function inView(el: HTMLElement | null): boolean {
  const box = el?.closest<HTMLElement>('.tab-body')
  if (!el || !box) return true
  const b = box.getBoundingClientRect()
  const r = el.getBoundingClientRect()
  return r.bottom > b.top && r.top < b.bottom
}

/** Why a guide cannot go with a generation yet (`null`: it can). */
export function guideProblem(g: Guide, addon: GuideAddon | null | undefined, assets: Record<string, Asset> | undefined): 'addon' | 'map' | 'picture' | 'strength' | 'range' | null {
  if (!addon) return 'addon'
  if (!g.map || !assets?.[g.map] || assets[g.map]!.missing) return g.kind === 'reference' ? 'picture' : 'map'
  if (g.strength === null || !(g.strength >= 0 && g.strength <= MAX[addon.kind])) return 'strength'
  if (addon.kind === 'controlnet' && !rangeOk(g.start, g.end)) return 'range'
  return null
}

/** A guide's problem in words (the guide's own line, and next to Generate). */
export function problemText(p: NonNullable<ReturnType<typeof guideProblem>>, kind: GuideKind, t: Messages): string {
  const m = t.generate.guides
  if (p === 'addon') return m.noAddonShort
  if (p === 'map') return m.needMap
  if (p === 'picture') return m.needPicture
  if (p === 'strength') return t.generate.addons.badStrength(MAX[addonKindOf(kind)])
  return t.generate.addons.badRange
}

/** The guides as `POST /api/generate` add-on uses: the map is the image. */
export function guideUses(list: Guide[], served: GuideAddons | null): AddonUse[] {
  return list.flatMap((g) => {
    const a = served?.[g.kind]
    if (!a || !g.map) return []
    const out: AddonUse = { id: a.addon, strength: g.strength ?? 0, image: g.map }
    if (a.kind === 'controlnet') {
      if (a.mode) out.mode = a.mode
      out.start = g.start ?? 0
      out.end = g.end ?? 1
    }
    return [out]
  })
}

/** What the guides add to the result's licence: their add-ons, and maps a detector made under its own terms. */
export function guideLabels(list: Guide[], served: GuideAddons | null, assets: Record<string, Asset> | undefined): Label[] {
  return list.flatMap((g) => {
    const a = served?.[g.kind]
    const map = controlLabel(g.map ? assets?.[g.map] : undefined)
    return [...(a ? [a.label] : []), ...(map ? [map] : [])]
  })
}

export function GuidesBlock({
  model, served, failed, onRetry, models,
}: {
  model: ModelInfo
  /** The core's answer (null while it is read). */
  served: GuideAddons | null
  failed: boolean
  onRetry: () => void
  models: ModelInfo[]
}) {
  const t = useT()
  const m = t.generate.guides
  const list = useGuides(model.id)
  const jobs = useStudio((s) => s.jobs)

  // A map job that ended gives the guide its map.
  useEffect(() => {
    for (const g of list) {
      const j = g.job ? jobs.find((x) => x.id === g.job) : undefined
      if (j?.state === 'done') {
        const r = j.result as { asset?: string } | null
        patchGuide(model.id, g.key, { job: undefined, ...(r?.asset ? { map: r.asset } : {}) })
      }
    }
  }, [jobs, list, model.id])

  const kinds = GUIDE_KINDS.filter((k) => !!model.addons?.[addonKindOf(k)])
  const taken = (k: GuideKind) => list.some((g) => addonKindOf(g.kind) === addonKindOf(k))
  const add = (k: GuideKind) =>
    setGuides(model.id, [
      ...list,
      { key: newKey(), kind: k, source: 'frame', ...(k === 'pose' ? { detector: POSE_DETECTORS[0] } : {}), strength: startStrength(k), start: 0, end: 1 },
    ])

  return (
    <section className="gen-addons gen-guides" aria-labelledby="gen-guides-title">
      <h3 id="gen-guides-title" className="gen-label">
        {m.title}
      </h3>
      {failed && (
        <p className="gen-hint gen-addon-problem">
          {t.generate.addons.loadFailed}{' '}
          <button type="button" onClick={onRetry}>
            {t.addons.retry}
          </button>
        </p>
      )}
      {list.map((g) => (
        <GuideRow key={g.key} g={g} model={model} served={served} known={!!served && !failed} models={models} />
      ))}
      <select
        className="gen-addon-add"
        aria-label={m.add}
        value=""
        onChange={(e) => {
          const k = e.target.value as GuideKind
          if (kinds.includes(k) && !taken(k)) add(k)
        }}
      >
        <option value="">{m.addPlaceholder}</option>
        {kinds.map((k) => (
          <option key={k} value={k} disabled={taken(k)}>
            {taken(k) ? m.oneAtATime(m.kinds[k]) : m.kinds[k]}
          </option>
        ))}
      </select>
    </section>
  )
}

const GuideRow = memo(function GuideRow({
  g, model, served, known, models,
}: {
  g: Guide
  model: ModelInfo
  served: GuideAddons | null
  /** The core's answer is in: no add-on means none is installed (not just not read yet). */
  known: boolean
  models: ModelInfo[]
}) {
  const t = useT()
  const m = t.generate.guides
  const assets = useStudio((s) => s.project?.assets)
  const lang = useStudio((s) => s.lang)
  // The clip under the playhead (only when it changes; the time is read when the map is made).
  const under = useStudio((s) => (g.source === 'frame' ? clipKey(s) : ''))
  const job = useStudio((s) => (g.job ? s.jobs.find((j) => j.id === g.job) : undefined))
  const [mt, setMt] = useState<string | null>(null)
  const [path, setPath] = useState('')
  const [waiting, setWaiting] = useState(false)
  useEffect(() => {
    void getMediaToken().then(setMt).catch(() => undefined)
  }, [])

  const name = m.kinds[g.kind]
  const addon = served?.[g.kind] ?? null
  const toInstall = addon ? undefined : served?.install[g.kind]
  const problem = guideProblem(g, addon, assets)
  const patch = (p: Partial<Guide>) => patchGuide(model.id, g.key, p)
  const remove = () => setGuides(model.id, (useStudio.getState().guides[model.id] ?? []).filter((x) => x.key !== g.key))
  const toast = (e: unknown) => useStudio.getState().showToast(failText(e))
  const reference = g.kind === 'reference'
  const busy = waiting || job?.state === 'queued' || job?.state === 'running'
  const clip = under ? clipAtPlayhead() : null
  const pictures = Object.values(assets ?? {}).filter((a) => a.kind === 'image' && !a.missing && a.role !== 'control' && a.role !== 'mask')
  // Control maps of this kind already in the project (the agent's, or made for another model): used as they are.
  const map = g.map ? assets?.[g.map] : undefined
  // The map in use is always in the list, whatever made it (a picture used as the map, another source).
  const maps = reference
    ? []
    : [...(map && !(map.role === 'control' && controlKind(map) === g.kind) ? [map] : []), ...Object.values(assets ?? {}).filter((a) => a.role === 'control' && !a.missing && controlKind(a) === g.kind)]
  const card = useRef<HTMLDivElement>(null)
  const seen = useRef(false)
  const lastJob = useRef(g.job)
  // A change that grows or moves the card (a source, a picture, a map, a job) keeps its top in view; one that comes
  // when a job ends only while the card is still in view (the person may have scrolled on meanwhile).
  useEffect(() => {
    const ended = lastJob.current !== undefined && g.job === undefined
    lastJob.current = g.job
    if (seen.current && (!ended || inView(card.current))) revealTop(card.current)
    seen.current = true
  }, [g.source, g.asset, g.map, g.job, g.needs])
  const max = MAX[addonKindOf(g.kind)]
  const modelName = (id: string) => models.find((x) => x.id === id)?.name ?? DETECTOR_NAMES[id] ?? id

  const run = async (fn: () => Promise<void>) => {
    setWaiting(true)
    try {
      await fn()
    } catch (e) {
      if (e instanceof ApiError && e.error.code === 'ModelNotInstalled' && e.error.item) patch({ needs: e.error.item })
      else toast(e)
    } finally {
      setWaiting(false)
    }
  }
  /** A picked file: imported into the project first (a guide's picture is an asset). */
  const importFile = (p: string) =>
    run(async () => {
      const r = await api.post<{ assets: { id: string }[] }>('/api/import', { paths: [p], actor: HUMAN })
      const id = r.assets?.[0]?.id
      if (id) patch({ asset: id, ...(reference ? { map: id } : {}) })
    })
  const chooseFile = () =>
    run(async () => {
      const [p] = await pick({ kind: 'importMedia', lang })
      if (p) await importFile(p)
    })
  /** The map is a pose someone moved joints of: a fresh frame would leave those edits behind, so ask first. */
  const edited = !!(map?.meta as { control?: { edited?: boolean } } | undefined)?.control?.edited
  const make = () =>
    run(async () => {
      if (edited && g.source === 'frame' && !(await askConfirm(m.replaceEdited, m.replaceOk))) return
      // The playhead now (the row does not draw again for every frame, so its `clip` may be a frame behind).
      const now = g.source === 'frame' ? clipAtPlayhead() : null
      const from = g.source === 'frame' ? (now ? { item: now.item, atSec: now.sec, sequence: useStudio.getState().currentSequence } : null) : g.asset ? { asset: g.asset } : null
      if (!from) return
      const j = await api.post<Job>('/api/controls/make', { from, kind: g.kind, ...(g.kind === 'pose' ? { detector: g.detector ?? POSE_DETECTORS[0] } : {}), actor: HUMAN })
      addJob(j)
      patch({ job: j.id, needs: undefined })
    })
  const useFrame = () =>
    run(async () => {
      const now = clipAtPlayhead()
      if (!now) return
      // A job (the core grabs the clip's source frame): its result's asset becomes the picture when it ends.
      const j = await api.post<Job>('/api/controls/reference', { item: now.item, atSec: now.sec, sequence: useStudio.getState().currentSequence, actor: HUMAN })
      addJob(j)
      patch({ job: j.id })
    })
  const installModel = (id: string) =>
    run(async () => {
      addJob(await api.post<Job>(`/api/models/${encodeURIComponent(id)}/install`, { actor: HUMAN }))
      patch({ needs: undefined })
    })
  const sourceReady = g.source === 'frame' ? !!clip : !!g.asset
  const sources = reference ? (['frame', 'asset', 'file'] as const) : (['frame', 'asset', 'file', 'map'] as const)
  // A picture that already is a map (a pose skeleton, a depth or edges picture) from Media or a file: no detector.
  const fromPicture = !reference && (g.source === 'asset' || g.source === 'file')
  const needs = g.needs ? models.find((x) => x.id === g.needs) : undefined
  // This guide's map is open in the control editor: what would replace it waits until the editor closes.
  const inEditor = useStudio((s) => s.controlEdit?.model === model.id && s.controlEdit.key === g.key)
  const origin = mapOrigin(map, assets)

  return (
    <div ref={card} role="group" aria-label={name} className="gen-addon gen-guide">
      <div className="gen-addon-head">
        <span className="gen-addon-name">{name}</span>
        {addon && <span className="gen-addon-kind">{addon.name}</span>}
        <button type="button" className="gen-addon-remove" aria-label={m.remove(name)} onClick={remove}>
          ×
        </button>
      </div>
      {!addon && known && (
        <p className="gen-hint gen-addon-problem">
          {m.noAddon(m.kindWord[g.kind])}{' '}
          {toInstall ? (
            <button type="button" aria-label={m.install(toInstall.name ?? toInstall.id)} title={m.install(toInstall.name ?? toInstall.id)} onClick={() => openAddonStore({ view: 'addons', family: model.family ?? model.id, kind: addonKindOf(g.kind), q: toInstall.repo ?? toInstall.name ?? toInstall.id })}>
              {m.installModel}
            </button>
          ) : (
            <button type="button" onClick={() => openAddonStore({ view: 'addons', family: model.family ?? model.id, kind: addonKindOf(g.kind) })}>
              {m.find}
            </button>
          )}
        </p>
      )}
      <fieldset className="gen-field">
        <legend className="gen-label">{m.source}</legend>
        <div className="gen-pills" role="radiogroup" aria-label={m.source}>
          {sources.map((s) => (
            <label key={s} className={g.source === s ? 'gen-pill on' : 'gen-pill'}>
              <input type="radio" name={`guide-${g.key}-source`} checked={g.source === s} onChange={() => patch({ source: s, asset: undefined })} />
              {m.sources[s]}
            </label>
          ))}
        </div>
      </fieldset>
      {g.source === 'frame' && (
        <span className="gen-hint">{clip ? m.frameOf(assets?.[clip.asset] ? assetName(assets[clip.asset]!) : clip.item) : m.noClip}</span>
      )}
      {g.source === 'asset' && (
        <label className="gen-field">
          <span className="gen-label">{m.picture}</span>
          <select aria-label={m.picture} value={g.asset ?? ''} onChange={(e) => patch({ asset: e.target.value || undefined, ...(reference && e.target.value ? { map: e.target.value } : {}) })}>
            <option value="">{t.generate.choose}</option>
            {pictures.map((a) => (
              <option key={a.id} value={a.id}>
                {assetName(a)}
              </option>
            ))}
          </select>
        </label>
      )}
      {g.source === 'map' && (
        <label className="gen-field">
          <span className="gen-label">{m.mapPick}</span>
          <select aria-label={m.mapPick} disabled={inEditor} value={g.map ?? ''} onChange={(e) => patch({ map: e.target.value || undefined })}>
            <option value="">{t.generate.choose}</option>
            {maps.map((a) => (
              <option key={a.id} value={a.id}>
                {assetName(a)}
              </option>
            ))}
          </select>
          {maps.length === 0 && <span className="gen-hint">{m.noMaps}</span>}
        </label>
      )}
      {g.source === 'file' &&
        (hasPickers() ? (
          <div className="gen-guide-file">
            <button type="button" disabled={waiting} onClick={() => void chooseFile()}>
              {m.chooseFile}
            </button>
            {g.asset && assets?.[g.asset] && <span className="gen-hint">{assetName(assets[g.asset]!)}</span>}
          </div>
        ) : (
          <div className="gen-guide-file">
            <input aria-label={m.path} value={path} onChange={(e) => setPath(e.target.value)} />
            <button type="button" disabled={waiting || !path.trim()} onClick={() => void importFile(path.trim())}>
              {m.importFile}
            </button>
          </div>
        ))}
      {g.kind === 'pose' && g.source !== 'map' && (
        <fieldset className="gen-field">
          <legend className="gen-label">{m.detector}</legend>
          <div className="gen-pills" role="radiogroup" aria-label={m.detector}>
            {POSE_DETECTORS.map((d) => (
              <label key={d} className={(g.detector ?? POSE_DETECTORS[0]) === d ? 'gen-pill on' : 'gen-pill'}>
                <input type="radio" name={`guide-${g.key}-detector`} checked={(g.detector ?? POSE_DETECTORS[0]) === d} onChange={() => patch({ detector: d })} />
                {modelName(d)}
                {NON_COMMERCIAL_DETECTORS.has(d) && <span className="gen-guide-nc">{t.licence.nonCommercial}</span>}
              </label>
            ))}
          </div>
        </fieldset>
      )}
      {!reference && g.source !== 'map' && (
        <div className="gen-guide-actions">
          <button type="button" className="gen-guide-make" title={g.source === 'frame' && map ? m.useFrameHint : undefined} disabled={busy || !sourceReady || inEditor} onClick={() => void make()}>
            {g.source === 'frame' && map ? m.useFrame : m.make}
          </button>
          {fromPicture && (
            <button type="button" title={m.useAsMapHint} disabled={busy || !g.asset || inEditor} onClick={() => patch({ map: g.asset })}>
              {m.useAsMap}
            </button>
          )}
        </div>
      )}
      {reference && g.source === 'frame' && (
        <button type="button" className="gen-guide-make" title={m.useFrameHint} disabled={busy || !clip || inEditor} onClick={() => void useFrame()}>
          {m.useFrame}
        </button>
      )}
      {inEditor && <span className="gen-hint">{m.inEditor}</span>}
      {/* From the click on: the bar sweeps until the job reports (DESIGN.md §9), then shows its progress. */}
      {busy && (
        <div className="gen-job" aria-live="polite">
          <progress value={job?.progress ?? 0} max={1} />
          <span className="gen-job-log">{m.making}</span>
        </div>
      )}
      {job?.state === 'failed' && (
        <span className="error-text">
          {t.generate.failed} {job.error}
        </span>
      )}
      {g.needs && (
        <div className="gen-guide-needs" role="alert">
          <span>{m.needsModel(needs?.name ?? g.needs, needs?.diskGb ? gb(needs.diskGb) : null)}</span>
          <button type="button" className="primary" onClick={() => void installModel(g.needs!)}>
            {m.installModel}
          </button>
        </div>
      )}
      {map && mt && (
        <div className="gen-guide-map">
          <img className="gen-guide-thumb" alt={reference ? name : m.mapOf(name)} src={`${assetUrl(map.id, 'original', mt)}&v=${encodeURIComponent(map.path)}`} />
          {controlLabel(map) && <LicenceBadge label={controlLabel(map)!} />}
          {!reference && map.role === 'control' && (
            <button type="button" onClick={() => void openControlEditor({ asset: map.id, model: model.id, key: g.key })}>
              {m.edit}
            </button>
          )}
        </div>
      )}
      {map && mt && origin && <span className="gen-hint gen-guide-from">{m.from(origin.name, origin.time)}</span>}
      <div className="gen-addon-strength">
        <input type="range" aria-label={t.generate.addons.strength} min={0} max={max} step={STEP} value={g.strength ?? ''} onChange={(e) => patch({ strength: num(e.target.value) })} />
        <input
          type="number"
          className="gen-addon-num"
          aria-label={`${t.generate.addons.strength} (number)`}
          min={0}
          max={max}
          step={STEP}
          value={g.strength ?? ''}
          onChange={(e) => patch({ strength: num(e.target.value) })}
        />
      </div>
      {!reference && (
        <div className="gen-addon-range">
          <label className="gen-field">
            <span className="gen-label">{t.generate.addons.start}</span>
            <input type="number" aria-label={t.generate.addons.start} min={0} max={1} step={STEP} value={g.start ?? ''} onChange={(e) => patch({ start: num(e.target.value) })} />
          </label>
          <label className="gen-field">
            <span className="gen-label">{t.generate.addons.end}</span>
            <input type="number" aria-label={t.generate.addons.end} min={0} max={1} step={STEP} value={g.end ?? ''} onChange={(e) => patch({ end: num(e.target.value) })} />
          </label>
        </div>
      )}
      {problem && problem !== 'addon' && (
        <span className="gen-hint gen-addon-problem">
          {problemText(problem, g.kind, t)}
        </span>
      )}
    </div>
  )
})

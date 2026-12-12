// Guides and control maps in the studio (plan 2d: Open-VFX-Studio-dev plans/2026-12-10-model-engine-stage-2d-control-editor.md,
// Decisions 1, 3, 6, 8, 11). Which add-on serves each guide kind is the core's answer (GET /api/controls/guides, from
// controls::guide_addon / mode_for): the studio keeps no copy of that rule.
import { useEffect, useState } from 'react'
import type { Asset } from '@ovs/project'
import { api, ApiError } from './api'
import { t } from './i18n'
import { assetName } from './media'
import { HUMAN, useStudio, type ControlEdit, type Guide, type GuideKind, type Job } from './store'
import type { Label } from './ui/LicenceBadge'
import { askConfirm } from './ui/ConfirmDialog'
import { endPick } from './vfx'

export const GUIDE_KINDS: GuideKind[] = ['pose', 'depth', 'edges', 'softedge', 'normal', 'reference']
/** The pose detectors (recipe ids), the default first; DWPose is non-commercial (Decision 2). */
export const POSE_DETECTORS = ['vitpose', 'dwpose'] as const
export const NON_COMMERCIAL_DETECTORS = new Set(['dwpose'])
/** The models that make maps, not media: the Generate tab leaves them out (they show in the model library). */
export const DETECTOR_OUTPUTS = new Set(['pose', 'depth'])

/** The add-on kind a guide needs. */
export const addonKindOf = (k: GuideKind): 'controlnet' | 'ipadapter' => (k === 'reference' ? 'ipadapter' : 'controlnet')

/** The add-on that serves a kind for a model: what Generate sends (`mode` for a union ControlNet). */
export type GuideAddon = { addon: string; name: string; kind: 'controlnet' | 'ipadapter'; label: Label; mode?: string }
/** `GET /api/controls/guides?model=`: per kind its add-on (or null), and the verified add-on to install for a kind with none. */
export type GuideAddons = Record<GuideKind, GuideAddon | null> & { install: Partial<Record<GuideKind, { id: string; name: string; repo?: string }>> }

/** The core's answer for a model, asked again when an add-on install ends. `failed`: the last read failed (the last good
 *  answer is kept); `retry` asks again. */
export function useGuideAddons(model: string | undefined): { guides: GuideAddons | null; failed: boolean; retry: () => void } {
  const [answer, setAnswer] = useState<{ model: string; guides: GuideAddons } | null>(null)
  const [failed, setFailed] = useState(false)
  const [tick, setTick] = useState(0)
  const ended = useStudio((s) => s.jobs.filter((j) => j.kind === 'install-addon' && (j.state === 'done' || j.state === 'failed')).length)
  useEffect(() => {
    if (!model) return
    let live = true
    api
      .get<GuideAddons>(`/api/controls/guides?model=${encodeURIComponent(model)}`)
      .then((r) => {
        if (!live) return
        setAnswer({ model, guides: r })
        setFailed(false)
      })
      .catch(() => live && setFailed(true))
    return () => {
      live = false
    }
  }, [model, ended, tick])
  return { guides: answer && answer.model === model ? answer.guides : null, failed, retry: () => setTick((n) => n + 1) }
}

// --- Where a map came from (2d UX) ----------------------------------------------------------------------------------

/** A time in a clip's source, as the guide card and the editor show it: `m:ss.cc`. */
export function sourceTime(sec: number): string {
  // In hundredths first, so 59.999 s is 1:00.00, never 0:60.00.
  const cs = Math.round(Math.max(0, sec) * 100)
  const m = Math.floor(cs / 6000)
  return `${m}:${((cs - m * 6000) / 100).toFixed(2).padStart(5, '0')}`
}

/** Where the picture of a guide's map came from: the file's name and, for a frame of a clip, the time in the clip's
 *  source. `map` is a control map (its reference is `of`), or a picture used as it is (a reference, Use as the map). */
export function mapOrigin(map: Asset | undefined, assets: Record<string, Asset> | undefined): { name: string; time: string | null } | null {
  if (!map) return null
  const ref = map.role === 'control' ? (map.of ? assets?.[map.of] : undefined) : map
  if (!ref) {
    const from = (map.meta as { control?: { from?: { asset?: string } } } | undefined)?.control?.from
    const a = from?.asset ? assets?.[from.asset] : undefined
    return a ? { name: assetName(a), time: null } : null
  }
  const grabbed = (ref.meta as { reference?: { sourceSec?: number } } | undefined)?.reference
  const clip = grabbed && ref.of ? assets?.[ref.of] : undefined
  if (clip && typeof grabbed?.sourceSec === 'number') return { name: assetName(clip), time: sourceTime(grabbed.sourceSec) }
  return { name: assetName(ref), time: null }
}

// --- Poses (Decision 3) ----------------------------------------------------------------------------------------------

export type Point = [number, number] | null
export type Person = { body: Point[]; hands?: Point[][]; face?: Point[] }
export type Pose = { width: number; height: number; people: Person[] }
/** `GET /api/controls/{asset}`. */
export type ControlInfo = {
  asset: string
  path: string
  of?: string
  kind: GuideKind
  detector: string | null
  detectorName?: string
  settings: Record<string, unknown>
  pose?: Pose
  label: { use: 'commercial' | 'check' | 'nonCommercial'; credit: boolean }
  licence: string
  licenceName?: string
}

/** OpenPose-18's limbs (the engine's `pose.LIMBS`), each drawn in its colour. */
export const LIMBS: [number, number][] = [
  [1, 2], [1, 5], [2, 3], [3, 4], [5, 6], [6, 7], [1, 8], [8, 9], [9, 10], [1, 11], [11, 12], [12, 13], [1, 0], [0, 14], [14, 16], [0, 15], [15, 17],
]
export const COLORS = [
  '#ff0000', '#ff5500', '#ffaa00', '#ffff00', '#aaff00', '#55ff00', '#00ff00', '#00ff55', '#00ffaa', '#00ffff', '#00aaff', '#0055ff', '#0000ff', '#5500ff',
  '#aa00ff', '#ff00ff', '#ff00aa', '#ff0055',
]

/** A position on the picture: kept inside it (0–1), to four places. */
export const onPicture = (n: number) => Math.round(Math.min(1, Math.max(0, Number.isFinite(n) ? n : 0)) * 1e4) / 1e4

/** A standing figure in the middle of the picture, for + Person (the person's right is the picture's left). */
const FIGURE: [number, number][] = [
  [0.5, 0.15], [0.5, 0.25], [0.42, 0.25], [0.38, 0.4], [0.36, 0.55], [0.58, 0.25], [0.62, 0.4], [0.64, 0.55], [0.45, 0.55],
  [0.44, 0.72], [0.43, 0.9], [0.55, 0.55], [0.56, 0.72], [0.57, 0.9], [0.48, 0.13], [0.52, 0.13], [0.46, 0.14], [0.54, 0.14],
]

const copy = (p: Pose): Pose => JSON.parse(JSON.stringify(p)) as Pose
const empty = (p: Person) =>
  p.body.every((x) => !x) && (p.hands ?? []).every((h) => h.every((x) => !x)) && (p.face ?? []).every((x) => !x)

export function moveJoint(pose: Pose, person: number, joint: number, x: number, y: number): Pose {
  const next = copy(pose)
  const p = next.people[person]
  if (p) p.body[joint] = [onPicture(x), onPicture(y)]
  return next
}
/** Takes a joint away; a person with no joints left goes too (Review Focus 5). */
export function removeJoint(pose: Pose, person: number, joint: number): Pose {
  const next = copy(pose)
  const p = next.people[person]
  if (!p) return next
  p.body[joint] = null
  if (empty(p)) next.people.splice(person, 1)
  return next
}
export const addPerson = (pose: Pose): Pose => ({ ...copy(pose), people: [...copy(pose).people, { body: FIGURE.map(([x, y]) => [x, y]) }] })
export const removePerson = (pose: Pose, person: number): Pose => ({ ...copy(pose), people: copy(pose).people.filter((_, i) => i !== person) })

// --- Actions ---------------------------------------------------------------------------------------------------------

/** A job the core started, in the jobs list (its events keep it up to date). */
export function addJob(j: Job): void {
  useStudio.setState((s) => ({ jobs: s.jobs.some((x) => x.id === j.id) ? s.jobs : [...s.jobs, j] }))
}
export const failText = (e: unknown) => (e instanceof ApiError ? e.error.message : e instanceof Error ? e.message : String(e))
/** An edit of a map that another edit is still changing (409 Busy), in the user's language; else the core's words. */
export const editFailText = (e: unknown) => (e instanceof ApiError && e.error.code === 'Busy' ? t().control.busy : failText(e))

/** Changes one guide of a model. */
export function patchGuide(model: string, key: string, p: Partial<Guide>): void {
  useStudio.setState((s) => ({ guides: { ...s.guides, [model]: (s.guides[model] ?? []).map((g) => (g.key === key ? { ...g, ...p } : g)) } }))
}
export function setGuides(model: string, list: Guide[]): void {
  useStudio.setState((s) => ({ guides: { ...s.guides, [model]: list } }))
}

/** Opens the editor; a subject pick that is open ends the proper way first (the core stops its engine). Another map
 *  or guide while the editor holds pose edits not sent yet asks first (they would be dropped). */
export async function openControlEditor(edit: ControlEdit): Promise<void> {
  const now = useStudio.getState().controlEdit
  if (now?.dirty && (now.asset !== edit.asset || now.key !== edit.key || now.model !== edit.model)) {
    const m = t().control
    if (!(await askConfirm(m.discard, m.discardOk, m.keepEditing, true))) return
  }
  if (useStudio.getState().vfxPick) void endPick()
  useStudio.setState({ controlEdit: edit })
}
export const closeControlEditor = () => useStudio.setState({ controlEdit: null })

/** Done in the editor: the pose drawn again from these joints (a job; one undo brings the old map back). */
export async function sendPose(asset: string, pose: Pose): Promise<Job> {
  const j = await api.post<Job>('/api/controls/pose', { asset, pose, actor: HUMAN })
  addJob(j)
  return j
}
/** Make again with new settings (a job; the same map asset, a new picture). */
export async function remake(asset: string, settings: Record<string, unknown>): Promise<Job> {
  const j = await api.post<Job>('/api/controls/remake', { asset, settings, actor: HUMAN })
  addJob(j)
  return j
}

/** A person of one joint, where nobody was left to place it on. */
export const lonePerson = (pose: Pose, joint: number, x: number, y: number): Pose => ({
  ...copy(pose),
  people: [...copy(pose).people, { body: Array.from({ length: 18 }, (_, i): Point => (i === joint ? [onPicture(x), onPicture(y)] : null)) }],
})

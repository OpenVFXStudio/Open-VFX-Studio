// The text templates OVS ships and how one goes on the timeline: copied into the project's scenes, then a scene item
// above every picture in its time.
import { DEFAULT_TRANSFORM, itemEnd, newId, type Op, type Sequence, type Track } from '@ovs/project'
import { api } from '../api'
import { blurTrack } from '../blur'
import { plainError } from '../errors'
import { t } from '../i18n'
import { agentBusy, useStudio } from '../store'
import { note } from '../timeline/act'
import { EDIT_NAMES } from '../timeline/editNames'
import { newTrackName, newTrackOps } from '../timeline/trackEdits'
import { sequenceNow } from './edit'
import { cardOf, type SceneCard } from './fields'

export const TEXT_DRAG_TYPE = 'application/x-ovs-text'
export type Template = SceneCard & { name: string }

let all: Promise<Template[]> | null = null
export const forgetTemplates = (): void => void (all = null)
/** The text library, read once. */
export function templates(): Promise<Template[]> {
  if (!all) {
    all = api.get<{ examples: { name: string }[] }>('/api/scene-examples').then((r) =>
      r.examples.flatMap((e) => {
        const c = cardOf(e)
        return c && c.library === 'text' ? [{ ...c, name: e.name }] : []
      }),
    )
    all.catch(() => (all = null))
  }
  return all
}

/** A template's own props, its words in the language of the app. */
export const startProps = (c: SceneCard, lang: string): Record<string, unknown> => ({ ...c.props, ...(lang === 'ko' ? c.ko?.props : undefined) })

/** The frame of a template where all of it is in: what a tile shows at rest, and where a title just added is looked at. */
export const restFrame = (length: number): number => Math.floor(length * 0.6)

/** Asks a scene's page for frames one at a time: what is wanted while it draws waits, and only the last of it is asked
 *  for. Asked all at once, a slow older frame could come last and stay. `done`: the page has drawn. */
export function oneAtATime(ask: (frame: number) => void): { want(frame: number): void; done(): void } {
  let asked: number | null = null
  let drawing = false
  let next: number | null = null
  const want = (frame: number) => {
    if (drawing) return void (next = frame)
    if (frame === asked) return
    asked = frame
    drawing = true
    ask(frame)
  }
  return {
    want,
    done() {
      drawing = false
      const f = next
      next = null
      if (f !== null) want(f)
    },
  }
}

export function addTextOps(seq: Sequence, scene: { src: string; props: Record<string, unknown>; start: number; duration: number }, trackName: string, want?: string): { ops: Op[]; id: string } {
  const { start, duration } = scene
  const free = (tr: Track) => tr.kind === 'video' && !tr.locked && tr.items.every((i) => itemEnd(i) <= start || i.start >= start + duration)
  let track = seq.tracks.find((tr) => tr.id === want && free(tr))?.id ?? blurTrack(seq.tracks, start, start + duration)
  const ops: Op[] = []
  if (!track) {
    track = newId('t')
    ops.push(...newTrackOps(seq.id, seq.tracks, { kind: 'video', name: trackName, id: track }))
  }
  const id = newId('i')
  ops.push({ op: 'addItem', sequence: seq.id, track, item: { id, type: 'scene', start, duration, src: scene.src, props: scene.props, transform: { ...DEFAULT_TRANSFORM } } })
  return { ops, id }
}

/** Puts a template on the timeline, at the playhead or where it was dropped, and selects it. */
export async function addText(name: string, place: { at?: number; track?: string } = {}): Promise<void> {
  const s = useStudio.getState()
  if (!s.project || agentBusy(s)) return
  const { fps } = s.project
  const start = Math.max(0, Math.round(place.at ?? s.playhead))
  try {
    const card = await api.post<SceneCard & { src: string }>(`/api/scene-examples/${encodeURIComponent(name)}/use`, {})
    const seq = sequenceNow()
    if (!seq) return
    const scene = { src: card.src, props: startProps(card, useStudio.getState().lang), start, duration: Math.max(1, Math.round((card.durationSec ?? 4) * fps)) }
    const { ops, id } = addTextOps(seq, scene, newTrackName(seq.tracks, 'video'), place.track)
    await useStudio.getState().applyLocal(ops, EDIT_NAMES.addText)
    if (sequenceNow()?.tracks.some((tr) => tr.items.some((i) => i.id === id))) {
      const now = useStudio.getState()
      now.setSelection([id])
      // Its first frames are still empty (it comes in), so a paused picture goes to where it is all there.
      if (place.at === undefined && !now.playing) now.setPlayhead(start + restFrame(scene.duration))
    }
  } catch (e) {
    note(t().words.texts.notAdded(plainError(e, t())))
  }
}

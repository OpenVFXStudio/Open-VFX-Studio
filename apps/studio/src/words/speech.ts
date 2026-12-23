// What a speech model that is installed can hear on the timeline, and asking it (POST /api/generate): new captions
// ("From speech" in the Captions panel) or the times of the words of the lines there are ("From sound").
import { itemEnd, trackHeard, type CaptionItem, type ClipItem, type Project, type Sequence } from '@ovs/project'
import { create } from 'zustand'
import { api } from '../api'
import { plainError } from '../errors'
import { t } from '../i18n'
import { useHasModel } from '../needs/state'
import { useModels } from '../panels/GeneratePanel'
import { HUMAN, useStudio, type Job } from '../store'

/** The clips heard on the timeline. */
export function heardClips(project: Project, seq: Sequence): ClipItem[] {
  return seq.tracks.flatMap((track) => {
    if (!trackHeard(seq.tracks, track)) return []
    return track.items.filter((c): c is ClipItem => {
      if (c.type !== 'clip' || c.audio === false) return false
      const a = project.assets[c.asset]
      return !!a && (a.hasAudio || a.kind === 'audio')
    })
  })
}

/** Their files, each with how long it is heard within `spans` (without: anywhere), the longest first. */
export function filesOf(clips: readonly ClipItem[], spans?: readonly { start: number; end: number }[]): string[] {
  const heard = new Map<string, number>()
  for (const c of clips) {
    const [start, end] = [c.start, itemEnd(c)]
    const frames = spans ? spans.reduce((n, s) => n + Math.max(0, Math.min(s.end, end) - Math.max(s.start, start)), 0) : end - start
    if (frames > 0) heard.set(c.asset, (heard.get(c.asset) ?? 0) + frames)
  }
  return [...heard].sort((a, b) => b[1] - a[1]).map(([id]) => id)
}

/** The lines over `clips` that a speech model did not write, or that somebody changed since: "From speech" asks before
 *  they go. Its own make room by themselves (the core's `captions.rs`), and a locked or hidden track is left alone. */
export function typedOver(seq: Sequence, clips: readonly ClipItem[]): CaptionItem[] {
  const lines = seq.tracks.flatMap((x) => (x.kind === 'caption' && !x.locked && !x.muted ? x.items : []))
  return lines.filter((l): l is CaptionItem => l.type === 'caption' && l.heard === undefined && clips.some((c) => l.start < itemEnd(c) && itemEnd(l) > c.start))
}

export type Speech = { id: string; name: string; input: string }
/** The speech model that is here; false: there is none; null: not known yet. */
export function useSpeechModel(): Speech | false | null {
  const { models } = useModels()
  const has = useHasModel('speech-to-text')
  if (!models) return null
  const model = models.find((x) => x.installed && x.kind === 'captions')
  const input = model?.inputs.find((i) => i.type === 'asset')
  if (model && input) return { id: model.id, name: model.name, input: input.id }
  return has === false ? false : null
}

/** The jobs asked for new captions that have not ended. */
export const useWriting = create<{ jobs: readonly string[] }>(() => ({ jobs: [] }))
const ENDED = ['done', 'failed', 'cancelled']
let watching = false
function watch(): void {
  if (watching) return
  watching = true
  useStudio.subscribe((s) => {
    const { jobs } = useWriting.getState()
    const over = s.jobs.filter((j) => jobs.includes(j.id) && ENDED.includes(j.state))
    if (!over.length) return
    const left = jobs.filter((id) => !over.some((j) => j.id === id))
    useWriting.setState({ jobs: left })
    // Nothing shows on the timeline then: say so.
    if (over.some((j) => j.state === 'done' && (j.result as { captions?: number } | null)?.captions === 0)) s.showToast(t().words.speech.nothing)
  })
}

/** One job for each of `files`. */
export async function listen(model: Speech, files: readonly string[], where: { sequence: string; clips?: readonly string[]; wordsOf?: string; typed?: 'replace' | 'newTrack' }): Promise<void> {
  watch()
  try {
    for (const file of files) {
      const job = await api.post<Job>('/api/generate', { model: model.id, inputs: { [model.input]: file }, ...where, actor: HUMAN })
      if (where.wordsOf === undefined) useWriting.setState((s) => ({ jobs: [...s.jobs, job.id] }))
      useStudio.setState((s) => ({ jobs: s.jobs.some((x) => x.id === job.id) ? s.jobs : [...s.jobs, job] }))
    }
  } catch (e) {
    useStudio.getState().showToast(plainError(e, t()))
  }
}

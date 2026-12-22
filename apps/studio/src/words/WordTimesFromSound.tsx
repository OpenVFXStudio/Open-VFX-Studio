// "From sound": a speech model that is installed listens to the files under the lines and says when each word is said
// (POST /api/generate with `wordsOf`). The lines keep their words and their looks.
import { itemEnd, trackHeard, type Project, type Sequence } from '@ovs/project'
import { useT } from '../i18n'
import { api } from '../api'
import { plainError } from '../errors'
import { NeedsModelMark } from '../needs/NeedsModel'
import { openNeedsModel, useHasModel } from '../needs/state'
import { useModels } from '../panels/GeneratePanel'
import { HUMAN, useStudio, type Job } from '../store'
import type { Chosen } from './look'

/** The files heard while these lines show, those heard longest first. */
export function filesUnder(project: Project, seq: Sequence, lines: readonly Chosen[]): string[] {
  const heard = new Map<string, number>()
  for (const track of seq.tracks) {
    if (!trackHeard(seq.tracks, track)) continue
    for (const c of track.items) {
      if (c.type !== 'clip' || c.audio === false) continue
      const a = project.assets[c.asset]
      if (!a || !(a.hasAudio || a.kind === 'audio')) continue
      const frames = lines.reduce((n, l) => n + Math.max(0, Math.min(itemEnd(l.item), itemEnd(c)) - Math.max(l.item.start, c.start)), 0)
      if (frames > 0) heard.set(c.asset, (heard.get(c.asset) ?? 0) + frames)
    }
  }
  return [...heard].sort((a, b) => b[1] - a[1]).map(([id]) => id)
}

/** `even`: the way that needs no model, which the card of what is needed offers beside it. */
export function WordTimesFromSound({ lines, held, even }: { lines: readonly Chosen[]; held: boolean; even(): void }) {
  const m = useT()
  const t = m.spoken
  const { models } = useModels()
  const has = useHasModel('speech-to-text')
  const project = useStudio((s) => s.project)
  const seq = useStudio((s) => (s.currentSequence ? s.sequences.get(s.currentSequence) : undefined))
  if (!models || !project || !seq) return null
  const model = models.find((x) => x.installed && x.kind === 'captions')
  const input = model?.inputs.find((i) => i.type === 'asset')
  const files = filesUnder(project, seq, lines)
  if (!model || !input) {
    if (has !== false) return null
    const need = { tool: t.sound, job: 'speech-to-text', other: { name: t.even, run: even } }
    return (
      <>
        <button type="button" disabled={held} onClick={() => openNeedsModel(need)}>
          {t.sound}
        </button>
        <NeedsModelMark need={need} />
      </>
    )
  }
  const listen = async () => {
    try {
      for (const track of new Set(lines.map((l) => l.track.id)))
        for (const file of files) {
          const job = await api.post<Job>('/api/generate', { model: model.id, inputs: { [input.id]: file }, wordsOf: track, actor: HUMAN })
          useStudio.setState((s) => ({ jobs: s.jobs.some((x) => x.id === job.id) ? s.jobs : [...s.jobs, job] }))
        }
    } catch (e) {
      useStudio.getState().showToast(plainError(e, m))
    }
  }
  return (
    <button type="button" className="primary" title={t.soundHint(model.name)} disabled={held || files.length === 0 || seq.id !== project.mainSequence} onClick={() => void listen()}>
      {t.sound}
    </button>
  )
}

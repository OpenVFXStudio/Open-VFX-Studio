// "From speech" in the Captions panel: a speech model that is installed writes down what is said, in the clips selected or
// on the whole timeline that is open. Without one the button opens the card that says what it needs.
import { useMemo, useState, type ReactNode } from 'react'
import { useT } from '../i18n'
import { NeedsModelMark } from '../needs/NeedsModel'
import { openNeedsModel, type Need } from '../needs/state'
import { agentBusy, useStudio } from '../store'
import { Ask, Over } from '../ui/Ask'
import { filesOf, heardClips, listen, typedOver, useSpeechModel, useWriting } from './speech'

export type FromSpeech = { name: string; hint: string; off: boolean; /** The model it lacks. */ need: Need | null; run(): void; /** Its question, while it is open. */ asks: ReactNode }
type Go = (typed?: 'replace' | 'newTrack') => void

/** The tool as it is now; null while it is not known whether a model is here. */
export function useFromSpeech(): FromSpeech | null {
  const m = useT()
  const w = m.words.speech
  const [ask, setAsk] = useState<{ lines: number; go: Go } | null>(null)
  const model = useSpeechModel()
  const held = useStudio(agentBusy)
  const project = useStudio((s) => s.project)
  const seq = useStudio((s) => (s.currentSequence ? s.sequences.get(s.currentSequence) : undefined))
  const selection = useStudio((s) => s.selection)
  const writing = useWriting((s) => s.jobs.length > 0)
  const all = useMemo(() => (project && seq ? heardClips(project, seq) : []), [project, seq])
  if (model === null || !seq) return null
  if (!model) {
    const need = { tool: w.name, job: 'speech-to-text' }
    return { name: w.name, hint: w.whole, off: false, need, run: () => openNeedsModel(need), asks: null }
  }
  const chosen = all.filter((c) => selection.includes(c.id))
  const clips = chosen.length ? chosen : all
  const hint = writing ? w.writing : !clips.length ? w.silent : chosen.length ? w.chosen(chosen.length) : w.whole
  const go: Go = (typed) => void listen(model, filesOf(clips), { sequence: seq.id, ...(chosen.length ? { clips: chosen.map((c) => c.id) } : {}), ...(typed && { typed }) })
  const answer = (typed?: 'replace' | 'newTrack') => {
    setAsk(null)
    if (typed) ask?.go(typed)
  }
  return {
    name: w.name,
    hint,
    off: held || writing || !clips.length,
    need: null,
    run: () => {
      const lines = typedOver(seq, clips).length
      if (lines) setAsk({ lines, go })
      else go()
    },
    asks: (
      <Over>
        {ask && (
          <Ask title={w.name} onClose={() => answer()}>
            <p>{w.typed(ask.lines)}</p>
            <div className="confirm-actions">
              <button type="button" onClick={() => answer()}>
                {m.conversations.cancel}
              </button>
              <button type="button" onClick={() => answer('newTrack')}>
                {m.timeline.newTrack}
              </button>
              <button type="button" className="primary" onClick={() => answer('replace')}>
                {m.words.replace}
              </button>
            </div>
          </Ask>
        )}
      </Over>
    ),
  }
}

/** Its button, in the empty panel. */
export function FromSpeechButton({ tool }: { tool: FromSpeech }) {
  return (
    <>
      <button type="button" className={tool.need ? undefined : 'primary'} title={tool.hint} disabled={tool.off} onClick={tool.run}>
        {tool.name}
      </button>
      {tool.need && <NeedsModelMark need={tool.need} />}
    </>
  )
}

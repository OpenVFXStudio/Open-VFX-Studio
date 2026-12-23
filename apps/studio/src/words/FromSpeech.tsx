// "From speech" in the Captions panel: a speech model that is installed writes down what is said, in the clips selected or
// on the whole timeline that is open. Without one the button opens the card that says what it needs.
import { useMemo } from 'react'
import { useT } from '../i18n'
import { NeedsModelMark } from '../needs/NeedsModel'
import { openNeedsModel, type Need } from '../needs/state'
import { agentBusy, useStudio } from '../store'
import { filesOf, heardClips, listen, useSpeechModel, useWriting } from './speech'

export type FromSpeech = { name: string; hint: string; off: boolean; /** The model it lacks. */ need: Need | null; run(): void }

/** The tool as it is now; null while it is not known whether a model is here. */
export function useFromSpeech(): FromSpeech | null {
  const w = useT().words.speech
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
    return { name: w.name, hint: w.whole, off: false, need, run: () => openNeedsModel(need) }
  }
  const chosen = all.filter((c) => selection.includes(c.id))
  const clips = chosen.length ? chosen : all
  const hint = writing ? w.writing : !clips.length ? w.silent : chosen.length ? w.chosen(chosen.length) : w.whole
  return {
    name: w.name,
    hint,
    off: held || writing || !clips.length,
    need: null,
    run: () => void listen(model, filesOf(clips), { sequence: seq.id, ...(chosen.length ? { clips: chosen.map((c) => c.id) } : {}) }),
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

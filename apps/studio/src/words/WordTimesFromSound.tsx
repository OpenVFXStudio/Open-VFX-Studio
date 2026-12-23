// "From sound": a speech model that is installed listens to the files under the lines and says when each word is said
// (speech.ts, with `wordsOf`). The lines keep their words and their looks.
import { itemEnd } from '@ovs/project'
import { useT } from '../i18n'
import { NeedsModelMark } from '../needs/NeedsModel'
import { openNeedsModel } from '../needs/state'
import { useStudio } from '../store'
import type { Chosen } from './look'
import { filesOf, heardClips, listen, useSpeechModel } from './speech'

/** `even`: the way that needs no model, which the card of what is needed offers beside it. */
export function WordTimesFromSound({ lines, held, even }: { lines: readonly Chosen[]; held: boolean; even(): void }) {
  const t = useT().spoken
  const model = useSpeechModel()
  const project = useStudio((s) => s.project)
  const seq = useStudio((s) => (s.currentSequence ? s.sequences.get(s.currentSequence) : undefined))
  if (model === null || !project || !seq) return null
  if (!model) {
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
  const spans = lines.map((l) => ({ start: l.item.start, end: itemEnd(l.item) }))
  const files = filesOf(heardClips(project, seq), spans)
  const ask = async () => {
    for (const track of new Set(lines.map((l) => l.track.id))) await listen(model, files, { sequence: seq.id, wordsOf: track })
  }
  return (
    <button type="button" className="primary" title={t.soundHint(model.name)} disabled={held || files.length === 0} onClick={() => void ask()}>
      {t.sound}
    </button>
  )
}

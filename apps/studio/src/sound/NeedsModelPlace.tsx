// The one place of the sound tools for the shared "Needs model" mark and its card (DESIGN.md, "Needs model"; built with the
// masks and the tracking). Until those are here: the mark as plain text, and the button hands the agent the request. Swap
// the two bodies for the shared ones and nothing else of the sound tools changes.
import { useT } from '../i18n'
import { useStudio } from '../store'

/** Beside the tool's name while no installed model does its job. */
export function NeedsModelMark() {
  const m = useT()
  return <span className="noise-mark">{m.noise.needsModel}</span>
}

/** What a press on such a tool does: the agent is asked for a model that does `request` (the job, this PC, the contract). */
export function openNeedsModel(request: string): void {
  useStudio.getState().askAgent(request)
}

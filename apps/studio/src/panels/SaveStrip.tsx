// While the project cannot be saved (the disk is full, its folder is gone): a line of its own under the title bar until a
// save works, as nothing else on the screen tells it. The core keeps the edits and tries again by itself (saving.rs).
import { useT } from '../i18n'
import { useStudio } from '../store'
import '../styles/alerts.css'

export function SaveStrip() {
  const m = useT().saves
  const problem = useStudio((s) => s.saveProblem)
  if (!problem) return null
  const why = Object.hasOwn(m.why, problem.code) ? m.why[problem.code] : m.why.other
  return (
    <section role="alert" aria-label={m.region} className="closing-strip save-strip" title={problem.message}>
      <p>
        <strong>{why}</strong> {m.keepOpen}
      </p>
    </section>
  )
}

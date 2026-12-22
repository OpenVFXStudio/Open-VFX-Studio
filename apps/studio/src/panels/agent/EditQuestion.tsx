// An agent in its own app wants to edit while the agent here works: the one time OVS asks who goes on. Finishing first
// loses nothing, so it is the primary answer; the question is not put again while this work runs.
import { agentName } from '../../agents'
import { api } from '../../api'
import { plainError } from '../../errors'
import { t, useT } from '../../i18n'
import { useStudio } from '../../store'

export function EditQuestion() {
  const request = useStudio((s) => s.control.request)
  const all = useT()
  const m = all.agentWindow.question
  if (!request) return null
  const answer = (owner: 'inApp' | 'external') => void api.post('/api/control', { owner }).catch((e) => useStudio.getState().showToast(plainError(e, t())))
  return (
    <div data-testid="edit-question" className="edit-question" role="alert">
      <p>{m.wants(agentName(request.client, all))}</p>
      <div className="actions">
        <button type="button" className="primary" onClick={() => answer('inApp')}>
          {m.finishFirst}
        </button>
        <button type="button" title={m.letItWhat} onClick={() => answer('external')}>
          {m.letIt}
        </button>
      </div>
    </div>
  )
}

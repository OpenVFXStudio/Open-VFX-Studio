// A whole request made in OVS (Make with agent), given to the agent that is there. The agent here gets it as a message at
// once. One in its own app cannot be written to: it is left as a comment, which that agent reads with the frame it is on
// (get_pending_edits), and the agent window shows a sentence to paste there.
import { asksOwnApp, lacks } from './agents'
import { api, ApiError } from './api'
import { plainError } from './errors'
import { t } from './i18n'
import { HUMAN, useStudio } from './store'

/** `at` (a frame of the open timeline) and `itemIds`: what a comment of it points at. */
export type AgentRequest = { text: string; at: number; itemIds: string[] }

/** Whether it is with the agent, or in the agent window for the user to go on with; false: said why, nothing was left. */
export async function giveToAgent(r: AgentRequest): Promise<boolean> {
  const { loadAgentSettings, showToast, askAgent, setAgentOpen } = useStudio.getState()
  if (!useStudio.getState().agentSettings) await loadAgentSettings().catch(() => undefined)
  const s = useStudio.getState()

  if (asksOwnApp(s)) {
    const sequence = s.currentSequence
    try {
      await api.post('/api/comments', { sequence, actor: HUMAN, captureFrame: true, comment: { at: r.at, text: r.text, region: null, drawing: null, itemIds: r.itemIds } })
    } catch (e) {
      showToast(t().overlay.failed(plainError(e, t())))
      return false
    }
    // Some agents' apps hear of it at once. With none connected it waits: the comment is read by the next that comes.
    await api.post('/api/send-to-agent', { sequence, mode: 'connected' }).catch((e: unknown) => {
      if (!(e instanceof ApiError && e.error.code === 'NoAgent')) showToast(plainError(e, t()))
    })
    useStudio.setState({ handedRequest: t().agentWindow.own.doRequests })
    setAgentOpen(true)
    return true
  }

  // An agent that cannot start yet: the window says what is missing, with the request in its message box.
  if (!s.agentSettings || lacks(s.agentSettings) || s.chat.status.state === 'needsSignIn') {
    askAgent(r.text)
    return true
  }
  setAgentOpen(true)
  try {
    await api.post('/api/chat/prompt', { text: r.text })
  } catch (e) {
    askAgent(r.text)
    showToast(plainError(e, t()))
  }
  return true
}

// The agent's conversations (spec: 2026-12-08-agent-conversations-design.md): start a new one, open or delete one. A
// switch while the agent works asks first (the core answers 409 AgentWorking), then goes on with force.
import { api, ApiError } from './api'
import { t } from './i18n'
import { useStudio } from './store'
import { askConfirm } from './ui/ConfirmDialog'

/** Runs `send`; when the agent is working, asks whether to stop it and, on yes, sends again with force. */
async function switching(send: (force: boolean) => Promise<unknown>): Promise<boolean> {
  try {
    await send(false)
    return true
  } catch (e) {
    if (e instanceof ApiError && e.status === 409 && e.error.code === 'AgentWorking') {
      const m = t()
      if (!(await askConfirm(m.conversations.workingAsk, m.conversations.stopAndSwitch))) return false
      try {
        await send(true)
        return true
      } catch (again) {
        useStudio.getState().showToast(again instanceof ApiError ? again.error.message : String(again))
        return false
      }
    }
    useStudio.getState().showToast(e instanceof ApiError ? e.error.message : String(e))
    return false
  }
}

export const newConversation = (): Promise<boolean> => switching((force) => api.post('/api/chat/new', force ? { force } : {}))

export const openConversation = (id: string): Promise<boolean> => switching((force) => api.post('/api/chat/open', force ? { id, force } : { id }))

/** Deletes a conversation after the user confirms (it cannot be undone). */
export async function deleteConversation(id: string): Promise<boolean> {
  const m = t()
  if (!(await askConfirm(m.conversations.deleteAsk, m.conversations.delete, undefined, true))) return false
  return switching((force) => api.delete(`/api/chat/conversations/${encodeURIComponent(id)}`, force ? { force } : {}))
}

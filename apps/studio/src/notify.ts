// Notifications in the studio: the shell keeps the settings and sends them (apps/desktop/src/alerts.ts); this reads
// them, says until when they are muted, and goes where a clicked one leads.
import { useEffect, useState } from 'react'
import { notifyBridge, type NoteOpen, type NotifyState } from './desktop'
import type { Messages } from './i18n'
import { openAddonStore } from './panels/ModelStore'
import { useStudio } from './store'
import { openLibrary } from './workspace/state'

/** The settings and whether they are muted now; null outside the desktop app. */
export function useNotify(): NotifyState | null {
  const [s, set] = useState<NotifyState | null>(() => notifyBridge()?.get() ?? null)
  useEffect(() => notifyBridge()?.onState(set), [])
  return s
}

/** "Muted until 3:30 PM", with the day when it is not today's; "Muted" until it is turned on again. */
export function mutedLine(s: NotifyState, m: Messages, lang: string, now = new Date()): string {
  const until = s.settings.mute?.until
  if (until == null) return m.notify.muted
  const d = new Date(until)
  // The two apart: together, Korean puts the day in brackets.
  const day = d.toDateString() === now.toDateString() ? '' : `${d.toLocaleDateString(lang, { weekday: lang === 'ko' ? 'long' : 'short' })} `
  return m.notify.mutedUntil(day + d.toLocaleTimeString(lang, { hour: 'numeric', minute: '2-digit' }))
}

function go(to: NoteOpen): void {
  if (to.to === 'agent') useStudio.getState().setAgentOpen(true)
  else if (to.to === 'library') openAddonStore({ view: 'models', ...(to.name ? { q: to.name } : {}) })
  else openLibrary(to.to)
}
/** Follows clicked notifications. Returns a function that stops. */
export const watchNotifications = (): (() => void) => notifyBridge()?.onOpen(go) ?? (() => {})

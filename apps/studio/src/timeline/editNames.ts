// What an edit of several ops is called in the project's history: English, as agents read it there too. History shows it
// in the words of the command's menu entry; an edit without a name is listed by its ops ("Trim, Move ×12").
import type { Messages } from '../i18n'

export const EDIT_NAMES = { deleteClose: 'Ripple delete', closeGap: 'Close gap', paste: 'Paste', duplicate: 'Duplicate', detach: 'Detach sound', link: 'Link', unlink: 'Unlink', resync: 'Put back in sync', transition: 'Transition', transitionOff: 'Remove transition', fade: 'Fade' } as const
export type EditName = keyof typeof EDIT_NAMES

const BY_TEXT = new Map<string, EditName>(Object.entries(EDIT_NAMES).map(([id, text]) => [text, id as EditName]))
/** The user's words for a name History has; null for anything else. */
export function editNamed(text: string, m: Messages): string | null {
  const id = BY_TEXT.get(text)
  if (id === 'transition' || id === 'transitionOff' || id === 'fade') return m.cuts.edit[id]
  return id === undefined ? null : id === 'closeGap' ? m.timeline.closeGap : m.commands[id]
}

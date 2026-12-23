// What an edit of several ops is called in the project's history: English, as agents read it there too. History shows it
// in the words of the command's menu entry; an edit without a name is listed by its ops ("Trim, Move ×12").
import type { Messages } from '../i18n'

export const EDIT_NAMES = { deleteClose: 'Ripple delete', trimBefore: 'Trim start to playhead', trimAfter: 'Trim end to playhead', closeGap: 'Close gap', paste: 'Paste', duplicate: 'Duplicate', detach: 'Detach sound', freezeFrame: 'Freeze frame', link: 'Link', unlink: 'Unlink', resync: 'Put back in sync', keys: 'Edit keyframes', splitLine: 'Split caption', joinLine: 'Join captions', replaceText: 'Replace in captions', shiftLines: 'Shift captions', cutWords: 'Cut from the video', captionLook: 'Caption look', wordTimes: 'Word times', textFields: 'Text settings', addText: 'Add a text', transition: 'Transition', transitionOff: 'Remove transition', fade: 'Fade', pasteSettings: 'Paste settings', exchange: 'Replace clip', insert: 'Insert', overwrite: 'Overwrite', marks: 'Mark part of a file' } as const
export type EditName = keyof typeof EDIT_NAMES

const BY_TEXT = new Map<string, EditName>(Object.entries(EDIT_NAMES).map(([id, text]) => [text, id as EditName]))
/** The user's words for a name History has; null for anything else. */
export function editNamed(text: string, m: Messages): string | null {
  const id = BY_TEXT.get(text)
  if (id === undefined) return null
  if (id === 'transition' || id === 'transitionOff' || id === 'fade') return m.cuts.edit[id]
  if (id === 'marks') return m.media.source.marks
  if (id === 'pasteSettings') return m.pasted.title
  if (id === 'exchange') return m.pasted.exchange.edit
  if (id === 'wordTimes') return m.spoken.edit
  if (id in m.words.edits) return m.words.edits[id as keyof Messages['words']['edits']]
  return id === 'closeGap' ? m.timeline.closeGap : id === 'keys' ? m.graph.edited : m.commands[id as Exclude<EditName, 'closeGap' | 'keys' | 'marks' | 'wordTimes' | 'pasteSettings' | 'exchange' | 'transition' | 'transitionOff' | 'fade' | keyof Messages['words']['edits']>]
}

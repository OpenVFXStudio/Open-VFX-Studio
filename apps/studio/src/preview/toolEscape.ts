// Escape does one thing at a press. What lies on top has it first: a dialog, a menu, the agent's window, a field that is
// typed in, then full screen; only then does it put away the tool that is held over the picture.
import { dialogOpen } from '../ui/dialogKeys'
import { useViewer } from './viewer'

const OWN = '.agent-window, input:not([type="range"], [type="checkbox"], [type="radio"]), textarea, select, [contenteditable]'

/** Takes an Escape that is the tool's (true), so that nothing else acts on it. */
export function takesEscape(e: KeyboardEvent): boolean {
  if (e.key !== 'Escape' || e.defaultPrevented || useViewer.getState().full || dialogOpen() || document.querySelector('[role="menu"]')) return false
  if (e.target instanceof Element && e.target.closest(OWN)) return false
  e.preventDefault()
  e.stopPropagation()
  return true
}

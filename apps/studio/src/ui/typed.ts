// What is typed is kept, whatever is pressed next. Fields save when the focus leaves them, but a press on the timeline or
// the picture chooses another clip before the browser moves the focus: the field was taken away with the words in it, or
// saved them to the clip chosen next. So a press outside the field makes the focus leave it first, for every field there
// is; what the press does then starts from the project with the words in it. Escape is the field's own: it has nothing
// left to save by then.
import { flushSync } from 'react-dom'
import { focusTimeline } from '../timeline/focus'

/** Kinds of input that are not typed in. */
const NOT_TYPED = /^(range|checkbox|radio|color|file|button|submit|reset|image)$/

/** The number fields beside the timeline: the inspector's, the graph's and the mixer's. */
const NUMBERS = ':is([data-panel="inspector"], [data-panel="graph"], [data-panel="mixer"]) input[inputmode="decimal"]'

/** The field being typed in, or null. */
function typedIn(): HTMLElement | null {
  const el = document.activeElement
  if (!(el instanceof HTMLElement)) return null
  if (el instanceof HTMLInputElement) return NOT_TYPED.test(el.type) ? null : el
  return el instanceof HTMLTextAreaElement || el.isContentEditable ? el : null
}

/** The press is on a scroll bar, which leaves the focus where it is. */
function onScrollBar(e: MouseEvent, el: Element): boolean {
  return el.clientWidth > 0 && (e.offsetX >= el.clientWidth + el.clientLeft || e.offsetY >= el.clientHeight + el.clientTop) && /auto|scroll/.test(getComputedStyle(el).overflow)
}

/** The focus leaves the field being typed in, and what that changes is there when this returns. */
export function leaveField(): void {
  const el = typedIn()
  if (el) flushSync(() => el.blur())
}

/** Watches from now on; returns what ends it. A button that works on the words at the text cursor says `data-keeps-cursor`:
 *  it saves them itself, and the cursor stays where it is. */
export function keepTyped(): () => void {
  const onPress = (e: PointerEvent) => {
    const at = e.target
    const el = typedIn()
    if (!el || !(at instanceof Element) || el.contains(at) || onScrollBar(e, at)) return
    if (el instanceof HTMLTextAreaElement && at.closest('[data-keeps-cursor]')) return
    leaveField()
  }
  const onKey = (e: KeyboardEvent) => {
    if (e.key === 'F4' && e.altKey) leaveField()
    // Enter keeps a number: the next key is the timeline's, so Ctrl+Z takes the change back and Space plays. After the
    // field's own Enter, which saves it.
    if (e.key === 'Enter' && !e.isComposing && e.target instanceof HTMLInputElement && e.target.matches(NUMBERS)) {
      const field = e.target
      setTimeout(() => {
        if (document.activeElement === field) focusTimeline()
      })
    }
  }
  window.addEventListener('pointerdown', onPress, true)
  // The window closes with the focus in a field: by its key, or from the taskbar.
  window.addEventListener('keydown', onKey, true)
  window.addEventListener('beforeunload', leaveField)
  return () => {
    window.removeEventListener('pointerdown', onPress, true)
    window.removeEventListener('keydown', onKey, true)
    window.removeEventListener('beforeunload', leaveField)
  }
}

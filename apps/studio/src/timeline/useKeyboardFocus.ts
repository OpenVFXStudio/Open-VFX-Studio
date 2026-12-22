// The line around the timeline while the keyboard is on it. The browser's own :focus-visible also shows it after a key
// pressed in the middle of work with the mouse (V, then a drag), so it is asked what brought the focus: Tab or a press.
import { useEffect, type RefObject } from 'react'

/** Marks `el` with data-keyboard while it has a focus that came by Tab. */
export function useKeyboardFocus(el: RefObject<HTMLElement>): void {
  useEffect(() => {
    const me = el.current
    if (!me) return
    let tabbed = false
    const key = (e: KeyboardEvent) => {
      if (e.key === 'Tab' && !e.altKey && !e.ctrlKey && !e.metaKey) tabbed = true
    }
    const press = () => {
      tabbed = false
      me.removeAttribute('data-keyboard')
    }
    const focus = (e: FocusEvent) => e.target === me && me.toggleAttribute('data-keyboard', tabbed)
    window.addEventListener('keydown', key, true)
    window.addEventListener('pointerdown', press, true)
    me.addEventListener('focusin', focus)
    return () => {
      window.removeEventListener('keydown', key, true)
      window.removeEventListener('pointerdown', press, true)
      me.removeEventListener('focusin', focus)
    }
  }, [el])
}

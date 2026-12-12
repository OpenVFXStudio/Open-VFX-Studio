// Floating things fade out before they go (DESIGN.md §9): a dialog, menu, toast, notice or the agent window that its
// owner stops rendering is kept on the page for 120 ms, out of reach and fading (styles.css: .leave[data-leaving]),
// then dropped. What it holds can ask useLeaving() (a menu drawn in a portal sits outside the wrapper the CSS reads).
// Shown again while it fades, it comes back as a new one (fresh state, its opening effects run again). Reduced motion:
// it goes at once.
import { Fragment, createContext, useContext, useEffect, useLayoutEffect, useRef, useState, type ReactNode, type RefObject } from 'react'
import { DUR_FAST, motionOn } from './motion'

const Leaving = createContext(false)

/** True while the closest Leave is fading what it holds out. */
export const useLeaving = (): boolean => useContext(Leaving)

const present = (n: ReactNode) => n !== null && n !== undefined && n !== false && n !== ''

export function Leave({ children }: { children: ReactNode }) {
  const here = present(children)
  const last = useRef<ReactNode>(null)
  if (here) last.current = children
  const [was, setWas] = useState(here)
  const [left, setLeaving] = useState(false)
  // Each showing is its own instance: shown again while the last one fades, that one is dropped, not reused.
  const [shown, setShown] = useState(0)
  // Read in the same render it changes in (the state set here only shows in the next one).
  const leaving = here === was ? left : !here && motionOn()
  if (here !== was) {
    setWas(here)
    setLeaving(leaving)
    if (here && left) setShown(shown + 1)
  }
  useEffect(() => {
    if (!leaving) return
    const t = setTimeout(() => {
      last.current = null
      setLeaving(false)
    }, DUR_FAST)
    return () => clearTimeout(t)
  }, [leaving])
  const ref = useRef<HTMLDivElement>(null)
  useLayoutEffect(() => {
    if (ref.current) ref.current.inert = leaving
  }, [leaving, here])
  if (!here && !leaving) return null
  return (
    <div ref={ref} className="leave" data-leaving={leaving ? '' : undefined} aria-hidden={leaving || undefined}>
      <Leaving.Provider value={leaving}>
        <Fragment key={shown}>{here ? children : last.current}</Fragment>
      </Leaving.Provider>
    </div>
  )
}

/**
 * Focus moves into a dialog when it opens (`first`, else the dialog itself) and goes back to what had it when the
 * dialog closes: the moment it starts to fade (it is inert from then on, so the keyboard would land on the page's body),
 * or at unmount where nothing fades. It goes back only while the focus is still in the dialog or nowhere, so what
 * opened as the dialog closed (the agent window's message box after Ask the agent) keeps it.
 */
export function useFocusBack(box: RefObject<HTMLElement | null>, first?: () => HTMLElement | null | undefined): void {
  const leaving = useLeaving()
  const back = useRef<HTMLElement | null>(null)
  const given = useRef(false)
  const give = useRef(() => {
    if (given.current) return
    given.current = true
    const now = document.activeElement
    const free = !now || now === document.body || !!box.current?.contains(now)
    if (free && back.current?.isConnected) back.current.focus()
  }).current
  const firstRef = useRef(first)
  firstRef.current = first
  useEffect(() => {
    back.current = document.activeElement as HTMLElement | null
    given.current = false
    ;(firstRef.current?.() ?? box.current)?.focus()
    return give
  }, [box, give])
  // Before Leave makes the dialog inert (a child's layout effect runs before its parent's).
  useLayoutEffect(() => {
    if (leaving) give()
  }, [leaving, give])
}

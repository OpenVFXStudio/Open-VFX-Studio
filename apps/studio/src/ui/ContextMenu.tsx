// The one context menu (DESIGN.md §5, context menus): opened at the pointer by a right-click, or from the keyboard
// (Shift+F10, the menu key) at the thing that has focus. Glass like the title bar's menus; focus moves to the first
// item that can be used, the arrow keys move, Enter runs, Escape or a click elsewhere closes and focus goes back.
// Items that cannot be used are greyed, and one line under them says why.
import { useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent as ReactKeyboardEvent, type MouseEvent as ReactMouseEvent } from 'react'
import { createPortal } from 'react-dom'
import { useLeaving } from './Leave'

/** `separatorBefore`: a line above it (the last group, e.g. Delete…); `heading`: a group's quiet name above it (Add
 *  effect's Built in, Kept…); `danger`: it deletes, so its words are red; `onContext`: the item has a menu of its own
 *  (a right-click on it, or Shift+F10 / the menu key while it has focus): this menu closes and that one opens. */
export type MenuItem = {
  id: string
  label: string
  run: () => void
  disabled?: boolean
  separatorBefore?: boolean
  heading?: string
  danger?: boolean
  onContext?: (at: MenuAt) => void
}
/** Where a menu opens (viewport pixels) and what had focus before it. */
export type MenuAt = { x: number; y: number; back: HTMLElement | null }

/** Whether a key event asks for the context menu (Shift+F10 or the menu key). */
export const isMenuKey = (e: { key: string; shiftKey: boolean }): boolean => e.key === 'ContextMenu' || (e.key === 'F10' && e.shiftKey)

/** Where a keyboard-opened menu goes: under the element's top-left corner. */
export function menuAtElement(el: HTMLElement): MenuAt {
  const r = el.getBoundingClientRect()
  return { x: r.left + 12, y: r.top + Math.min(r.height, 24), back: el }
}

export function ContextMenu({ at, label, items, note, onClose }: { at: MenuAt; label: string; items: MenuItem[]; /** Why the greyed items are off. */ note?: string | null; onClose: () => void }) {
  const ref = useRef<HTMLDivElement>(null)
  const [pos, setPos] = useState({ left: at.x, top: at.y })
  // Its owner let it go (ui/Leave.tsx): it fades back toward the pointer.
  const leaving = useLeaving()
  const close = (focusBack = true) => {
    onClose()
    if (focusBack) at.back?.focus?.()
  }
  const closeRef = useRef(close)
  closeRef.current = close

  // Kept inside the window.
  useLayoutEffect(() => {
    const el = ref.current
    if (!el) return
    const r = el.getBoundingClientRect()
    const w = window.innerWidth || 0
    const h = window.innerHeight || 0
    setPos({ left: w && at.x + r.width > w - 4 ? Math.max(4, w - r.width - 4) : at.x, top: h && at.y + r.height > h - 4 ? Math.max(4, at.y - r.height) : at.y })
  }, [at])
  useEffect(() => {
    const first = ref.current?.querySelector<HTMLElement>('[role=menuitem]:not([aria-disabled=true])') ?? ref.current
    first?.focus({ preventScroll: true })
  }, [])
  // The Leave wrapper's inert does not reach into a portal: the menu leaving is made inert itself, and stops closing
  // on clicks and resizes (it is closed already).
  useLayoutEffect(() => {
    if (ref.current) ref.current.inert = leaving
  }, [leaving])
  useEffect(() => {
    if (leaving) return
    const onDown = (e: MouseEvent) => {
      if (!ref.current?.contains(e.target as Node)) closeRef.current(false)
    }
    const onAway = () => closeRef.current(false)
    window.addEventListener('mousedown', onDown, true)
    window.addEventListener('blur', onAway)
    window.addEventListener('resize', onAway)
    return () => {
      window.removeEventListener('mousedown', onDown, true)
      window.removeEventListener('blur', onAway)
      window.removeEventListener('resize', onAway)
    }
  }, [leaving])

  // Every key stays in the menu: React carries events from a portal up to the component that opened it (the timeline's
  // Delete, S and Ctrl+Z must not act on the clip behind the menu).
  const onKey = (e: ReactKeyboardEvent) => {
    e.stopPropagation()
    const list = [...(ref.current?.querySelectorAll<HTMLElement>('[role=menuitem]:not([aria-disabled=true])') ?? [])]
    const i = list.indexOf(document.activeElement as HTMLElement)
    if (e.key === 'Escape') close()
    else if (e.key === 'Tab') close()
    else if (e.key === 'ArrowDown') list[(i + 1) % list.length]?.focus()
    else if (e.key === 'ArrowUp') list[(i - 1 + list.length) % list.length]?.focus()
    else if (e.key === 'Home') list[0]?.focus()
    else if (e.key === 'End') list.at(-1)?.focus()
    else return
    e.preventDefault()
  }

  return createPortal(
    <div
      ref={ref}
      role="menu"
      aria-label={label}
      aria-describedby={note ? 'context-menu-note' : undefined}
      tabIndex={-1}
      aria-hidden={leaving || undefined}
      className={leaving ? 'menu context-menu is-leaving' : 'menu context-menu'}
      // It grows from the pointer (DESIGN.md §9), wherever the window's edges put the menu: flipped above it, the
      // origin is the menu's lower edge.
      style={{ left: pos.left, top: pos.top, transformOrigin: `${at.x - pos.left}px ${at.y - pos.top}px` }}
      onKeyDown={onKey}
      onContextMenu={(e) => e.preventDefault()}
    >
      {items.flatMap((it) => [
        ...(it.separatorBefore ? [<div key={`${it.id}-sep`} role="separator" className="menu-sep" />] : []),
        ...(it.heading
          ? [
              <div key={`${it.id}-heading`} role="presentation" className="menu-heading">
                {it.heading}
              </div>,
            ]
          : []),
        <button
          key={it.id}
          type="button"
          role="menuitem"
          tabIndex={-1}
          className={it.danger ? 'menu-item danger' : 'menu-item'}
          aria-disabled={it.disabled || undefined}
          aria-describedby={it.disabled && note ? 'context-menu-note' : undefined}
          // The pointer moves the focus, so one item is lit at a time.
          onMouseEnter={(e) => !it.disabled && e.currentTarget.focus({ preventScroll: true })}
          {...(it.onContext && !it.disabled
            ? {
                onContextMenu: (e: ReactMouseEvent<HTMLButtonElement>) => {
                  e.preventDefault()
                  e.stopPropagation()
                  close(false)
                  it.onContext!({ x: e.clientX, y: e.clientY, back: at.back })
                },
                onKeyDown: (e: ReactKeyboardEvent<HTMLButtonElement>) => {
                  if (!isMenuKey(e)) return
                  e.preventDefault()
                  e.stopPropagation()
                  const there = menuAtElement(e.currentTarget)
                  close(false)
                  it.onContext!({ ...there, back: at.back })
                },
              }
            : {})}
          onClick={() => {
            if (it.disabled) return
            close()
            it.run()
          }}
        >
          <span className="menu-label">{it.label}</span>
        </button>,
      ])}
      {note && (
        <p id="context-menu-note" className="menu-note" role="presentation">
          {note}
        </p>
      )}
    </div>,
    document.body,
  )
}

// The one context menu (DESIGN.md §5, context menus): opened at the pointer by a right-click, or from the keyboard
// (Shift+F10, the menu key) at the thing that has focus. Glass like the title bar's menus; focus moves to the first
// item that can be used, the arrow keys move, Enter runs, Escape or a click elsewhere closes and focus goes back.
// Items that cannot be used are greyed, and one line under them says why.
import { useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent as ReactKeyboardEvent, type MouseEvent as ReactMouseEvent } from 'react'
import { createPortal } from 'react-dom'
import { useLeaving } from './Leave'

/** `separatorBefore`: a line above it (the last group, e.g. Delete…); `heading`: a group's quiet name above it (Add
 *  effect's Built in, Kept…); `danger`: it deletes, so its words are red; `onContext`: the item has a menu of its own
 *  (a right-click on it, or Shift+F10 / the menu key while it has focus): this menu closes and that one opens;
 *  `checked`: one of a set of choices, ticked when it is the one in use; `swatch`: a dot of this colour before it. */
export type MenuItem = {
  id: string
  label: string
  run: () => void
  disabled?: boolean
  separatorBefore?: boolean
  heading?: string
  danger?: boolean
  onContext?: (at: MenuAt) => void
  checked?: boolean
  /** `checked` is its own switch, not one of a set to choose from. */
  toggles?: true
  swatch?: string
  /** The key that does the same, at the right. */
  shortcut?: string
}
/** A rectangle in viewport pixels. */
export type Rect = { left: number; top: number; right: number; bottom: number }
/** Where a menu opens (viewport pixels) and what had focus before it. `anchor`: the button it opens from; the menu
 *  then goes under it, or above it when there is no room below, and never over it. */
export type MenuAt = { x: number; y: number; back: HTMLElement | null; anchor?: Rect }

/** Whether a key event asks for the context menu (Shift+F10 or the menu key). */
export const isMenuKey = (e: { key: string; shiftKey: boolean }): boolean => e.key === 'ContextMenu' || (e.key === 'F10' && e.shiftKey)

/** Where a keyboard-opened menu goes: under the element's top-left corner. */
export function menuAtElement(el: HTMLElement): MenuAt {
  const r = el.getBoundingClientRect()
  return { x: r.left + 12, y: r.top + Math.min(r.height, 24), back: el }
}

/** A menu opened from button `el` (Add effect, ⋯): anchored to it. */
export function menuAtAnchor(el: HTMLElement): MenuAt {
  const r = el.getBoundingClientRect()
  return { x: r.left, y: r.bottom + GAP, back: el, anchor: { left: r.left, top: r.top, right: r.right, bottom: r.bottom } }
}

/** The items that can be used. */
const ITEM = '[role^=menuitem]:not([aria-disabled=true])'

/** The room kept between a menu and its button, and between a menu and the window's edges. */
const GAP = 4

/**
 * Where a menu of size `w`×`h` goes in a `W`×`H` window. From an anchor: under it (`bottom + 4`), else above it (ending
 * at `top − 4`), else on the side with more room with `maxHeight` (it scrolls); a button in the window's right half
 * gets the menu right-aligned to it. From a point: there, else moved back inside the window (above the point when
 * there is no room below). `W` or `H` 0 (nothing measured): at the point.
 */
export function placeMenu(at: MenuAt, w: number, h: number, W: number, H: number): { left: number; top: number; maxHeight?: number } {
  if (!W || !H) return { left: at.x, top: at.y }
  const inside = (left: number) => Math.max(GAP, Math.min(left, W - w - GAP))
  const a = at.anchor
  if (!a) {
    const left = at.x + w > W - GAP ? Math.max(GAP, W - w - GAP) : at.x
    if (at.y + h <= H - GAP) return { left, top: at.y }
    if (at.y - h >= GAP) return { left, top: at.y - h }
    return { left, top: GAP, maxHeight: H - 2 * GAP }
  }
  const left = inside(a.right > W / 2 ? a.right - w : a.left)
  const below = H - GAP - (a.bottom + GAP)
  const above = a.top - GAP - GAP
  if (h <= below) return { left, top: a.bottom + GAP }
  if (h <= above) return { left, top: a.top - GAP - h }
  if (above > below) return { left, top: GAP, maxHeight: Math.max(0, above) }
  return { left, top: a.bottom + GAP, maxHeight: Math.max(0, below) }
}

export function ContextMenu({ at, label, items, note, onClose }: { at: MenuAt; label: string; items: MenuItem[]; /** Why the greyed items are off. */ note?: string | null; onClose: () => void }) {
  const ref = useRef<HTMLDivElement>(null)
  const [pos, setPos] = useState<{ left: number; top: number; maxHeight?: number }>({ left: at.x, top: at.y })
  // Its owner let it go (ui/Leave.tsx): it fades back toward the pointer.
  const leaving = useLeaving()
  const close = (focusBack = true) => {
    onClose()
    if (focusBack) at.back?.focus?.()
  }
  const closeRef = useRef(close)
  closeRef.current = close

  // Kept inside the window, measured again when what it holds changes while open (Add effect fills in once the list is
  // read). Its whole height is the scroll height: a height it was held to before does not count.
  const count = items.length
  useLayoutEffect(() => {
    const el = ref.current
    if (!el) return
    setPos(placeMenu(at, el.offsetWidth, el.scrollHeight, window.innerWidth || 0, window.innerHeight || 0))
  }, [at, count, note])
  useEffect(() => {
    const first = ref.current?.querySelector<HTMLElement>(ITEM) ?? ref.current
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
    const list = [...(ref.current?.querySelectorAll<HTMLElement>(ITEM) ?? [])]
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
      style={{ left: pos.left, top: pos.top, ...(pos.maxHeight !== undefined ? { maxHeight: pos.maxHeight } : {}), transformOrigin: `${at.x - pos.left}px ${at.y - pos.top}px` }}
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
          role={it.checked === undefined ? 'menuitem' : it.toggles ? 'menuitemcheckbox' : 'menuitemradio'}
          aria-checked={it.checked}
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
          {it.swatch && <span className="menu-swatch" aria-hidden="true" style={{ background: it.swatch }} />}
          <span className="menu-label">{it.label}</span>
          {it.shortcut && <kbd className="menu-shortcut">{it.shortcut}</kbd>}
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

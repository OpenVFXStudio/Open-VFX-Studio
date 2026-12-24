// The agent floats (spec: Open-VFX-Studio-dev specs/2026-12-08-floating-agent-design.md): an orb at the bottom right, from
// the welcome screen on, that opens a chat window holding everything the Agent tab had. Ctrl+J toggles it,
// Escape closes it; it can be dragged by its header and stays where it was put, and resized from its top and left
// edges (it sits above the orb, so it grows up and left); its size is kept.
import { useEffect, useLayoutEffect, useRef, useState, type PointerEvent as ReactPointerEvent } from 'react'
import { useT } from '../i18n'
import { useStudio } from '../store'
import type { ChatState } from '../chat'
import { LiveMark } from '../mark/LiveMark'
import type { Sign } from '../mark/player'
import { AppMark } from './AppMark'
import { forgetKept, readKept, writeKept } from '../kept'
import { newConversation } from '../conversations'
import { AgentOptions } from './agent/AgentOptions'
import { ChatPanel } from './ChatPanel'
import { ConversationList } from './ConversationList'
import { dialogOpen } from '../ui/dialogKeys'
import { Leave } from '../ui/Leave'
import { ORB, useOrb } from '../workspace/orbRoom'

/** Where the dock sits: its distance from the window's right and bottom edges. */
export type DockPos = { right: number; bottom: number }
const EDGE = 8
const GAP = 12
const KEY = 'ovs.agentDock'
const SIZE_KEY = 'ovs.agentWindow'
const ORB_SIZE = { w: ORB, h: ORB }
const MIN_W = 320
const MIN_H = 360
const clamp = (v: number, lo: number, hi: number) => Math.min(Math.max(v, lo), Math.max(lo, hi))

export type WinSize = { w: number; h: number }
/** The window's first size: 380 × min(560, height - 140). */
const defaultSize = (v: { h: number }): WinSize => ({ w: 380, h: Math.min(560, v.h - 140) })
/** The window's size the user can set: at least MIN_W × MIN_H, at most the app window (the orb under it included). */
export function clampWindowSize(s: WinSize, v: { w: number; h: number }): WinSize {
  return { w: clamp(s.w, MIN_W, v.w - 2 * EDGE), h: clamp(s.h, MIN_H, v.h - GAP - ORB - 2 * EDGE) }
}
function loadSize(): WinSize | null {
  try {
    const v = JSON.parse(readKept(SIZE_KEY) ?? '') as Partial<WinSize>
    if (typeof v.w === 'number' && typeof v.h === 'number') return { w: v.w, h: v.h }
  } catch {
    /* none kept */
  }
  return null
}

/** Which edge a resize grip moves. The window sits above the orb, anchored bottom-right, so it grows up and left. */
type Grip = 'top' | 'left' | 'corner'
const grip = (g: Grip, dim: 'w' | 'h') => g === 'corner' || (dim === 'w' ? g === 'left' : g === 'top')

/** Keeps something of `size` inside the window `view`, at least EDGE px from each side. */
export function clampDock(p: DockPos, size: { w: number; h: number }, view: { w: number; h: number }): DockPos {
  return { right: clamp(p.right, EDGE, view.w - size.w - EDGE), bottom: clamp(p.bottom, EDGE, view.h - size.h - EDGE) }
}

function loadPos(): DockPos {
  try {
    const v = JSON.parse(readKept(KEY) ?? '') as Partial<DockPos>
    if (typeof v.right === 'number' && typeof v.bottom === 'number') return { right: v.right, bottom: v.bottom }
  } catch {
    /* none kept */
  }
  return { right: 20, bottom: 20 }
}

const view = () => ({ w: window.innerWidth || 1440, h: window.innerHeight || 900 })

/** What the mark on the orb shows: the light goes round while the agent works; the short sign says it finished by itself (not
 *  stopped by the user, not failed). */
export function signAfter(now: Sign, was: ChatState, is: ChatState, stopped: boolean): Sign {
  if (is === 'working') return 'working'
  if (was === 'working') return is === 'ready' && !stopped ? 'done' : 'rest'
  return now === 'done' ? 'done' : 'rest'
}
function useSign(): Sign {
  const is = useStudio((s) => s.chat.status.state)
  const [sign, setSign] = useState<Sign>(is === 'working' ? 'working' : 'rest')
  const was = useRef(is)
  useEffect(() => {
    const before = was.current
    was.current = is
    setSign((now) => signAfter(now, before, is, useStudio.getState().chatStopped))
  }, [is])
  return sign
}

export function AgentDock() {
  const m = useT()
  const open = useStudio((s) => s.agentOpen)
  const working = useStudio((s) => s.chat.status.state === 'working')
  const sign = useSign()
  const unread = useStudio((s) => s.chatUnread && !s.agentOpen)
  // Where the orb was put. While open, the dock moves only as far as it must to keep the window on screen, and goes
  // back when it closes.
  const [pos, setPos] = useState<DockPos>(loadPos)
  const [, setView] = useState(view)
  // The window's size: the one the user set (kept), else the first size; always fitting the app window.
  const [setSize, setSetSize] = useState<WinSize | null>(loadSize)
  const winSize = clampWindowSize(setSize ?? defaultSize(view()), view())
  const size = () => (open ? { w: winSize.w, h: winSize.h + GAP + ORB } : ORB_SIZE)
  const resize = useRef<{ grip: Grip; x: number; y: number; from: WinSize; to?: WinSize } | null>(null)
  const shown = clampDock(pos, size(), view())
  // Where the orb is, for the panels it floats over (workspace/orbRoom.ts: nothing ends under it).
  useLayoutEffect(() => useOrb.setState({ at: { right: shown.right, bottom: shown.bottom } }), [shown.right, shown.bottom])
  // A layout effect too: when a project opens, another dock takes this one's place, and its place must be the last word.
  useLayoutEffect(() => () => useOrb.setState({ at: null }), [])
  const drag = useRef<{ x: number; y: number; from: DockPos; to?: DockPos; moved: boolean } | null>(null)
  // Smooth moves: while held, the dock glides toward the pointer by transform only (no re-render of the chat, no
  // re-layout); its place (right/bottom) changes once, on the drop, and the glide settles from there.
  const dockEl = useRef<HTMLDivElement>(null)
  const glide = useRef<{ base: DockPos; cur: DockPos; target: DockPos; last: number; raf: number } | null>(null)
  // The click that ends a drag of the orb must not also open or close the window.
  const dragged = useRef(false)
  const win = useRef<HTMLElement>(null)
  const orb = useRef<HTMLButtonElement>(null)
  // The window shows the conversation, or in its place the list of conversations or the agent's settings.
  const [pane, setPane] = useState<'chat' | 'list' | 'options'>('chat')
  const optionsButton = useRef<HTMLButtonElement>(null)
  // From inside the chat, which goes: the focus moves to the button that brings it back.
  const openOptions = () => {
    setPane('options')
    optionsButton.current?.focus({ preventScroll: true })
  }

  // Which tab the window opens on, read before it opens, so the other one never flashes first.
  useEffect(() => void useStudio.getState().loadAgentSettings().catch(() => undefined), [])

  // Ctrl+J from anywhere.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && !e.shiftKey && !e.altKey && e.key.toLowerCase() === 'j') {
        e.preventDefault()
        if (!dialogOpen()) useStudio.getState().toggleAgent()
      }
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [])

  // Opened: focus goes into the window (its message box when there is one).
  useEffect(() => {
    if (open) (win.current?.querySelector<HTMLElement>('textarea') ?? win.current)?.focus({ preventScroll: true })
  }, [open])

  // Back inside the window when it shrinks.
  useEffect(() => {
    const onResize = () => setView(view())
    window.addEventListener('resize', onResize)
    return () => window.removeEventListener('resize', onResize)
  }, [])

  const applyGlide = () => {
    const g = glide.current
    const el = dockEl.current
    if (!g || !el) return
    const x = Math.round((g.base.right - g.cur.right) * 10) / 10
    const y = Math.round((g.base.bottom - g.cur.bottom) * 10) / 10
    el.style.transform = x === 0 && y === 0 ? '' : `translate3d(${x}px, ${y}px, 0px)`
  }
  const tick = (now: number) => {
    const g = glide.current
    if (!g) return
    const dt = Math.min(64, Math.max(0, now - g.last))
    g.last = now
    // Exponential ease toward the target: about 90% of the way in 110 ms, whatever the frame rate.
    const k = 1 - Math.exp(-dt / 48)
    g.cur = { right: g.cur.right + (g.target.right - g.cur.right) * k, bottom: g.cur.bottom + (g.target.bottom - g.cur.bottom) * k }
    const near = Math.abs(g.target.right - g.cur.right) < 0.5 && Math.abs(g.target.bottom - g.cur.bottom) < 0.5
    if (near) g.cur = g.target
    applyGlide()
    if (near && !drag.current) {
      glide.current = null
      return
    }
    g.raf = requestAnimationFrame(tick)
  }
  const glideTo = (target: DockPos) => {
    const g = glide.current
    if (g) {
      g.target = target
      return
    }
    glide.current = { base: shown, cur: shown, target, last: performance.now(), raf: requestAnimationFrame(tick) }
  }
  // Once the drop's place is laid out, the glide carries on from it (no jump).
  useLayoutEffect(() => {
    const g = glide.current
    if (!g) return
    g.base = shown
    applyGlide()
  }, [shown.right, shown.bottom])
  useEffect(() => () => {
    if (glide.current) cancelAnimationFrame(glide.current.raf)
  }, [])

  const startDrag = (e: ReactPointerEvent) => {
    if (e.button !== 0) return
    drag.current = { x: e.clientX, y: e.clientY, from: shown, moved: false }
    ;(e.currentTarget as HTMLElement).setPointerCapture?.(e.pointerId)
  }
  const onDrag = (e: ReactPointerEvent) => {
    const d = drag.current
    if (!d) return
    const dx = e.clientX - d.x
    const dy = e.clientY - d.y
    if (!d.moved && Math.hypot(dx, dy) < 4) return
    d.moved = true
    const next = clampDock({ right: d.from.right - dx, bottom: d.from.bottom - dy }, size(), view())
    d.to = next
    dockEl.current?.classList.add('dragging')
    glideTo(next)
  }
  const endDrag = () => {
    const d = drag.current
    drag.current = null
    dockEl.current?.classList.remove('dragging')
    if (d?.moved && d.to) {
      setPos(d.to)
      // Nothing gliding (no frame yet): the place is the drop, nothing to settle.
      if (glide.current) glide.current.target = d.to
      try {
        writeKept(KEY, JSON.stringify(d.to))
      } catch {
        /* not kept */
      }
    }
    return d?.moved ?? false
  }

  // Resizing by a grip: dragging up or left makes it bigger. Kept on the drop.
  const startResize = (grip: Grip) => (e: ReactPointerEvent) => {
    if (e.button !== 0) return
    e.stopPropagation()
    resize.current = { grip, x: e.clientX, y: e.clientY, from: winSize }
    ;(e.currentTarget as HTMLElement).setPointerCapture?.(e.pointerId)
  }
  const onResize = (e: ReactPointerEvent) => {
    const r = resize.current
    if (!r) return
    const dw = grip(r.grip, 'w') ? r.x - e.clientX : 0
    const dh = grip(r.grip, 'h') ? r.y - e.clientY : 0
    r.to = clampWindowSize({ w: r.from.w + dw, h: r.from.h + dh }, view())
    setSetSize(r.to)
  }
  const endResize = () => {
    const r = resize.current
    resize.current = null
    if (r?.to) writeKept(SIZE_KEY, JSON.stringify(r.to))
  }
  const resetSize = () => {
    setSetSize(null)
    forgetKept(SIZE_KEY)
  }
  const grips = (['top', 'left', 'corner'] as const).map((g) => (
    <div
      key={g}
      aria-hidden="true"
      className={`agent-resize is-${g}`}
      title={g === 'corner' ? m.agentDock.resize : undefined}
      onPointerDown={startResize(g)}
      onPointerMove={onResize}
      onPointerUp={endResize}
      onPointerCancel={endResize}
      onDoubleClick={g === 'corner' ? resetSize : undefined}
    />
  ))

  const close = () => useStudio.getState().setAgentOpen(false)
  return (
    // The browser's own drag (of the logo picture) would take the pointer away mid-drag, so it never starts.
    <div ref={dockEl} className="agent-dock" style={{ right: shown.right, bottom: shown.bottom }} onDragStart={(e) => e.preventDefault()}>
      <Leave>
        {open && (
          <section
            ref={win}
            role="dialog"
            aria-label={m.agentDock.title}
            className="agent-window"
            data-short={winSize.h < 440 || undefined}
            style={{ width: winSize.w, height: winSize.h }}
            tabIndex={-1}
            onKeyDown={(e) => {
              if (e.key === 'Escape') {
                e.stopPropagation()
                // From the list and the settings, Escape goes back to the conversation (wherever the focus is); from there it closes.
                if (pane !== 'chat') setPane('chat')
                else {
                  close()
                  orb.current?.focus({ preventScroll: true })
                }
              }
            }}
          >
            <header className="agent-window-head" onPointerDown={startDrag} onPointerMove={onDrag} onPointerUp={endDrag} onPointerCancel={endDrag}>
              <AppMark />
              <span>{pane === 'list' ? m.conversations.list : pane === 'options' ? m.agentWindow.options : m.agentDock.title}</span>
              <button
                type="button"
                className="icon"
                aria-label={pane === 'list' ? m.conversations.back : m.conversations.list}
                title={pane === 'list' ? m.conversations.back : m.conversations.list}
                aria-pressed={pane === 'list'}
                onClick={() => setPane(pane === 'list' ? 'chat' : 'list')}
                onPointerDown={(e) => e.stopPropagation()}
              >
                <svg viewBox="0 0 24 24" aria-hidden="true">
                  <path d="M8 7h11M8 12h11M8 17h11M4.5 7h.01M4.5 12h.01M4.5 17h.01" />
                </svg>
              </button>
              <button
                type="button"
                className="icon"
                aria-label={m.conversations.new}
                title={m.conversations.new}
                onClick={() => void newConversation().then((ok) => ok && setPane('chat'))}
                onPointerDown={(e) => e.stopPropagation()}
              >
                <svg viewBox="0 0 24 24" aria-hidden="true">
                  <path d="M12 5v14M5 12h14" />
                </svg>
              </button>
              <button
                ref={optionsButton}
                type="button"
                className="icon"
                aria-label={pane === 'options' ? m.conversations.back : m.agentWindow.options}
                title={pane === 'options' ? m.conversations.back : m.agentWindow.options}
                aria-pressed={pane === 'options'}
                onClick={() => setPane(pane === 'options' ? 'chat' : 'options')}
                onPointerDown={(e) => e.stopPropagation()}
              >
                {/* Two sliders, each set where it is: the same strokes as its neighbours. */}
                <svg viewBox="0 0 24 24" aria-hidden="true">
                  <path d="M5 8.5h7M17 8.5h2M5 15.5h2M12 15.5h7" />
                  <circle cx="14.5" cy="8.5" r="2.5" />
                  <circle cx="9.5" cy="15.5" r="2.5" />
                </svg>
              </button>
              <button type="button" className="icon" aria-label={m.agentDock.close} title={m.agentDock.close} onClick={close} onPointerDown={(e) => e.stopPropagation()}>
                <svg viewBox="0 0 24 24" aria-hidden="true">
                  <path d="M6 6l12 12M18 6L6 18" />
                </svg>
              </button>
            </header>
            {/* Conversations, the settings and the chat swap in place: the one shown fades in (DESIGN.md §9). */}
            <div key={pane} className="agent-window-body swap-in">
              {pane === 'list' ? <ConversationList onDone={() => setPane('chat')} /> : pane === 'options' ? <AgentOptions /> : <ChatPanel onOptions={openOptions} />}
            </div>
            {grips}
          </section>
        )}
      </Leave>
      <button
        type="button"
        ref={orb}
        className={`agent-orb${working ? ' working' : ''}`}
        aria-label={m.agentDock.orb}
        aria-expanded={open}
        title={`${m.agentDock.orb} (Ctrl+J)`}
        data-unread={unread ? 'true' : undefined}
        onPointerDown={startDrag}
        onPointerMove={onDrag}
        onPointerUp={() => {
          dragged.current = endDrag()
        }}
        onPointerCancel={() => {
          // No click follows a cancelled drag, so nothing is left to swallow.
          endDrag()
          dragged.current = false
        }}
        onClick={() => {
          if (dragged.current) {
            dragged.current = false
            return
          }
          useStudio.getState().toggleAgent()
        }}
      >
        <LiveMark sign={sign} />
      </button>
    </div>
  )
}

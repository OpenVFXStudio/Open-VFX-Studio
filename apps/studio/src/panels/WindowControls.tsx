// The window's minimize, maximize / restore and close buttons, drawn by the studio at the right end of the title bar
// (DESIGN.md §4): on Windows and Linux the system's own vanish over the see-through window. macOS keeps its traffic
// lights and a browser has no window, so there this draws nothing.
import { useEffect, useState } from 'react'
import { windowButtons } from '../desktop'
import { useT } from '../i18n'

export function WindowControls() {
  const m = useT()
  const w = windowButtons()
  const [maximized, setMaximized] = useState(() => w?.isMaximized() ?? false)
  useEffect(() => w?.onMaximized(setMaximized), [w])
  if (!w) return null
  const middle = maximized ? m.windowButtons.restore : m.windowButtons.maximize
  return (
    <div className="window-buttons">
      <button type="button" className="window-button" aria-label={m.windowButtons.minimize} title={m.windowButtons.minimize} onClick={w.minimize}>
        <svg viewBox="0 0 10 10" aria-hidden="true">
          <path d="M1 5.5h8" />
        </svg>
      </button>
      <button type="button" className="window-button" aria-label={middle} title={middle} onClick={w.toggleMaximize}>
        {maximized ? (
          <svg viewBox="0 0 10 10" aria-hidden="true">
            <rect x="1" y="3" width="6" height="6" rx="1.4" />
            <path d="M3 3V2.4A1.4 1.4 0 0 1 4.4 1H7.6A1.4 1.4 0 0 1 9 2.4V5.6A1.4 1.4 0 0 1 7.6 7H7" />
          </svg>
        ) : (
          <svg viewBox="0 0 10 10" aria-hidden="true">
            <rect x="1.2" y="1.2" width="7.6" height="7.6" rx="1.8" />
          </svg>
        )}
      </button>
      <button type="button" className="window-button close" aria-label={m.windowButtons.close} title={m.windowButtons.close} onClick={w.close}>
        <svg viewBox="0 0 10 10" aria-hidden="true">
          <path d="M1.5 1.5l7 7M8.5 1.5l-7 7" />
        </svg>
      </button>
    </div>
  )
}

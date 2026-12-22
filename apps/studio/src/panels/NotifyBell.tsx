// The bell in the Jobs panel's header: mutes notifications for a time, shows that they are muted and until when, and
// turns them on again with one press. All the rest is in Settings › Notifications.
import { useState } from 'react'
import { notifyBridge } from '../desktop'
import { useT } from '../i18n'
import { formats } from '../i18n/format'
import { mutedLine, useNotify } from '../notify'
import { useStudio } from '../store'
import { ContextMenu, menuAtAnchor, type MenuAt } from '../ui/ContextMenu'
import { Leave } from '../ui/Leave'
import '../styles/alerts.css'

export function NotifyBell() {
  const t = useT()
  const m = t.notify
  const lang = useStudio((s) => s.lang)
  const s = useNotify()
  const [menu, setMenu] = useState<MenuAt | null>(null)
  if (!s || !s.settings.on) return null
  const line = s.muted ? mutedLine(s, t, lang) : ''
  const label = s.muted ? formats().sentences([line, m.turnOn]) : m.bell
  return (
    <>
      {s.muted && <span className="notify-muted">{line}</span>}
      <button
        type="button"
        className="icon"
        aria-label={label}
        title={label}
        aria-pressed={s.muted}
        aria-haspopup={s.muted ? undefined : 'menu'}
        onClick={(e) => (s.muted ? notifyBridge()?.mute('off') : setMenu(menuAtAnchor(e.currentTarget)))}
      >
        <svg viewBox="0 0 24 24" aria-hidden="true">
          <path d={`M6 16V11a6 6 0 0 1 12 0v5l1.5 2h-15zM10 20.5h4${s.muted ? 'M4 4l16 16' : ''}`} />
        </svg>
      </button>
      <Leave>
        {menu && (
          <ContextMenu
            at={menu}
            label={m.bell}
            items={(['hour', 'morning', 'always'] as const).map((k) => ({ id: k, label: m.muteFor[k], run: () => notifyBridge()?.mute(k) }))}
            onClose={() => setMenu(null)}
          />
        )}
      </Leave>
    </>
  )
}

// Help > Keyboard shortcuts: every command that has a key, by group, with a search (timeline/commands.ts has the list).
import { useRef, useState } from 'react'
import { useT } from '../i18n'
import { shortcutList } from '../timeline/commands'
import { Backdrop } from '../ui/Backdrop'
import { useFocusBack } from '../ui/Leave'

export function ShortcutsDialog({ onClose }: { onClose: () => void }) {
  const m = useT()
  const ref = useRef<HTMLDivElement>(null)
  const [text, setText] = useState('')
  useFocusBack(ref)
  // By what it does or by its key: "undo", "ctrl z", "ctrl+z".
  const words = text.normalize('NFC').toLowerCase().split(/[\s+]+/).filter(Boolean)
  const groups = shortcutList(m)
    .map((g) => ({ ...g, rows: g.rows.filter((r) => words.every((w) => `${r.title} ${r.keys}`.normalize('NFC').toLowerCase().includes(w))) }))
    .filter((g) => g.rows.length > 0)
  return (
    <Backdrop onClose={onClose}>
      <div ref={ref} role="dialog" aria-modal="true" aria-label={m.shortcuts.title} tabIndex={-1} className="dialog shortcuts" onClick={(e) => e.stopPropagation()} onKeyDown={(e) => e.key === 'Escape' && onClose()}>
        <div className="shortcuts-head">
          <h2>{m.shortcuts.title}</h2>
          <input type="search" aria-label={m.shortcuts.search} placeholder={m.shortcuts.search} value={text} onChange={(e) => setText(e.target.value)} />
        </div>
        {/* Taller than a small window: the rows scroll, Close stays (DESIGN.md §4). */}
        <div className="dialog-body scroll-area">
          {groups.map(({ group, rows }) => (
            <section key={group} aria-label={m.shortcuts.groups[group]}>
              <h3>{m.shortcuts.groups[group]}</h3>
              <dl>
                {rows.map((r) => (
                  <div key={r.id}>
                    <dt>{r.title}</dt>
                    <dd>
                      <kbd>{r.keys}</kbd>
                    </dd>
                  </div>
                ))}
              </dl>
            </section>
          ))}
          {groups.length === 0 && <p className="muted">{m.shortcuts.noneFound}</p>}
        </div>
        <div className="confirm-actions">
          <button type="button" onClick={onClose}>
            {m.shortcuts.close}
          </button>
        </div>
      </div>
    </Backdrop>
  )
}

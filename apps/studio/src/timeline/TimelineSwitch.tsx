// The timelines of the project, at the left end of the timeline's bar: only an icon with one, the open one's name with
// several. Its menu opens another, and makes, copies, renames and deletes them.
import { useRef, useState } from 'react'
import { useT } from '../i18n'
import { agentBusy, useStudio } from '../store'
import { ContextMenu, menuAtAnchor, type MenuAt, type MenuItem } from '../ui/ContextMenu'
import { Leave } from '../ui/Leave'
import { shortcutOf } from './commands'
import { SHAPES, shapeOf } from '../workspace/projectSize'
import { deleteTimeline, duplicateAs, duplicateTimeline, newTimeline, openTimeline, renameTimeline, timelineName, timelinesOf } from './timelines'

const ICON = 'M4 6h10M4 12h16M8 18h9'

export function TimelineSwitch() {
  const m = useT()
  const w = m.timelines
  const project = useStudio((s) => s.project)
  const sequences = useStudio((s) => s.sequences)
  const current = useStudio((s) => s.currentSequence)
  const held = useStudio(agentBusy)
  const [menu, setMenu] = useState<MenuAt | null>(null)
  const [renaming, setRenaming] = useState(false)
  const button = useRef<HTMLButtonElement>(null)

  const all = timelinesOf({ project, sequences })
  const open = all.find((q) => q.id === current)
  if (!open) return null
  const name = timelineName(open, m)
  const several = all.length > 1

  // The open one, so the project has its size.
  const shape = project && shapeOf(project)
  const others = SHAPES.filter((s) => s !== shape && s.id !== '21:9')

  const items: MenuItem[] = [
    ...(several ? all.map((q): MenuItem => ({ id: q.id, label: timelineName(q, m), checked: q === open, run: () => openTimeline(q.id) })) : []),
    { id: 'new', label: w.add, disabled: held, separatorBefore: several, run: () => void newTimeline() },
    { id: 'duplicate', label: m.commands.duplicate, disabled: held, run: () => void duplicateTimeline(open) },
    { id: 'rename', label: m.timeline.rename, disabled: held, run: () => setRenaming(true) },
    ...others.map((s, i): MenuItem => ({ id: s.id, label: m.projectSettings.shapes[s.id], shortcut: s.id, disabled: held, ...(i === 0 ? { heading: w.duplicateAs } : {}), run: () => void duplicateAs(open, s) })),
    ...(several ? [{ id: 'delete', label: m.commands.delete, disabled: held, danger: true, separatorBefore: true, run: () => void deleteTimeline(open) } satisfies MenuItem] : []),
  ]
  const keys = several ? shortcutOf('nextTimeline') : undefined
  const called = several ? w.open(name) : w.title

  return (
    <div className="tl-tools tl-switch">
      {renaming ? (
        <NameField
          key={open.id}
          name={name}
          label={w.nameField}
          onDone={(to) => {
            setRenaming(false)
            if (to !== null) void renameTimeline(open, to)
          }}
          back={() => requestAnimationFrame(() => button.current?.focus({ preventScroll: true }))}
        />
      ) : (
        <button
          ref={button}
          type="button"
          className={several ? 'tl-tool tl-open' : 'tl-tool'}
          data-testid="timeline-switch"
          aria-haspopup="menu"
          aria-expanded={menu !== null}
          aria-label={called}
          title={keys ? `${called} (${keys})` : called}
          onClick={(e) => setMenu(menuAtAnchor(e.currentTarget))}
        >
          <svg viewBox="0 0 24 24" aria-hidden="true">
            <path d={ICON} />
          </svg>
          {several && <span className="tl-open-name">{name}</span>}
        </button>
      )}
      <Leave>{menu && <ContextMenu at={menu} label={w.title} items={items} onClose={() => setMenu(null)} />}</Leave>
    </div>
  )
}

/** Enter or leaving it keeps the name, Escape gives it up. */
function NameField({ name, label, onDone, back }: { name: string; label: string; onDone(to: string | null): void; back(): void }) {
  const done = useRef(false)
  const finish = (to: string | null) => {
    if (done.current) return
    done.current = true
    onDone(to)
  }
  return (
    <input
      ref={(el) => {
        if (!el || el.dataset.ready) return
        el.dataset.ready = '1'
        el.focus({ preventScroll: true })
        el.select()
      }}
      className="track-name-field tl-name-field"
      aria-label={label}
      defaultValue={name}
      maxLength={60}
      onKeyDown={(e) => {
        e.stopPropagation()
        if (e.key === 'Enter' && !e.nativeEvent.isComposing) (finish(e.currentTarget.value), back())
        else if (e.key === 'Escape') (finish(null), back())
      }}
      onBlur={(e) => finish(e.currentTarget.value)}
    />
  )
}

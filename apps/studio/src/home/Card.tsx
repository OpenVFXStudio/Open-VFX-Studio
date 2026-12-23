// A project in the row at the foot of the home screen, or among all of them: its picture in its true shape, its name and
// when it was last open. A click opens it; a right click, or the menu key, has what else can be done with it.
import { useState, type CSSProperties, type MouseEvent } from 'react'
import { perform } from '../actions'
import { canReveal, reveal } from '../desktop'
import { useT, type Messages } from '../i18n'
import { useStudio } from '../store'
import { isMenuKey, menuAtElement, type MenuAt, type MenuItem } from '../ui/ContextMenu'
import { canFind, findRecent, isGone, removeRecent, shapeOf, whenOpened, type Recent } from './recent'
import { cardShape } from './shelf'

export function ProjectCard({ of, current, lazy, onMenu, onPoint }: { of: Recent; current?: boolean; lazy?: boolean; onMenu: (at: MenuAt, of: Recent) => void; onPoint?: (over: boolean, el: HTMLElement) => void }) {
  const m = useT()
  const gone = isGone(of)
  const src = of.picture?.small ?? of.picture?.cover ?? null
  // A picture that cannot be read leaves the plain plate.
  const [broken, setBroken] = useState<string | null>(null)
  const menu = (e: MouseEvent<HTMLElement>) => {
    e.preventDefault()
    onMenu({ x: e.clientX, y: e.clientY, back: e.currentTarget }, of)
  }
  return (
    <li>
      <button
        type="button"
        className={gone ? 'home-card is-gone' : 'home-card'}
        style={{ '--shape': cardShape(shapeOf(of)) } as CSSProperties}
        data-dir={of.dir}
        aria-current={current || undefined}
        title={of.dir}
        onClick={(e) => (gone ? onMenu(menuAtElement(e.currentTarget), of) : void perform('open', [of.dir]))}
        onContextMenu={menu}
        onKeyDown={(e) => {
          if (!isMenuKey(e)) return
          e.preventDefault()
          onMenu(menuAtElement(e.currentTarget), of)
        }}
        onPointerEnter={(e) => onPoint?.(true, e.currentTarget)}
        onPointerLeave={(e) => onPoint?.(false, e.currentTarget)}
        onFocus={(e) => e.currentTarget.matches(':focus-visible') && onPoint?.(true, e.currentTarget)}
      >
        <span className="home-shot">
          {src && src !== broken && <img src={src} alt="" draggable={false} loading={lazy ? 'lazy' : undefined} onError={() => setBroken(src)} />}
        </span>
        <span className="home-card-name">{of.name}</span>
        <span className="home-card-when">{gone ? m.welcome.missing : whenOpened(of.openedAt)}</span>
      </button>
    </li>
  )
}

/** What can be done with a project of the list. `changed`: the list is another one now. */
export function projectMenu(of: Recent, m: Messages, changed: () => void): MenuItem[] {
  const gone = isGone(of)
  return [
    ...(gone
      ? canFind()
        ? [{ id: 'find', label: m.home.find, run: () => void findRecent(of.dir).then((ok) => ok && changed()) }]
        : []
      : [
          { id: 'open', label: m.home.open, run: () => void perform('open', [of.dir]) },
          ...(canReveal() ? [{ id: 'folder', label: m.home.showInFolder, run: () => void reveal(of.dir).then((ok) => ok || changed()) }] : []),
          { id: 'copy', label: m.timelines.saveCopy.menu, run: () => useStudio.getState().setSaveCopyOf({ dir: of.dir, name: of.name }) },
        ]),
    { id: 'remove', label: m.home.remove, separatorBefore: !gone || canFind(), run: () => void removeRecent(of.dir).then(changed) },
  ]
}

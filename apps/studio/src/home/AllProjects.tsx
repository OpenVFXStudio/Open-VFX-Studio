// Every project of the list, over the home screen; from a dozen on they can be searched.
import { useEffect, useRef, useState } from 'react'
import { useT } from '../i18n'
import type { MenuAt } from '../ui/ContextMenu'
import { ProjectCard } from './Card'
import type { Recent } from './recent'

/** From so many projects on there is a search field. */
export const SEARCH_FROM = 12

const plain = (s: string) => s.normalize('NFKD').replace(/\p{M}/gu, '').toLocaleLowerCase()
/** The projects whose name, or folder, has all the words typed. */
export function matching(list: readonly Recent[], typed: string): Recent[] {
  const words = plain(typed).split(/\s+/).filter(Boolean)
  return list.filter((r) => words.every((w) => plain(`${r.name} ${r.dir}`).includes(w)))
}

/** The card the arrow key leads to: the nearest one that way. */
export function cardThatWay(cards: readonly HTMLElement[], from: HTMLElement | null, key: string): HTMLElement | null {
  const i = from ? cards.indexOf(from) : -1
  if (i < 0) return cards[0] ?? null
  if (key === 'ArrowRight') return cards[i + 1] ?? null
  if (key === 'ArrowLeft') return cards[i - 1] ?? null
  const a = cards[i]!.getBoundingClientRect()
  const way = key === 'ArrowDown' ? 1 : -1
  let best: HTMLElement | null = null
  let least = Infinity
  for (const c of cards) {
    const b = c.getBoundingClientRect()
    const down = (b.top - a.top) * way
    if (down < a.height / 2) continue
    const far = down * 4 + Math.abs(b.left + b.width / 2 - a.left - a.width / 2)
    if (far < least) {
      least = far
      best = c
    }
  }
  return best
}

export function AllProjects({ list, onMenu, onClose }: { list: readonly Recent[]; onMenu: (at: MenuAt, of: Recent) => void; onClose: () => void }) {
  const m = useT()
  const [typed, setTyped] = useState('')
  const ref = useRef<HTMLElement>(null)
  const search = list.length >= SEARCH_FROM
  useEffect(() => {
    ref.current?.querySelector<HTMLElement>(search ? 'input' : '.home-card')?.focus()
    // Once, when it opens.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])
  const found = matching(list, typed)
  return (
    <section
      ref={ref}
      className="home-all"
      aria-labelledby="home-all-title"
      onKeyDown={(e) => {
        if (e.key === 'Escape') {
          e.stopPropagation()
          return onClose()
        }
        const inField = e.target instanceof HTMLInputElement
        if (!/^Arrow(Up|Down|Left|Right)$/.test(e.key) || (inField && e.key !== 'ArrowDown')) return
        const cards = [...e.currentTarget.querySelectorAll<HTMLElement>('.home-card')]
        const to = cardThatWay(cards, inField ? null : (e.target as HTMLElement).closest<HTMLElement>('.home-card'), e.key)
        e.preventDefault()
        to?.focus()
      }}
    >
      <header>
        <h2 id="home-all-title">{m.home.all}</h2>
        {search && <input type="search" value={typed} placeholder={m.home.search} aria-label={m.home.search} onChange={(e) => setTyped(e.target.value)} />}
        <button type="button" onClick={onClose}>
          {m.home.close}
        </button>
      </header>
      <div className="home-all-list scroll-area">
        {found.length ? (
          <ul>
            {found.map((r) => (
              <ProjectCard key={r.dir} of={r} lazy onMenu={onMenu} />
            ))}
          </ul>
        ) : (
          <p role="status">{m.home.nothing}</p>
        )}
      </div>
    </section>
  )
}

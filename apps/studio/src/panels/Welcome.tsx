// Shown while no project is open: start a project, open one, or pick up a recent one.
import { useEffect, useState } from 'react'
import { api } from '../api'
import { perform, startAction } from '../actions'
import { t, useT } from '../i18n'
import { useStudio } from '../store'
import { openRecord, useCanRecord } from '../recording'
import { PathPrompt } from './PathPrompt'
import { Grow } from '../ui/Grow'
import { Skeleton } from '../ui/Skeleton'
import { EmptyState } from './EmptyState'
import loop from '../brand-loop.webm'
import still from '../brand-loop.png'

type Recent = {
  dir: string
  name: string
  openedAt: string
  exists: boolean
  /** From the project file; absent from older cores or for a folder that no longer holds a project. */
  fps?: number | null
  width?: number | null
  height?: number | null
}

/** How many recent projects the welcome screen lists before "Show all". */
const RECENT_SHOWN = 5

/** "Today", "Yesterday", "3 days ago", else the date. */
export function whenOpened(iso: string, now = new Date()): string {
  const when = new Date(iso)
  if (Number.isNaN(when.getTime())) return ''
  const day = (d: Date) => Math.floor(new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime() / 86_400_000)
  const days = day(now) - day(when)
  const m = t()
  if (days <= 0) return m.welcome.today
  if (days === 1) return m.welcome.yesterday
  if (days < 7) return m.welcome.daysAgo(days)
  return when.toLocaleDateString(useStudio.getState().lang, { year: 'numeric', month: 'short', day: 'numeric' })
}

export function Welcome() {
  const m = useT()
  const recordable = useCanRecord()
  const [recent, setRecent] = useState<Recent[] | null>(null)
  const [showAll, setShowAll] = useState(false)
  useEffect(() => {
    let live = true
    api
      .get<{ projects: Recent[] }>('/api/recent')
      .then((r) => {
        if (live) setRecent(r.projects ?? [])
      })
      .catch(() => {
        if (live) setRecent([])
      })
    return () => {
      live = false
    }
  }, [])

  const card = (r: Recent) => (
    <li key={r.dir}>
      <button type="button" disabled={!r.exists} title={r.dir} onClick={() => void perform('open', [r.dir])}>
        <span className="recent-name">{r.name}</span>
        <span className="recent-dir">{r.dir}</span>
        {r.exists && r.width && r.height && r.fps ? <span className="recent-format">{m.welcome.format(r.width, r.height, Math.round(r.fps * 1000) / 1000)}</span> : null}
        <span className="recent-when">{r.exists ? whenOpened(r.openedAt) : m.welcome.missing}</span>
      </button>
    </li>
  )

  return (
    <main data-testid="welcome" className="welcome">
      {/* The brand's light, drifting slowly behind everything (DESIGN.md §1: the welcome screen is where it shows). */}
      <div className="welcome-light" aria-hidden="true">
        <div className="welcome-aurora" />
      </div>
      <section className="welcome-start">
        <div className="welcome-hero" aria-hidden="true">
          <video src={loop} poster={still} autoPlay loop muted playsInline disablePictureInPicture />
          <img className="still" src={still} alt="" />
        </div>
        <h1>{m.app.name}</h1>
        <p>{m.welcome.tagline}</p>
        <div className="welcome-actions">
          <button type="button" className="primary" onClick={() => void startAction('new')}>
            {m.welcome.newProject}
          </button>
          <button type="button" onClick={() => void startAction('open')}>
            {m.welcome.openProject}
          </button>
          {/* Recording goes into a project: the dialog asks to make or open one first. */}
          {recordable ? (
            <button type="button" onClick={openRecord}>
              {m.menu.record}
            </button>
          ) : null}
        </div>
        <PathPrompt />
      </section>
      <section className="welcome-recent" aria-label={m.welcome.recentProjects}>
        <h2>{m.welcome.recent}</h2>
        {recent === null ? (
          <Skeleton kind="rows" count={3} className="welcome-recent-skel" label={m.loading.recent} />
        ) : recent.length === 0 ? (
          <div className="loaded">
            <EmptyState icon="folder" text={m.welcome.empty} />
          </div>
        ) : (
          // The list scrolls inside its column; Show all grows the rest open under the first five.
          <div className="welcome-recent-list scroll-area loaded">
            <ul>{recent.slice(0, RECENT_SHOWN).map(card)}</ul>
            <Grow open={showAll && recent.length > RECENT_SHOWN}>
              <ul>{recent.slice(RECENT_SHOWN).map(card)}</ul>
            </Grow>
          </div>
        )}
        {recent && recent.length > RECENT_SHOWN ? (
          <button type="button" className="welcome-more" aria-expanded={showAll} onClick={() => setShowAll((v) => !v)}>
            {showAll ? m.welcome.showFewer : m.welcome.showAll(recent.length)}
          </button>
        ) : null}
      </section>
    </main>
  )
}

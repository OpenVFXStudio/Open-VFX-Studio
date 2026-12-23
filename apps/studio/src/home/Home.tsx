// The home screen (no project open): the website's first screen with the person's own work in it. The wall is the green
// screen; the project they were in is keyed onto it, its name stands in front in large letters. At the foot their
// projects, and what a new one starts from. Before the first project the sea of our website stands there (first/). (Spec: 2026-12-23-home-screen.)
import { useCallback, useEffect, useLayoutEffect, useRef, useState, type PointerEvent } from 'react'
import { perform, startAction } from '../actions'
import { useT } from '../i18n'
import { formats } from '../i18n/format'
import { startProject, useFilesOver } from '../newProject'
import { useStudio } from '../store'
import { openRecord, useCanRecord } from '../recording'
import { PathPrompt } from '../panels/PathPrompt'
import { ContextMenu, type MenuAt } from '../ui/ContextMenu'
import { Leave } from '../ui/Leave'
import { motionOn } from '../ui/motion'
import { AllProjects, cardThatWay } from './AllProjects'
import { projectMenu, ProjectCard } from './Card'
import { DARK_WALL } from './darkWall'
import { enterEditor } from './enter'
import { canFind, findRecent, isGone, shapeOf, useRecent, whenOpened, type Recent } from './recent'
import { listen } from './pace'
import { cardsThatFit } from './shelf'
import { held, onBegin, stands } from './opening'
import type { Shown } from './first/open'
import type { Room } from './place'
import { SAMPLE } from './sample'
import { StillWall } from './Still'
import '../styles/home.css'

/** How long the pointer rests on a project before its picture goes on the wall. */
const REST = 200
const SHAPES = [
  { id: 'wide', width: 1920, height: 1080 },
  { id: 'tall', width: 1080, height: 1920 },
  { id: 'square', width: 1080, height: 1080 },
] as const

/** m:ss, or h:mm:ss. */
export function lengthOf(seconds: number): string {
  const s = Math.max(0, Math.round(seconds))
  const two = (n: number) => String(n).padStart(2, '0')
  return s < 3600 ? `${Math.floor(s / 60)}:${two(s % 60)}` : `${Math.floor(s / 3600)}:${two(Math.floor(s / 60) % 60)}:${two(s % 60)}`
}

/** Since the app was started: whether the opening was seen, and whether drawing was too slow here. */
let greeted = false
/** Since the app was started: whether they have seen the film fall round OPEN VFX STUDIO. */
let fallen = false
let gaveUp = false
/** Our own check of the drawing where no card helps (a headless browser). */
const weak = () => {
  try {
    return localStorage.getItem('ovs.devHome') !== null
  } catch {
    return false
  }
}
const canMove = () => !gaveUp && motionOn() && typeof WebGL2RenderingContext !== 'undefined'

type Point = { x: number; y: number }
const middleOf = (e: Element): Point => {
  const r = e.getBoundingClientRect()
  return { x: r.left + r.width / 2, y: r.top + r.height / 2 }
}

/** Words turn white over a picture and dark on the green: every block of the page, and of the title bar over it. */
const BLOCKS = '.project-bar .brand, .project-bar .menubar, .project-bar .window-buttons, .home [data-block]'
function dress(over: (p: Point) => boolean): void {
  for (const b of document.querySelectorAll(BLOCKS)) {
    const { x, y } = middleOf(b)
    b.toggleAttribute('data-over', over({ x: x / innerWidth, y: 1 - y / innerHeight }))
  }
}

export function Home() {
  const m = useT()
  const recordable = useCanRecord()
  const [list, reread] = useRecent()
  const [on, setOn] = useState<string | null>(null)
  /** The pointer is on New project: the green comes back. */
  const [fresh, setFresh] = useState(false)
  const [all, setAll] = useState(false)
  const [menu, setMenu] = useState<{ at: MenuAt; of: Recent } | null>(null)
  const files = useFilesOver()
  const page = useRef<HTMLElement>(null)
  const star = useRef<HTMLElement>(null)
  const shelf = useRef<HTMLUListElement>(null)
  const [room, setRoom] = useState<Room & { shelf: number; card: number }>({ width: 1280, height: 800, top: 38, foot: 560, shelf: 700, card: 85 })

  const first = list !== null && list.length === 0
  const wall = list?.find((r) => r.dir === on) ?? list?.[0] ?? null
  const green = fresh || files || !wall
  const picture = first ? SAMPLE.still : green ? null : (wall.picture?.cover ?? DARK_WALL)
  const name = list === null ? '' : first ? m.app.name.toUpperCase() : green ? m.home.next : wall!.name

  // ---- where everything stands
  const measure = useCallback(() => {
    const p = page.current?.getBoundingClientRect()
    const s = star.current?.getBoundingClientRect()
    if (!p || !p.width || !s) return
    const next = { width: p.width, height: p.height, top: 38, foot: s.top - p.top - 8, shelf: shelf.current?.parentElement?.clientWidth ?? 700, card: 6.54 * parseFloat(getComputedStyle(page.current!).fontSize) }
    setRoom((was) => (Object.keys(next).every((k) => Math.abs(was[k as keyof typeof next] - next[k as keyof typeof next]) < 0.5) ? was : next))
  }, [])
  useLayoutEffect(measure)
  useEffect(() => {
    window.addEventListener('resize', measure)
    return () => window.removeEventListener('resize', measure)
  }, [measure])

  // ---- in motion: the same wall drawn (stage/), loaded for this page only and given back with it
  const lang = useStudio((s) => s.lang)
  const [form, setForm] = useState<'still' | 'coming' | 'moving'>(() => (canMove() ? 'coming' : 'still'))
  /** The program's opening is on: the wall stands there, the name and the buttons come when the window is seen. */
  const [waits, setWaits] = useState<'yes' | 'comes' | undefined>(() => (held() ? 'yes' : undefined))
  const [hung, setHung] = useState(false)
  const host = useRef<HTMLDivElement>(null)
  const stage = useRef<Shown | null>(null)
  /** Where on the page the wall's picture was called from (none: from its place on the film). */
  const called = useRef<Point | null>(null)
  const id = green ? '' : wall!.dir
  const loop = green ? null : (wall!.picture?.loop ?? null)
  const loopFrom = wall?.picture?.loopFrom ?? 0
  const show = useCallback(() => {
    if (name) stage.current?.show({ id, name, cover: picture, loop, loopFrom }, called.current)
    called.current = null
  }, [id, name, picture, loop, loopFrom])
  const now = useRef({ show, room, list, wall, picture })
  now.current = { show, room, list, wall, picture }
  const ready = list !== null
  const dressed = useCallback(() => {
    if (stage.current) stage.current.dress()
    else dress(() => now.current.picture !== null)
  }, [])
  const hang = useCallback(() => {
    const s = stage.current
    const all = now.current.list
    if (!s || !all) return
    if (!all.length) return
    const pictures = ({ picture: p }: Recent) => (p ? [...new Set([p.small ?? p.cover, ...(p.moments ?? [])])] : [DARK_WALL])
    void s.reel(all.slice(0, 4).map((r) => ({ id: r.dir, aspect: shapeOf(r), pictures: pictures(r).filter((p): p is string => !!p) })))
    s.soon([...all.slice(1, 5).map((r) => ({ name: r.name, cover: r.picture?.cover ?? null })), { name: m.home.next, cover: null }])
  }, [m])
  const moves = form !== 'still'
  useLayoutEffect(() => {
    if (!moves || !ready) return
    let live = true
    const beat = listen()
    // (A card that was taken away may be back the next time.)
    const still = (why?: 'slow' | 'lost') => {
      if (why !== 'lost') gaveUp = true
      stage.current?.close()
      stage.current = null
      if (live) setForm('still')
    }
    const all = () => ({ room: now.current.room, beat: beat(), weak: weak(), onDress: dress, onReady: () => setForm('moving'), onGiveUp: still })
    // Before the first project: water with a whale, night, a black hole (first/). Then: the wall with their projects (stage/).
    const opened: Promise<Shown | null | undefined> = first
      ? import('./first/open').then(({ openFirst }) => {
          if (!live || !host.current) return undefined
          const s = openFirst(host.current, { ...all(), word: m.home.film, film: SAMPLE.film, held: held(), again: fallen })
          fallen = true
          return s
        })
      : import('./stage/stage').then(({ openStage }) => {
          if (!live || !host.current) return undefined
          return openStage(host.current, { ...all(), lang, greet: held() ? 'held' : greeted ? 'none' : 'fall', onPoint: setOn, onOpen: (dir) => void perform('open', [dir]) })
        })
    void opened
      .then((s) => {
        if (s === undefined) return
        if (!s) return still()
        stage.current = s
        greeted = true
        now.current.show()
        hang()
      })
      .catch(() => still())
    return () => {
      live = false
      beat()
      const s = stage.current
      stage.current = null
      const { project, dir } = useStudio.getState()
      if (!project) return s?.close()
      // Into the editor: only the picture of the project that opened goes along.
      const { wall: w } = now.current
      enterEditor(w?.dir === dir ? (s?.picture() ?? null) : null, new DOMRect(0, 0, innerWidth, innerHeight), s)
    }
  }, [moves, ready, first, lang, m, hang])
  useLayoutEffect(show, [show])
  useEffect(() => {
    if (waits === 'comes') {
      const id = window.setTimeout(() => setWaits(undefined), 500)
      return () => window.clearTimeout(id)
    }
    if (!waits) return
    onBegin(() => {
      stage.current?.begin()
      setWaits('comes')
    })
    return () => onBegin(null)
  }, [waits])
  // The first picture stands: the drawn wall, or the still one with its picture.
  const stood = ready && (form === 'moving' || (form === 'still' && (!picture || hung)))
  useEffect(() => {
    if (stood) stands('home')
  }, [stood])
  useLayoutEffect(() => stage.current?.place(room), [room])
  const film = list?.slice(0, 5).map((r) => `${r.dir} ${r.picture?.stamp ?? ''}`).join('|')
  useEffect(hang, [hang, film])
  useLayoutEffect(dressed)
  useEffect(() => () => dress(() => false), [])

  // ---- the pointer and the keys
  const wait = useRef(0)
  const point = useCallback((dir: string, over: boolean, el: HTMLElement) => {
    window.clearTimeout(wait.current)
    if (!over) return
    wait.current = window.setTimeout(() => {
      called.current = middleOf(el.querySelector('.home-shot') ?? el)
      setOn(dir)
    }, REST)
  }, [])
  const start = useRef(0)
  const newOver = {
    onPointerEnter: (e: PointerEvent<HTMLElement>) => {
      const el = e.currentTarget
      window.clearTimeout(start.current)
      start.current = window.setTimeout(() => {
        called.current = middleOf(el)
        setFresh(true)
      }, REST)
    },
    onPointerLeave: () => {
      window.clearTimeout(start.current)
      start.current = window.setTimeout(() => setFresh(false), 260)
    },
  }
  useEffect(
    () => () => {
      window.clearTimeout(wait.current)
      window.clearTimeout(start.current)
    },
    [],
  )
  const open = useCallback(() => {
    if (!wall) return
    if (!isGone(wall)) void perform('open', [wall.dir])
    else if (canFind()) void findRecent(wall.dir).then((ok) => ok && reread())
  }, [wall, reread])
  useEffect(() => {
    if (all || menu || first) return
    const key = (e: KeyboardEvent) => {
      if (e.defaultPrevented || e.ctrlKey || e.altKey || e.metaKey || e.isComposing) return
      const at = e.target as HTMLElement
      const card = at.closest?.<HTMLElement>('.home .home-card') ?? null
      if (at !== document.body && !card) return
      if (document.querySelector('[role=dialog], [role=alertdialog], [role=menu]')) return
      if (e.key === 'Enter' && !card) return open()
      if (!/^Arrow(Left|Right)$/.test(e.key)) return
      const cards = [...(shelf.current?.querySelectorAll<HTMLElement>('.home-card') ?? [])]
      const now = card ?? cards.find((c) => c.dataset.dir === wall?.dir) ?? null
      const to = cardThatWay(cards, now, e.key) ?? now
      e.preventDefault()
      to?.focus()
      if (to?.dataset.dir) setOn(to.dataset.dir)
    }
    window.addEventListener('keydown', key)
    return () => window.removeEventListener('keydown', key)
  }, [all, menu, first, open, wall])

  const shown = list ? cardsThatFit(list.map(shapeOf), room.shelf, room.card, 16, 104) : 0
  const onMenu = (at: MenuAt, of: Recent) => setMenu({ at, of })
  const begin = (
    <>
      <button type="button" className={first ? 'home-go' : 'home-btn'} data-block onClick={() => void startAction('new')} {...(first ? {} : newOver)}>
        {m.welcome.newProject}
      </button>
      <span className="home-shapes" role="group" aria-label={m.home.shapes} data-block {...(first ? {} : newOver)}>
        {SHAPES.map(({ id, width, height }) => (
          <button key={id} type="button" aria-label={m.home[id]} title={m.home[id]} onClick={() => void startProject({ width, height })}>
            <i className={id} aria-hidden="true" />
          </button>
        ))}
      </span>
      <button type="button" className="home-btn" data-block title={m.welcome.openProject} onClick={() => void startAction('open')}>
        {m.home.open}
      </button>
      {/* Recording goes into a project: the dialog asks to make or open one first. */}
      {recordable && (
        <button type="button" className="home-btn" data-block onClick={openRecord}>
          {m.welcome.record}
        </button>
      )}
    </>
  )
  const facts = !wall || green ? null : isGone(wall) ? [m.welcome.missing] : [whenOpened(wall.openedAt), ...(wall.picture?.seconds ? [lengthOf(wall.picture.seconds)] : []), ...(wall.width && wall.height ? [`${wall.width}×${wall.height}`] : []), ...(wall.fps ? [`${formats().num(wall.fps, 3)} fps`] : [])]

  return (
    <main ref={page} data-testid="welcome" className={first ? 'home is-first' : 'home'} data-waits={waits}>
      <div ref={host} className="home-host" aria-hidden="true" />
      {form === 'still' && <StillWall room={room} name={name} picture={picture} first={first} onHung={() => setHung(true)} />}
      <h1 className="home-said">{first || !wall ? m.app.name : wall.name}</h1>
      <section ref={star} className="home-star">
        {first ? (
          <>
            <p className="home-invite" data-block>
              {files ? m.home.dropHere : m.home.invite}
            </p>
            <div className="home-begin">{begin}</div>
          </>
        ) : green ? (
          <p className="home-facts" data-block>
            {list === null ? '' : files ? m.home.dropHere : m.home.nextLine}
          </p>
        ) : (
          <>
            {(!isGone(wall!) || canFind()) && (
              <button type="button" className="home-go" data-block onClick={open}>
                {!isGone(wall!) && (
                  <svg viewBox="0 0 16 16" aria-hidden="true">
                    <path d="M4.5 2.8v10.4L13 8z" />
                  </svg>
                )}
                {isGone(wall!) ? m.home.find : m.home.go}
              </button>
            )}
            <p className="home-facts" data-block>
              {facts!.map((f, i) => (
                <span key={i}>{f}</span>
              ))}
            </p>
          </>
        )}
        <PathPrompt />
      </section>
      {!first && (
        <div className="home-foot">
          <section className="home-shelf" aria-label={m.welcome.recentProjects} aria-busy={list === null || undefined}>
            {list === null ? (
              <p role="status" className="home-said">
                {m.loading.recent}
              </p>
            ) : (
              <>
                <ul ref={shelf} data-block>
                  {list.slice(0, shown).map((r) => (
                    <ProjectCard key={r.dir} of={r} current={!green && r === wall} onMenu={onMenu} onPoint={(over, el) => point(r.dir, over, el)} />
                  ))}
                </ul>
                {shown < list.length && (
                  <button type="button" className="home-btn home-more" data-block aria-haspopup="true" onClick={() => setAll(true)}>
                    {m.welcome.showAll}
                    <small>{formats().num(list.length)}</small>
                  </button>
                )}
              </>
            )}
          </section>
          <section className="home-begin">{begin}</section>
        </div>
      )}
      {all && list && (
        <AllProjects
          list={list}
          onMenu={onMenu}
          onClose={() => {
            setAll(false)
            page.current?.querySelector<HTMLElement>('.home-more')?.focus()
          }}
        />
      )}
      <Leave>{menu && <ContextMenu at={menu.at} label={menu.of.name} items={projectMenu(menu.of, m, reread)} onClose={() => setMenu(null)} />}</Leave>
    </main>
  )
}

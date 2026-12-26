// The preview's effect frame (stage 3): a clip with page effects plays through the effect host the core serves
// (`/media/effect-host`, on its set of pages' own site: `hostOrigin`), in a sandboxed iframe without allow-same-origin,
// which runs the clip's chain over its picture and draws the result, graded (grade.frag), on a W×H canvas. The frame
// is placed as the render places the effect's output: the whole frame, flipped, cropped (crops converted to the frame's
// share with `effectCrop`) and moved with the clip's values. The clip's own element stays (hidden) for its sound, a
// linked copy's sync and its clock.
// Plan: Open-VFX-Studio-dev plans/2026-12-18-effect-pages ("Calls made in this plan": Preview sources, Preview sound and
// clock, Preview grading, Context budget, Errors; Task 13). Messages: @ovs/scene effect-protocol.ts.
//
// Where the host reads the picture (`effectSource`): a project file it plays itself as a crossOrigin <video> (the
// clip's proxy, its masked or reversed proxy), steered by the player model's clock (`mediaStep`, `effectTiming`, and a
// linked copy's `followLinked`); or bitmaps of the studio's own element (an image, a video with no such file yet), one
// per new picture.
//
// One frame is in flight while paused or posting pictures: the next goes once the host has drawn (or after
// `STALE_MS`), the latest wanted. A playing video's values go every frame without waiting: the host draws each new
// video frame with the latest. Only the iframe's own window is listened to.
//
// Each set of effect pages runs on a site of its own (`http://fx<hash>.localhost:<port>`, the core serves its /media/
// there): Chromium puts sandboxed frames of one site in one renderer process, apart from the studio's and from other
// sites', so the hosts of one set and their pages share a process, and a page that never yields freezes only the hosts
// of its own set (checked in Electron 45: one renderer per site; a looping page left the others' timers running). A
// host that leaves a message it must answer unanswered for HOST_HANG_MS (counted only while the window is shown) is
// taken for frozen: the hosts running its set go down (badge) until that set changes; every other host runs on. A set
// that froze comes back on a new site, never into the frozen process (Chrome lets go of it only once its frames are
// gone, and would put a new frame of that site in it meanwhile).
import { Fragment, useCallback, useEffect, useLayoutEffect, useRef, useState, useSyncExternalStore, type CSSProperties, type ReactNode } from 'react'
import { createPortal } from 'react-dom'
import { isPageEffect, type Item, type PageEffect } from '@ovs/project'
import { cutPage, trackCuts } from '@ovs/project/cuts'
import type { HostFrame, HostInit, HostToStudio } from '@ovs/scene/effect-protocol'
import { useT } from '../i18n'
import { formats } from '../i18n/format'
import { effectWords } from '../cardWords'
import { CARDS_RETRY_MS, resetEffectCatalog, useEffectCatalog, type EffectCard, type ProjectCards } from '../effectCatalog'
import { useStudio } from '../store'
import { useSizeQuery } from '../timeline/frame'
import gradeFrag from './grade.frag?raw'
import { gradeKey, gradeUniforms } from './GradedMedia'
import { cutOut } from '../cut/keyer'
import { useShapeMask } from './shapes'
import { useGraded, useLiveValues } from '../colour/live'
import { useLut } from '../colour/lut'
import type { LutPixels } from '@ovs/scene/grade-gl'
import { effectCrop, effectTiming, followLinked, framesPast, MAX_EFFECT_HOSTS, mediaStep, placeStyle, shownClocks, shownPicture, shownTime, type Picture, type PlayerLayer } from './player'

export { MAX_EFFECT_HOSTS }

/** A clip layer that can carry page effects. */
export type EffectLayer = Extract<PlayerLayer, { type: 'video' | 'image' }>

/**
 * The WebGL contexts the preview's effects may hold at once: each host holds one, and each free-form page may hold one
 * more. Chrome keeps about 16 live contexts per renderer process (one past that makes the oldest one lost); the hosts of
 * one set of pages share a process, so this budget keeps every set under that whatever is mounted, and keeps the GPU
 * memory of all the preview's effects bounded.
 */
export const MAX_EFFECT_CONTEXTS = 12
/** How long a frame posted to the host may go unanswered before the next is posted anyway (a page that holds, a host
 *  that has nothing to draw yet): the host keeps the latest itself. */
const STALE_MS = 1500
/**
 * How long a host may leave a message it must answer unanswered before the studio lets it go: past the pages' hold
 * timeout and its grace (35 s), after which a working host has said which page failed. A host that says nothing that
 * long is frozen: an effect page that never yields freezes its renderer process, which its set of pages has to itself
 * (`hostOrigin`), so no host of that set can answer. The studio and the other sets run in other processes and go on.
 * Counted only while the window is shown (a hidden window's frames stop).
 */
export const HOST_HANG_MS = 45_000
/** A host that failed as a whole (no WebGL, its context lost twice, its video) and drew nothing for this long is
 *  mounted afresh, once (a fresh document gets a fresh context). */
export const HOST_RETRY_MS = 3000
/** A host that replaces one that drew (what the clip's effects run changed) and has not drawn this long says
 *  "Loading effect…" over the picture held meanwhile (DESIGN.md, effect badges): a quick swap shows nothing, a slow
 *  page does not leave a frozen picture with no sign. */
export const HELD_LOADING_MS = 400

// ---- what all frames share: restarts, blame, page forms ------------------------------------------------------------

let fxVersion = 0
const fxListeners = new Set<() => void>()
const tell = () => {
  fxVersion++
  for (const l of [...fxListeners]) l()
}
function onFx(l: () => void): () => void {
  fxListeners.add(l)
  return () => fxListeners.delete(l)
}
/** Rerenders when the shared state changes (blame, forms, sites). */
export const useEffectHostState = (): number => useSyncExternalStore(onFx, () => fxVersion)

/** Each set of pages' site generation: one more every time a host of the set froze (kept for the whole session). */
const siteGens = new Map<string, number>()

/** FNV-1a of `text`, in base 36. */
function hash36(text: string): string {
  let h = 0x811c9dc5
  for (let i = 0; i < text.length; i++) {
    h ^= text.charCodeAt(i)
    h = Math.imul(h, 0x01000193)
  }
  return (h >>> 0).toString(36)
}

/**
 * The origin the hosts running the set of pages `set` (`pageSet`) are served from: a site of their own,
 * `http://fx<hash>.localhost:<port>` at the core the studio was opened from (the core serves its /media/ routes there;
 * Chromium sends `*.localhost` to this machine itself). One set, one site, one renderer process; a set that froze gets
 * a new one. A studio opened at another name than 127.0.0.1 or localhost keeps its own origin (one process for all).
 */
export function hostOrigin(set: string): string {
  const { protocol, hostname, port, origin } = window.location
  if (protocol !== 'http:' || (hostname !== '127.0.0.1' && hostname !== 'localhost')) return origin
  return `http://fx${hash36(`${set}#${siteGens.get(set) ?? 0}`)}.localhost${port ? `:${port}` : ''}`
}

/**
 * The set of pages a clip runs, as the blame names it: its page effects that are on, in order, each with its page's
 * version (a page written again is another set).
 */
export const pageSet = (pages: readonly PageEffect[], versions: Record<string, string>): string =>
  JSON.stringify(pages.map((p) => [p.effect, versions[p.effect] ?? '']))

/**
 * The sets of pages whose hosts froze. Every host running one stays down, mounted again or not, until its clip runs
 * another set (an effect of it turned off, a page of it written again). A set is forgotten once no clip of the open
 * project runs it (read from the project itself, so clips off screen count). Each set has its own process, so a
 * frozen host is its own set's doing: several sets can be down at once.
 */
const blamed = new Set<string>()
function blame(set: string): void {
  blamed.add(set)
  // Back later (once forgotten), it comes on a new site: never into the frozen process.
  siteGens.set(set, (siteGens.get(set) ?? 0) + 1)
  tell()
}

/** What each page turned out to be (`shader`, `free`, `failed`), by path, for one version of it (the latest seen). */
const forms = new Map<string, { version: string; form: string }>()
/** The WebGL contexts a clip's effects take: its host's, and one per page that is free-form or not known yet. */
export function effectContexts(pages: readonly PageEffect[], versions: Record<string, string>): number {
  return 1 + pages.filter((p) => {
    const f = forms.get(p.effect)
    const form = f && f.version === (versions[p.effect] ?? '') ? f.form : undefined
    return form !== 'shader' && form !== 'failed'
  }).length
}

/** Clips whose host has had its one fresh try after it failed as a whole, with what it ran then (its config key). */
const retried = new Map<string, string>()

/**
 * Forgets what the hosts of a project taught (blame, page forms, fresh tries): another project, or the same one opened
 * again, starts afresh (a same-named page there is another page). The sites' generations stay: a frozen process may
 * outlive the project.
 */
function forgetHosts(): void {
  blamed.clear()
  forms.clear()
  retried.clear()
  tell()
}

/** What the shared state holds (tests). */
export const effectHostMemory = (): { blamed: string | null; forms: string[]; retried: string[] } => ({ blamed: [...blamed].join('\n') || null, forms: [...forms.keys()], retried: [...retried.keys()] })

/** Forgets every shared state (tests: each starts with none). */
export function resetEffectCards(): void {
  resetEffectCatalog()
  forgetHosts()
  siteGens.clear()
}

/** The clips of the open project and the chains of page effects they run (on, in order), from the store: a clip's own,
 *  and in a transition that a page draws, its own and that one. */
function liveClips(): Map<string, PageEffect[][]> {
  const own = (i: Item): PageEffect[] => (i.type === 'clip' ? (i.effects ?? []).filter((e): e is PageEffect => e.on && isPageEffect(e)) : [])
  const out = new Map<string, PageEffect[][]>()
  for (const seq of useStudio.getState().sequences.values())
    for (const t of seq.tracks)
{
      for (const i of t.items) if (i.type === 'clip') out.set(i.id, [own(i)])
      for (const c of trackCuts(t).values()) {
        const drawn = cutPage(c.transition)
        if (drawn) for (const i of [c.from, c.to]) out.get(i.id)?.push([...own(i), drawn])
      }
    }
  return out
}

/**
 * Keeps the shared state to what the open project uses: a new project (or the same one opened again) forgets it all; an
 * edit drops the blame no clip runs any more, the forms of pages no clip runs, and the fresh tries of clips that are
 * gone.
 */
function prune(): void {
  const st = useStudio.getState()
  const clips = liveClips()
  let changed = false
  const running = new Set([...clips.values()].flat().filter((pages) => pages.length > 0).map((pages) => pageSet(pages, st.effectVersions)))
  for (const set of [...blamed]) {
    if (!running.has(set)) {
      blamed.delete(set)
      changed = true
    }
  }
  const paths = new Set<string>([...clips.values()].flat(2).map((p) => p.effect))
  for (const k of [...forms.keys()]) if (!paths.has(k)) forms.delete(k)
  for (const k of [...retried.keys()]) if (!clips.has(k)) retried.delete(k)
  if (changed) tell()
}
useStudio.subscribe((s, p) => {
  if (s.dir !== p.dir) forgetHosts()
  else if (s.sequences !== p.sequences || s.effectVersions !== p.effectVersions) prune()
})

/**
 * The item ids whose effect hosts are mounted: the clips under the playhead first, then those on standby (nearest
 * first), each once, at most `MAX_EFFECT_HOSTS`, and within `MAX_EFFECT_CONTEXTS` by `contexts` (one that does not
 * fit is left out and the next tried; the first always mounts).
 */
export function pickEffectHosts(onScreen: readonly string[], standby: readonly string[], contexts: (id: string) => number = () => 1): string[] {
  const out: string[] = []
  let used = 0
  for (const id of [...onScreen, ...standby]) {
    if (out.length >= MAX_EFFECT_HOSTS) break
    if (out.includes(id)) continue
    const c = contexts(id)
    if (out.length > 0 && used + c > MAX_EFFECT_CONTEXTS) continue
    out.push(id)
    used += c
  }
  return out
}

const enc = encodeURIComponent

/**
 * An effect page's URL for the host: at its own project path under the media route with the token in the path, so a
 * folder effect's files resolve inside it. A folder effect loads at its folder with the trailing slash (the core
 * serves its `index.html` there); `version` makes a page written again a new URL.
 */
export function effectPageUrl(path: string, mt: string, version?: string, origin = window.location.origin, size = ''): string {
  const folder = !path.endsWith('.html')
  const rel = path.split('/').map(enc).join('/')
  return `${origin}/media/__ovs__/${enc(mt)}/${rel}${folder ? '/' : ''}?effect=1${size}${version ? `&v=${enc(version)}` : ''}`
}

/** A project file's URL under /media with the media token, whole (the host's iframe has its own, opaque, origin), at
 *  `origin` (the host's site: its CSP lets it reach that origin only). */
const fileUrl = (path: string, mt: string, origin: string): string => `${origin}/media/${path.split('/').map(enc).join('/')}?mt=${enc(mt)}`

// ---- the project's effects (their headers: settings and titles): the shared catalog read (effectCatalog.ts) ------

export type { EffectCard }
export { CARDS_RETRY_MS }

/** The open project's effect cards by path, read once for every frame and again when an effect changes (see
 *  useEffectCatalog). */
export function useEffectCards(): { cards: ProjectCards | null; fresh: boolean; error: string | null } {
  const { cards, fresh, error } = useEffectCatalog()
  return { cards, fresh, error }
}

// ---- the frame ----------------------------------------------------------------------------------------------------

export type EffectFrameProps = {
  layer: EffectLayer
  /** The media token. */
  mt: string
  /** The project frame. */
  W: number
  H: number
  /** The stage's width in CSS pixels: the W×H host is drawn to fit it. */
  stageW: number
  fps: number
  /** The playhead the layer was worked out at (its host's video is kept to where the transport's clock is). */
  frame?: number
  /** The transport's rate (0 paused). */
  rate: number
  /** On standby: loaded and drawn at the frame it shows first, not shown. */
  hidden?: boolean
  /** The clip's own element (<video> or <img>), whose pictures bitmap mode posts. */
  mediaEl?: HTMLVideoElement | HTMLImageElement | null
  /** Whether the frame shows the clip (drawn, not failed, not on standby): the clip's own element hides meanwhile. */
  onShown?: (itemId: string, shown: boolean) => void
  /** Where the frames' badges stack (one list over the stage); without it, each frame shows its own. */
  badges?: HTMLElement | null
}

/** A badge over the stage: in the shared list when there is one. `children`: what can be done about it. */
export function Badge({ text, title, busy, z, into, children }: { text: string; title?: string; busy?: boolean; z: number; into?: HTMLElement | null; children?: ReactNode }) {
  const said = (
    <span className={busy ? 'mask-badge sweep' : 'mask-badge'} role="status" title={title} style={into ? undefined : { zIndex: z }}>
      {text}
    </span>
  )
  const el: ReactNode = children ? <div className="badge-row">{said}{children}</div> : said
  return into ? createPortal(el, into) : el
}

/** What one mounted host runs (its React key is `hostKey`), and the site it is served from. */
type HostSpec = { hostKey: string; init: HostInit; origin: string; set: string; titles: string[]; formPages: { path: string; version: string }[]; run: number[] }

/**
 * A clip's effect host. The host is mounted afresh when what it runs changes (the effects, their settings' kinds, a
 * page written again, where the picture comes from); settings, keys, the grade and the clock go per frame (every host
 * has the grade pass: a first colour edit or flash only starts sending its uniforms). A change to the effects waits
 * for their headers to be read again, so it remounts once. A host that had drawn stays on screen, frozen on its last
 * picture, until the host that replaces it draws its first frame (no blank between them); a new host that has not drawn
 * after HELD_LOADING_MS says "Loading effect…" over that picture. The pages found missing stay so between reads of the
 * headers.
 */
export function EffectFrame(props: EffectFrameProps) {
  const { layer, mt, W, H, fps } = props
  const { cards, fresh: cardsFresh, error: cardsError } = useEffectCards()
  const versions = useStudio((s) => s.effectVersions)
  const lang = useStudio((s) => s.lang)
  const size = useSizeQuery()
  const m = useT()
  useEffectHostState()
  const pages = layer.pages ?? []
  // The set of pages it runs, as the blame names it.
  const set = pageSet(pages, versions)
  const isBlamed = blamed.has(set)
  // The site its hosts are served from: its set's (a set that froze gets a new one).
  const origin = hostOrigin(set)
  const [attempt, setAttempt] = useState(0)
  // A frozen host (loaded or not: a host that never loads came into its set's frozen process) takes its set down.
  const onHung = useCallback((hungSet: string) => blame(hungSet), [])
  /** The config of the host it runs now, if one runs: kept while the effects' headers are read again. */
  const last = useRef<{ init: HostInit; key: string; run: number[]; origin: string } | null>(null)
  /** The pages the last fresh read of the headers did not have. */
  const lastMissing = useRef<Set<string>>(new Set())
  /** The host mounted now, the ones that drew, and the one kept on screen until the new one draws. */
  const current = useRef<HostSpec | null>(null)
  const drew = useRef(new Set<string>())
  const retiring = useRef<HostSpec[]>([])
  const [, rerender] = useState(0)
  /** Whether each mounted host shows the clip (by host key): the clip's own picture hides while any does. */
  const shownBy = useRef(new Map<string, boolean>())
  const shownSaid = useRef(false)
  const latestOnShown = useRef(props.onShown)
  latestOnShown.current = props.onShown
  const shownFns = useRef(new Map<string, (itemId: string, shown: boolean) => void>())
  const shownFor = (hostKey: string) => {
    let f = shownFns.current.get(hostKey)
    if (!f) {
      f = (itemId: string, v: boolean) => {
        if (v) shownBy.current.set(hostKey, true)
        else shownBy.current.delete(hostKey)
        const any = [...shownBy.current.values()].some(Boolean)
        if (any !== shownSaid.current) {
          shownSaid.current = any
          latestOnShown.current?.(itemId, any)
        }
      }
      shownFns.current.set(hostKey, f)
    }
    return f
  }
  /** No host is kept for a blank any more (a restart, a failure, nothing to run). */
  const dropRetiring = () => {
    retiring.current = []
  }
  const source = layer.effectSource ?? { kind: 'bitmap' as const }
  // The asset's own proxy loads under its made height, as the clip's element does: a proxy made again is a new URL.
  const proxyV = layer.type === 'video' && source.kind === 'video' && source.path === layer.path && layer.version ? `&v=${enc(layer.version)}` : ''
  const sourceUrl = source.kind === 'video' ? fileUrl(source.path, mt, origin) + proxyV : null
  const allTitles = pages.map((p) => {
    const c = cards?.get(p.effect)
    return (c && effectWords(c, lang).title) || (p.effect.split('/').pop() ?? p.effect).replace(/\.html$/i, '')
  })
  // A page the effects read for the effects as they are now does not have is not there: it is skipped (its input
  // passes through) and said as a page that fails is said. The host runs the others; their props and the host's
  // effect indices are theirs.
  if (cards && cardsFresh) lastMissing.current = new Set(pages.filter((p) => !cards.has(p.effect)).map((p) => p.effect))
  let run = pages.map((_, i) => i).filter((i) => !(cards && cardsFresh && !cards.has(pages[i]!.effect)))
  // Said from the last fresh read, so a read of the headers again does not blink them off.
  const missing = pages.filter((p) => lastMissing.current.has(p.effect))
  const badge = (text: string, title?: string, busy?: boolean) =>
    props.hidden ? null : <Badge text={text} title={title} busy={busy} z={layer.z} into={props.badges} />
  const missingBadges = missing.map((p) => <Fragment key={p.id}>{badge(m.preview.effectFailed(allTitles[pages.indexOf(p)]!), m.preview.effectMissing(p.effect))}</Fragment>)
  // Down (blamed): nothing runs, so nothing old may come back once it is up again.
  if (isBlamed) {
    last.current = null
    dropRetiring()
    return badge(m.preview.effectsUnavailable, m.preview.effectHung)
  }

  let init: HostInit
  let key: string
  let at: string
  if (cards && cardsFresh && run.length === 0) {
    // Nothing to run: the clip shows its own picture, and says why.
    last.current = null
    dropRetiring()
    return <>{missingBadges}</>
  } else if (cards && cardsFresh) {
    init = {
      type: 'ovs:host-init',
      config: {
        w: W,
        h: H,
        fps,
        input: source.kind,
        effects: run.map((i) => pages[i]!).map((p) => ({ url: effectPageUrl(p.effect, mt, versions[p.effect], origin, size), specs: cards.get(p.effect)?.settings ?? [] })),
        grade: { frag: gradeFrag },
      },
      ...(sourceUrl ? { source: { url: sourceUrl } } : {}),
    }
    key = JSON.stringify([init.config.w, init.config.h, fps, init.config.input, init.config.effects, sourceUrl, origin])
    at = origin
    last.current = { init, key, run, origin }
  } else if (last.current) {
    // The headers are being read again (an effect changed): the host that runs keeps what it ran until they are; a
    // failed read says so meanwhile.
    ;({ init, key, run, origin: at } = last.current)
  } else if (cardsError) {
    dropRetiring()
    return badge(m.preview.effectsNotRead, cardsError)
  } else {
    dropRetiring()
    return badge(m.preview.loadingEffect, undefined, true)
  }
  const titles = run.map((i) => allTitles[i]!)
  const formPages = run.map((i) => pages[i]!).map((p) => ({ path: p.effect, version: versions[p.effect] ?? '' }))
  const onFailed = () => {
    // Failed as a whole and drew nothing since: one fresh try for what it runs.
    if (retried.get(layer.itemId) === key) return
    retried.set(layer.itemId, key)
    setAttempt((a) => a + 1)
  }
  const hostKey = `${key}#${attempt}`
  const prev = current.current
  if (prev && prev.hostKey !== hostKey) {
    // What it runs changed: a host that drew stays on screen until this one draws (a fresh try after a failure is no
    // such change: the old host is broken).
    const sameTry = prev.hostKey.endsWith(`#${attempt}`)
    if (drew.current.has(prev.hostKey) && sameTry) retiring.current = [prev]
    else if (!sameTry) dropRetiring()
  }
  current.current = { hostKey, init, origin: at, set, titles, formPages, run }
  const keeping = retiring.current.filter((h) => h.hostKey !== hostKey)
  const onDrawn = (k: string) => {
    drew.current.add(k)
    if (k !== current.current?.hostKey || retiring.current.length === 0) return
    // This host shows now: the clip's picture stays hidden while the old one goes.
    if (!props.hidden) shownBy.current.set(k, true)
    dropRetiring()
    rerender((n) => n + 1)
  }
  const onBroken = (k: string) => {
    if (k !== current.current?.hostKey || retiring.current.length === 0) return
    dropRetiring()
    rerender((n) => n + 1)
  }
  const mounted = [current.current, ...keeping]
  // One callback per mounted host, the same across renders (its effects key on it).
  for (const k of [...shownFns.current.keys()]) if (!mounted.some((h) => h.hostKey === k)) shownFns.current.delete(k)
  const hosts = mounted.map((h, i) => (
    <HostFrame
      key={h.hostKey}
      {...props}
      onShown={shownFor(h.hostKey)}
      init={h.init}
      origin={h.origin}
      set={h.set}
      titles={h.titles}
      formPages={h.formPages}
      run={h.run}
      onHung={onHung}
      onFailed={onFailed}
      onDrawn={() => onDrawn(h.hostKey)}
      onBroken={() => onBroken(h.hostKey)}
      retiring={i > 0}
      quiet={i === 0 && keeping.length > 0}
    />
  ))
  return (
    <>
      {hosts}
      {missingBadges}
      {cardsError && !cardsFresh && badge(m.preview.effectsNotRead, cardsError)}
    </>
  )
}

/** The host video's clock as steered: `nudge` is the rate nudge it plays with (`mediaStep`), 1 for none. */
type Clock = { t: number; wall: number; rate: number; paused: boolean; nudge: number }

const pictureReady = (el: HTMLVideoElement | HTMLImageElement): boolean =>
  el instanceof HTMLVideoElement ? el.readyState >= 2 && el.videoWidth > 0 : el.complete && el.naturalWidth > 0

const shownNow = (): boolean => typeof document === 'undefined' || document.visibilityState !== 'hidden'

function HostFrame({
  init,
  origin,
  set,
  titles,
  formPages,
  run,
  layer,
  mt,
  W,
  H,
  stageW,
  fps,
  frame,
  rate,
  hidden = false,
  mediaEl = null,
  onShown,
  onHung,
  onFailed,
  badges,
  onDrawn,
  onBroken,
  retiring = false,
  quiet = false,
}: EffectFrameProps & {
  init: HostInit
  /** The site it is served from (its set's: `hostOrigin`). */
  origin: string
  set: string
  titles: string[]
  formPages: { path: string; version: string }[]
  /** The indices (into the layer's pages) of the pages the host runs: each frame's props are theirs. */
  run: number[]
  onHung: (set: string) => void
  onFailed: () => void
  /** It drew a frame. */
  onDrawn?: () => void
  /** It failed as a whole. */
  onBroken?: () => void
  /** Replaced, and kept on screen until the new host draws: frozen on its last picture, posting nothing, no badges. */
  retiring?: boolean
  /** Another host is kept on screen meanwhile: its "loading" badge waits HELD_LOADING_MS. */
  quiet?: boolean
}) {
  const m = useT()
  const ref = useRef<HTMLIFrameElement>(null)
  const ready = useRef(false)
  /** The timer of the frame waiting for the host's answer, null when none waits. */
  const inflight = useRef<ReturnType<typeof setTimeout> | null>(null)
  /** The values last posted. */
  const sent = useRef<string | null>(null)
  /** The host video's clock as the studio has steered it (its time while paused; while playing, from when it was set). */
  const clock = useRef<Clock>({ t: 0, wall: 0, rate: 1, paused: true, nudge: 1 })
  /** The frames posted since the last seek: a drawn frame of one of them says where the video is now (one drawn before
   *  the seek landed says where it was). */
  const sinceSeek = useRef(new Set<number>())
  /** Pictures of the clip's element: `gen` counts new ones, `sent` the one posted last (-1 none yet). */
  const pic = useRef({ gen: 0, sent: -1 })
  const alive = useRef(true)
  /** When the oldest message the host must answer and has not was posted (Date.now()), or null. */
  const unanswered = useRef<number | null>(null)
  const hangTimer = useRef<ReturnType<typeof setTimeout> | null>(null)
  /** Something it must answer is unanswered (kept while the window is hidden and the clock stopped). */
  const owes = useRef(false)
  /** It failed as a whole and has drawn nothing since: it answers nothing more, so nothing is waited for. */
  const broken = useRef(false)
  const retryTimer = useRef<ReturnType<typeof setTimeout> | null>(null)
  const [drawn, setDrawn] = useState(false)
  /** Quiet (an older host holds the picture) and not drawn for HELD_LOADING_MS: it says it is loading. */
  const [slow, setSlow] = useState(false)
  useEffect(() => {
    if (!quiet || drawn) return
    const t = setTimeout(() => setSlow(true), HELD_LOADING_MS)
    return () => clearTimeout(t)
  }, [quiet, drawn])
  const [failed, setFailed] = useState(false)
  const [picture, setPicture] = useState<Picture | null>(null)
  const [error, setError] = useState<{ effect: number | null; message: string } | null>(null)
  const graded = useGraded(layer)
  const colour = useLiveValues(layer.itemId, layer.values)
  const read = useLut(graded ? colour.grade?.lut : undefined)
  const lut = read?.state === 'ready' ? read.pixels : undefined
  /** The LUT whose points this host has. */
  const lutSent = useRef<LutPixels | null>(null)
  const latest = useRef({ layer, frame, rate, hidden, mediaEl, retiring, onDrawn, onBroken, colour: graded ? colour : null, lut })
  latest.current = { layer, frame, rate, hidden, mediaEl, retiring, onDrawn, onBroken, colour: graded ? colour : null, lut }
  // In video mode the picture shown of the clip is this host's own video: where it is (in source seconds, from the
  // clock as steered and corrected by each drawn frame's video time) is what a linked copy follows (`shownTime`).
  useEffect(() => {
    if (init.config.input !== 'video' || retiring) return
    const id = layer.itemId
    const now = () => {
      const c = clock.current
      const cur = c.paused ? c.t : c.t + ((performance.now() - c.wall) / 1000) * c.rate
      const t = effectTiming(latest.current.layer, fps)
      return t ? t.clock.base + t.clock.sign * cur : cur
    }
    shownClocks.set(id, now)
    return () => {
      if (shownClocks.get(id) === now) shownClocks.delete(id)
    }
  }, [init.config.input, retiring, layer.itemId, fps])

  const settle = () => {
    if (inflight.current) clearTimeout(inflight.current)
    inflight.current = null
  }
  /** The hang clock stops (the host owes what it owed). */
  const disarm = () => {
    unanswered.current = null
    if (hangTimer.current) clearTimeout(hangTimer.current)
    hangTimer.current = null
  }
  /** The host answered: it owes nothing now. */
  const answered = () => {
    owes.current = false
    disarm()
  }
  /** A message the host must answer went (or is still owed): unless the clock already runs, the host has HOST_HANG_MS
   *  to answer. The clock does not run while the window is hidden (its frames stop); shown again, it starts afresh for
   *  what is still owed. Never for a host that failed as a whole. */
  const owed = () => {
    if (broken.current || !alive.current || latest.current.retiring) return
    owes.current = true
    if (unanswered.current !== null || !shownNow()) return
    unanswered.current = Date.now()
    const check = () => {
      hangTimer.current = null
      const since = unanswered.current
      if (since === null || !alive.current) return
      const left = since + HOST_HANG_MS - Date.now()
      if (left > 0) hangTimer.current = setTimeout(check, left)
      else {
        // Frozen: its set of pages goes down (its process is that set's alone).
        settle()
        onHung(set)
      }
    }
    hangTimer.current = setTimeout(check, HOST_HANG_MS)
  }
  const wait = () => {
    settle()
    inflight.current = setTimeout(() => {
      inflight.current = null
      pump.current()
    }, STALE_MS)
  }

  const pump = useRef(() => {})
  pump.current = () => {
    const win = ref.current?.contentWindow
    if (!win || !ready.current || !alive.current || latest.current.retiring) return
    const { layer: l, frame: at, rate: r, hidden: off, mediaEl: el } = latest.current
    let playing = r > 0 && !off
    const grade = latest.current.colour ? gradeUniforms(latest.current.colour) : undefined
    // The points of its LUT go with the first frame that needs them.
    const lut = grade?.uLut !== undefined ? latest.current.lut : undefined
    const meta = { frame: l.clipFrame, time: l.clipFrame / fps, sourceFrame: l.sourceFrame, props: run.map((i) => l.pageProps?.[i] ?? {}) }
    const key = JSON.stringify([meta.frame, meta.sourceFrame, meta.props, grade && gradeKey(grade), lut?.size])
    /** `must`: the host answers this one (a drawn frame or an error); a playing video's values are drawn with its next
     *  frame, or not at all when a newer one comes first. */
    const post = (extra: Partial<HostFrame>, must: boolean, transfer: Transferable[] = []) => {
      if (must) owed()
      if (extra.clock?.seek !== undefined) sinceSeek.current = new Set()
      sinceSeek.current.add(meta.frame)
      const points = grade && lut && lutSent.current !== lut ? { lut: { name: grade.uLut!, ...lut } } : {}
      if (lut) lutSent.current = lut
      win.postMessage({ type: 'ovs:host-frame', ...meta, ...(grade ? { grade } : {}), ...points, ...extra } satisfies HostFrame, '*', transfer)
    }

    if (init.config.input === 'video') {
      const t = effectTiming(l, fps)
      if (!t) return
      const c = clock.current
      const now = performance.now()
      const cur = c.paused ? c.t : c.t + ((now - c.wall) / 1000) * c.rate
      const step = mediaStep(
        { currentTime: cur, paused: c.paused, nudge: c.nudge },
        { at: t.at, play: t.play, past: playing && at !== undefined ? framesPast(at) : 0, fps, rate: playing ? r : 0, layerRate: l.type === 'video' ? l.rate : 1, wavBacked: l.type === 'video' && (!!l.speed?.wav || !!l.made), stepped: t.stepped },
      )
      // Above 16x its video steps as a paused one does: a frame at a time, each drawn before the next.
      if (step.scrub) playing = false
      let seekTo = step.seekTo
      // A linked copy (Subject on top) keeps to the picture shown of its original while playing, within half a frame,
      // as the clip's own element does (Media): both show the same source time, each through its own clock.
      const orig = playing && seekTo === null && l.type === 'video' && l.linkedTo ? shownTime(l.linkedTo) : undefined
      if (orig !== undefined) {
        const follow = followLinked(t.clock.base + t.clock.sign * cur, orig, fps)
        if (follow !== null) seekTo = (follow - t.clock.base) / t.clock.sign
      }
      const seek = seekTo !== null ? { seek: seekTo } : {}
      if (playing) {
        if (key === sent.current && seekTo === null && step.run === null && step.playbackRate === c.rate) return
        post({ clock: { ...seek, rate: step.playbackRate, play: true } }, false)
        clock.current = { t: seekTo ?? cur, wall: now, rate: step.playbackRate, paused: false, nudge: step.nudge }
        sent.current = key
        settle()
        return
      }
      if (inflight.current) return
      if (key === sent.current && seekTo === null && step.run === null) return
      post({ clock: { ...seek, rate: 1, play: false } }, true)
      clock.current = { t: seekTo ?? cur, wall: now, rate: 1, paused: true, nudge: 1 }
      sent.current = key
      wait()
      return
    }

    // Bitmap mode: a picture of the clip's element when it has a new one, else the values alone (the host keeps the
    // last picture).
    if (inflight.current) return
    const p = pic.current
    const fresh = !!el && pictureReady(el) && p.gen !== p.sent && !(el instanceof HTMLVideoElement && el.seeking)
    if (!fresh && (key === sent.current || p.sent < 0)) return
    // A playing video's next picture brings the new values with it: no draw of the old picture in between.
    if (!fresh && el instanceof HTMLVideoElement && !el.paused) return
    // A video being seeked brings its new frame with `seeked`.
    if (el instanceof HTMLVideoElement && el.seeking) return
    sent.current = key
    wait()
    if (!fresh) return post({}, true)
    p.sent = p.gen
    createImageBitmap((l.chroma && cutOut(el!, l.chroma)) || el!, { premultiplyAlpha: 'none' }).then(
      (bitmap) => {
        if (!alive.current || ref.current?.contentWindow !== win) return bitmap.close()
        post({ bitmap }, true, [bitmap])
      },
      () => {
        // No picture to take (the element lost it): asked again with its next one.
        p.sent = -1
        sent.current = null
        settle()
      },
    )
  }

  // The host starts to load as soon as its frame is in the page, and the clip's element may show a picture at any time.
  // What listens to them, and the clock for the host's answers, starts in the same step (layout effects): React may run
  // the others a moment later on a busy machine, and an answer lost in between would never be told again.

  // New pictures of the clip's element (bitmap mode): loaded, seeked, and each frame a playing video shows.
  useLayoutEffect(() => {
    pic.current = { gen: 0, sent: -1 }
    const el = mediaEl
    if (!el || init.config.input !== 'bitmap') return
    let live = true
    const bump = () => {
      if (!live) return
      pic.current.gen++
      pump.current()
    }
    const events = el instanceof HTMLVideoElement ? ['loadeddata', 'seeked'] : ['load']
    for (const e of events) el.addEventListener(e, bump)
    let cb = 0
    const v = el instanceof HTMLVideoElement && typeof el.requestVideoFrameCallback === 'function' ? el : null
    const onFrame = () => {
      bump()
      if (live && v) cb = v.requestVideoFrameCallback(onFrame)
    }
    if (v) cb = v.requestVideoFrameCallback(onFrame)
    pump.current()
    return () => {
      live = false
      for (const e of events) el.removeEventListener(e, bump)
      if (v && cb && typeof v.cancelVideoFrameCallback === 'function') v.cancelVideoFrameCallback(cb)
    }
  }, [mediaEl, init.config.input])

  // Another key: the same picture, cut out again.
  const cutKey = JSON.stringify(layer.chroma ?? null)
  useLayoutEffect(() => {
    pic.current.gen++
    pump.current()
  }, [cutKey])

  // The host's answers: only from its own window (a page inside it, or anyone else, is not the host).
  useLayoutEffect(() => {
    const onMsg = (e: MessageEvent) => {
      const win = ref.current?.contentWindow
      if (!win || e.source !== win) return
      const d = e.data as HostToStudio | null
      if (!d || typeof d !== 'object') return
      answered()
      if (d.type === 'ovs:host-ready') {
        ready.current = true
        // What each page turned out to be: the context budget counts the free-form ones.
        if (Array.isArray(d.forms)) {
          let changed = false
          d.forms.forEach((f, i) => {
            const page = formPages[i]
            const had = page ? forms.get(page.path) : undefined
            // One version per page: a page written again replaces what its old version was.
            if (page && typeof f === 'string' && f !== 'pending' && (had?.version !== page.version || had.form !== f)) {
              forms.set(page.path, { version: page.version, form: f })
              changed = true
            }
          })
          if (changed) tell()
        }
      } else if (d.type === 'ovs:host-drawn') {
        settle()
        broken.current = false
        if (retryTimer.current) clearTimeout(retryTimer.current)
        retryTimer.current = null
        setDrawn(true)
        setFailed(false)
        latest.current.onDrawn?.()
        const w = d.picture?.w
        const h = d.picture?.h
        if (typeof w === 'number' && typeof h === 'number' && w > 0 && h > 0) setPicture((old) => (old && old.w === w && old.h === h ? old : { w, h }))
        // Where the host's video really is while it plays (it may have started late or stalled): the clock goes from
        // there, so a video that has drifted is seeked again by the same rule as the clip's own element. Paused, the
        // studio's own seek is the clock (a drawn frame's time is the frame's, not a drift).
        if (!clock.current.paused && typeof d.mediaTime === 'number' && Number.isFinite(d.mediaTime) && sinceSeek.current.has(d.frame)) {
          clock.current = { ...clock.current, t: d.mediaTime, wall: performance.now() }
        }
      } else if (d.type === 'ovs:host-error') {
        const message = typeof d.message === 'string' ? d.message : ''
        const effect = typeof d.effect === 'number' ? d.effect : null
        setError({ effect, message })
        // The host itself failed (no WebGL, its context lost twice, its config, the clip's video): the clip shows
        // without effects until the host draws again; it is mounted afresh once if it draws nothing for a while. A
        // failing effect passes its input through: the frame keeps showing.
        if (effect === null) {
          setFailed(true)
          settle()
          broken.current = true
          latest.current.onBroken?.()
          if (!retryTimer.current) {
            retryTimer.current = setTimeout(() => {
              retryTimer.current = null
              if (alive.current && broken.current) onFailed()
            }, HOST_RETRY_MS)
          }
        }
      } else return
      pump.current()
    }
    window.addEventListener('message', onMsg)
    return () => window.removeEventListener('message', onMsg)
  }, [])

  // A hidden window's frames stop (the host's video, rAF): nothing it owes counts while hidden.
  useLayoutEffect(() => {
    const onVis = () => {
      if (!shownNow()) disarm()
      else if (owes.current) owed()
    }
    document.addEventListener('visibilitychange', onVis)
    return () => document.removeEventListener('visibilitychange', onVis)
  }, [])

  useLayoutEffect(() => {
    alive.current = true
    // The host owes its page load, then its ready: a frozen process never loads it.
    owed()
    return () => {
      alive.current = false
      settle()
      disarm()
      if (retryTimer.current) clearTimeout(retryTimer.current)
    }
  }, [])
  useEffect(() => pump.current())
  // Replaced: it owes nothing more (its answers are not waited for).
  useLayoutEffect(() => {
    if (!retiring) return
    settle()
    disarm()
    owes.current = false
  }, [retiring])

  const shown = drawn && !failed && !hidden
  useEffect(() => {
    onShown?.(layer.itemId, shown)
  }, [shown, layer.itemId, onShown])
  useEffect(() => () => onShown?.(layer.itemId, false), [layer.itemId, onShown])

  // The page draws the whole frame (the picture fitted inside): the box is the frame, flipped, cropped by the clip's
  // crops converted to the frame's share (with the picture the host reports, else the asset's), and placed.
  const v = layer.values
  const source = picture ?? shownPicture(layer.picture, null)
  const crops: [number, number, number, number] = [v.cropLeft, v.cropRight, v.cropTop, v.cropBottom]
  const [cl, cr, ct, cb] = source ? effectCrop(crops, source, W, H) : crops
  const shapes = useShapeMask(layer, { w: W, h: H })
  const { box, inner } = placeStyle({ ...v, cropLeft: cl, cropRight: cr, cropTop: ct, cropBottom: cb }, layer, { w: W, h: H }, W, H)
  const style: CSSProperties = { ...box, ...shapes.style, zIndex: layer.z, pointerEvents: 'none', ...(shown ? {} : { visibility: 'hidden' as const }) }
  const k = stageW / W
  let badge: { text: string; title?: string; busy?: boolean } | null = null
  if (!hidden && !retiring) {
    if (error) badge = { text: error.effect === null ? m.preview.effectsUnavailable : m.preview.effectFailed(titles[error.effect] ?? ''), title: error.message }
    else if (!drawn && (!quiet || slow)) badge = { text: m.preview.loadingEffect, busy: true }
  }
  return (
    <>
      <div style={style} data-testid={`effect-${layer.itemId}`} {...(hidden ? { 'data-standby': 'true' } : {})}>
        {shapes.svg}
        <div style={inner}>
          <iframe
            ref={ref}
            title={formats().list(titles)}
            src={`${origin}/media/effect-host?mt=${enc(mt)}`}
            sandbox="allow-scripts"
            onLoad={() => {
              // A fresh host document: it takes the config, answers ready, then frames.
              ready.current = false
              sent.current = null
              lutSent.current = null
              clock.current = { t: 0, wall: 0, rate: 1, paused: true, nudge: 1 }
              sinceSeek.current = new Set()
              pic.current.sent = -1
              settle()
              // Loaded: the clock for an answer starts again with the config.
              answered()
              owed()
              ref.current?.contentWindow?.postMessage(init, '*')
            }}
            // colorScheme: as a scene frame's, so the see-through host is not painted opaque over the stage.
            style={{ border: 0, background: 'transparent', colorScheme: 'normal', display: 'block', width: W, height: H, transform: `scale(${k || 1})`, transformOrigin: '0 0' }}
          />
        </div>
      </div>
      {badge && <Badge text={badge.text} title={badge.title} busy={badge.busy} z={layer.z} into={badges} />}
    </>
  )
}

// The preview's effect frame (stage 3): a clip with page effects plays through the effect host the core serves
// (`/media/effect-host`), in a sandboxed iframe without allow-same-origin, which runs the clip's chain over its picture
// and draws the result, graded (grade.frag), on a W×H canvas. The frame is placed as the render places the effect's
// output: the whole frame, flipped, cropped (crops converted to the frame's share with `effectCrop`) and moved with the
// clip's values. The clip's own element stays (hidden) for its sound, a linked copy's sync and its clock.
// Plan: Open-VFX-Studio-dev plans/2026-12-18-effect-pages ("Calls made in this plan": Preview sources, Preview sound and
// clock, Preview grading, Context budget, Errors; Task 13). Messages: @ovs/scene effect-protocol.ts.
//
// Where the host reads the picture (`effectSource`): a project file it plays itself as a crossOrigin <video> (the
// clip's proxy, its masked or reversed proxy), steered by the player model's clock (`mediaStep`, `effectTiming`); or
// bitmaps of the studio's own element (an image, a video with no such file yet), one per new picture.
//
// One frame is in flight while paused or posting pictures: the next goes once the host has drawn (or after
// `STALE_MS`), the latest wanted. A playing video's values go every frame without waiting: the host draws each new
// video frame with the latest. Only the iframe's own window is listened to.
//
// Every host and effect page of the preview shares one renderer process (sandboxed frames of one site), apart from the
// studio's: a page that never yields freezes all of them, never the studio. A host that leaves a message unanswered
// for HOST_HANG_MS is taken for frozen: every host goes down, the frozen one stays down (badge) until an effect page
// changes, the others come back after HOST_RESTART_MS in a fresh process.
import { useCallback, useEffect, useRef, useState, useSyncExternalStore, type CSSProperties } from 'react'
import type { HostFrame, HostInit, HostToStudio, SettingSpec } from '@ovs/scene/effect-protocol'
import { api } from '../api'
import { useT } from '../i18n'
import { EFFECTS_EVENT, useStudio } from '../store'
import gradeFrag from './grade.frag?raw'
import { gradeUniforms } from './GradedMedia'
import { effectCrop, effectTiming, MAX_EFFECT_HOSTS, mediaStep, placeStyle, shownPicture, type Picture, type PlayerLayer } from './player'

export { MAX_EFFECT_HOSTS }

/** A clip layer that can carry page effects. */
export type EffectLayer = Extract<PlayerLayer, { type: 'video' | 'image' }>

/** How long a frame posted to the host may go unanswered before the next is posted anyway (a page that holds, a host
 *  that has nothing to draw yet): the host keeps the latest itself. */
const STALE_MS = 1500
/**
 * How long a host may leave what it was sent unanswered before the studio lets it go: past the pages' hold timeout
 * and its grace (35 s), after which a working host has said which page failed. A host that says nothing that long is
 * frozen: an effect page that never yields freezes its renderer process, and every host and page of the preview
 * shares that one process (sandboxed frames of one site), so no host's timers can fire. The studio itself runs in
 * another process and stays responsive.
 */
export const HOST_HANG_MS = 45_000
/**
 * After a frozen host: every host is taken down at once and put back this much later. Chrome ends a renderer once no
 * frame is left in it, and gives a frame made while it lives to that same (frozen) process, so the hosts must be gone
 * together first; a frame whose page never yields takes Chrome about 10 s to let go of (measured in the dev app:
 * 10.3 s), and the process lives that long. The frozen host stays down (its clip shows without effects, with a badge)
 * until an effect page changes; the others come back in a fresh process. One that comes back into a process still
 * frozen never loads, and is not blamed: it takes the hosts down again (HOST_HANG_MS later).
 */
export const HOST_RESTART_MS = 15_000

// Frozen hosts: `restarts` counts them (every host comes back afresh); `down` while hosts may not mount.
let restarts = 0
let down = false
let upTimer: ReturnType<typeof setTimeout> | null = null
const restartListeners = new Set<() => void>()
const tellRestart = () => {
  for (const l of [...restartListeners]) l()
}
function onRestart(l: () => void): () => void {
  restartListeners.add(l)
  return () => restartListeners.delete(l)
}
/** The restart state as one value: how many restarts, and whether hosts are down now. */
const restartState = (): string => `${restarts}:${down ? 'down' : 'up'}`
/** A host was found frozen: every host goes down now and comes back after HOST_RESTART_MS. */
function restartHosts(): void {
  restarts++
  down = true
  if (upTimer) clearTimeout(upTimer)
  upTimer = setTimeout(() => {
    upTimer = null
    down = false
    tellRestart()
  }, HOST_RESTART_MS)
  tellRestart()
}

/**
 * The item ids whose effect hosts are mounted: the clips under the playhead first, then those on standby (nearest
 * first), each once, at most `MAX_EFFECT_HOSTS` (each host holds a WebGL2 context, and a free-form page may hold one).
 */
export function pickEffectHosts(onScreen: readonly string[], standby: readonly string[]): string[] {
  const out: string[] = []
  for (const id of [...onScreen, ...standby]) if (out.length < MAX_EFFECT_HOSTS && !out.includes(id)) out.push(id)
  return out
}

const enc = encodeURIComponent

/**
 * An effect page's URL for the host: at its own project path under the media route with the token in the path, so a
 * folder effect's files resolve inside it. A folder effect loads at its folder with the trailing slash (the core
 * serves its `index.html` there); `version` makes a page written again a new URL.
 */
export function effectPageUrl(path: string, mt: string, version?: string): string {
  const folder = !path.endsWith('.html')
  const rel = path.split('/').map(enc).join('/')
  return `${window.location.origin}/media/__ovs__/${enc(mt)}/${rel}${folder ? '/' : ''}?effect=1${version ? `&v=${enc(version)}` : ''}`
}

/** A project file's URL under /media with the media token, whole (the host's iframe has its own, opaque, origin). */
const fileUrl = (path: string, mt: string): string => `${window.location.origin}/media/${path.split('/').map(enc).join('/')}?mt=${enc(mt)}`

// ---- the project's effects, as `GET /api/effects` lists them (their headers: settings and titles) -------------------

/** A project effect as the catalog lists it (its header's title, settings and Korean words; `error` for a header the
 *  core could not read). */
export type EffectCard = { use: string; path?: string; title: string; settings: SettingSpec[]; ko?: { title?: string }; error?: string }
type Cards = Map<string, EffectCard>

let cardsRead: { key: string; cards: Cards | null; wait: Promise<Cards> } | null = null
let cardsGen = 0
const cardsListeners = new Set<() => void>()
let listening = false
/** Forgets the cards read and any restart under way (tests: each starts with none). */
export function resetEffectCards(): void {
  cardsRead = null
  if (upTimer) clearTimeout(upTimer)
  upTimer = null
  down = false
}
function onCards(l: () => void): () => void {
  if (!listening) {
    listening = true
    // The effects to choose from changed (written, copied in, kept): their headers may have too.
    window.addEventListener(EFFECTS_EVENT, () => {
      cardsGen++
      for (const f of [...cardsListeners]) f()
    })
  }
  cardsListeners.add(l)
  return () => cardsListeners.delete(l)
}
function readCards(key: string): Promise<Cards> {
  if (cardsRead?.key === key) return cardsRead.wait
  const entry: { key: string; cards: Cards | null; wait: Promise<Cards> } = {
    key,
    cards: null,
    wait: api
      .get<{ project?: EffectCard[] }>('/api/effects')
      .then((r) => new Map((r?.project ?? []).map((c) => [c.path ?? c.use, c] as const)))
      .catch(() => new Map<string, EffectCard>()),
  }
  void entry.wait.then((c) => (entry.cards = c))
  cardsRead = entry
  return entry.wait
}

/** The open project's effect cards by path, read once for every frame and again when an effect changes; null until read. */
export function useEffectCards(): Cards | null {
  const dir = useStudio((s) => s.dir)
  const versions = useStudio((s) => s.effectVersions)
  const gen = useSyncExternalStore(onCards, () => cardsGen)
  const key = JSON.stringify([dir, versions, gen])
  const [cards, setCards] = useState<Cards | null>(() => (cardsRead?.key === key ? cardsRead.cards : null))
  useEffect(() => {
    let live = true
    void readCards(key).then((c) => live && setCards(c))
    return () => {
      live = false
    }
  }, [key])
  return cards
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
  /** The transport's rate (0 paused). */
  rate: number
  /** On standby: loaded and drawn at the frame it shows first, not shown. */
  hidden?: boolean
  /** The clip's own element (<video> or <img>), whose pictures bitmap mode posts. */
  mediaEl?: HTMLVideoElement | HTMLImageElement | null
  /** Whether the frame shows the clip (drawn, not failed, not on standby): the clip's own element hides meanwhile. */
  onShown?: (itemId: string, shown: boolean) => void
}

/**
 * A clip's effect host. The host is mounted afresh when what it runs changes (the effects, their settings' kinds, a
 * page written again, where the picture comes from, whether it grades); settings, keys and the clock go per frame.
 */
export function EffectFrame(props: EffectFrameProps) {
  const { layer, mt, W, H, fps } = props
  const cards = useEffectCards()
  const versions = useStudio((s) => s.effectVersions)
  const lang = useStudio((s) => s.lang)
  const m = useT()
  // A host found frozen stays down until an effect page changes (the agent rewrote the page that never yields); every
  // other host comes back afresh after the restart pause.
  const versionsKey = JSON.stringify(versions)
  const seen = useRef(versionsKey)
  seen.current = versionsKey
  const restart = useSyncExternalStore(onRestart, restartState)
  const [hungAt, setHungAt] = useState<string | null>(null)
  const onHung = useCallback((loaded: boolean) => {
    // Only a host that loaded and then stopped answering is the frozen one; one that never loaded came into a
    // process that was frozen already.
    if (loaded) setHungAt(seen.current)
    restartHosts()
  }, [])
  useEffect(() => {
    if (hungAt !== null && hungAt !== versionsKey) setHungAt(null)
  }, [versionsKey, hungAt])
  const pages = layer.pages ?? []
  const source = layer.effectSource ?? { kind: 'bitmap' as const }
  // The asset's own proxy loads under its made height, as the clip's element does: a proxy made again is a new URL.
  const fresh = layer.type === 'video' && source.kind === 'video' && source.path === layer.path && layer.version ? `&v=${enc(layer.version)}` : ''
  const sourceUrl = source.kind === 'video' ? fileUrl(source.path, mt) + fresh : null
  const titles = pages.map((p) => {
    const c = cards?.get(p.effect)
    return (lang === 'ko' && c?.ko?.title) || c?.title || p.effect.split('/').pop() || p.effect
  })
  const badge = (text: string, title?: string) =>
    props.hidden ? null : (
      <span className={title ? 'mask-badge' : 'mask-badge sweep'} role="status" title={title} style={{ zIndex: layer.z }}>
        {text}
      </span>
    )
  if (hungAt !== null) return badge(m.preview.effectsUnavailable, m.preview.effectHung)
  if (!cards || restart.endsWith('down')) return badge(m.preview.loadingEffect)
  const init: HostInit = {
    type: 'ovs:host-init',
    config: {
      w: W,
      h: H,
      fps,
      input: source.kind,
      effects: pages.map((p) => ({ url: effectPageUrl(p.effect, mt, versions[p.effect]), specs: cards.get(p.effect)?.settings ?? [] })),
      ...(layer.graded ? { grade: { frag: gradeFrag } } : {}),
    },
    ...(sourceUrl ? { source: { url: sourceUrl } } : {}),
  }
  const key = JSON.stringify([init.config.w, init.config.h, fps, init.config.input, init.config.effects, !!layer.graded, sourceUrl, restart])
  return <HostFrame key={key} {...props} init={init} titles={titles} onHung={onHung} />
}

type Clock = { t: number; wall: number; rate: number; paused: boolean }

const pictureReady = (el: HTMLVideoElement | HTMLImageElement): boolean =>
  el instanceof HTMLVideoElement ? el.readyState >= 2 && el.videoWidth > 0 : el.complete && el.naturalWidth > 0

function HostFrame({ init, titles, layer, mt, W, H, stageW, fps, rate, hidden = false, mediaEl = null, onShown, onHung }: EffectFrameProps & { init: HostInit; titles: string[]; onHung: (loaded: boolean) => void }) {
  const m = useT()
  const ref = useRef<HTMLIFrameElement>(null)
  const ready = useRef(false)
  /** The timer of the frame waiting for the host's answer, null when none waits. */
  const inflight = useRef<ReturnType<typeof setTimeout> | null>(null)
  /** The values last posted. */
  const sent = useRef<string | null>(null)
  /** The host video's clock as the studio has steered it (its time while paused; while playing, from when it was set). */
  const clock = useRef<Clock>({ t: 0, wall: 0, rate: 1, paused: true })
  /** The frames posted since the last seek: a drawn frame of one of them says where the video is now (one drawn before
   *  the seek landed says where it was). */
  const sinceSeek = useRef(new Set<number>())
  /** Pictures of the clip's element: `gen` counts new ones, `sent` the one posted last (-1 none yet). */
  const pic = useRef({ gen: 0, sent: -1 })
  const alive = useRef(true)
  /** When the oldest message the host has not answered since its last answer was posted (Date.now()), or null. */
  const unanswered = useRef<number | null>(null)
  const hangTimer = useRef<ReturnType<typeof setTimeout> | null>(null)
  /** Its document loaded (a host that never does was put into a frozen process). */
  const loaded = useRef(false)
  const [drawn, setDrawn] = useState(false)
  const [failed, setFailed] = useState(false)
  const [picture, setPicture] = useState<Picture | null>(null)
  const [error, setError] = useState<{ effect: number | null; message: string } | null>(null)
  const latest = useRef({ layer, rate, hidden, mediaEl })
  latest.current = { layer, rate, hidden, mediaEl }

  const settle = () => {
    if (inflight.current) clearTimeout(inflight.current)
    inflight.current = null
  }
  /** Something was posted: unless an older message still waits, the host has HOST_HANG_MS to answer. */
  const posted = () => {
    if (unanswered.current !== null) return
    unanswered.current = Date.now()
    const check = () => {
      hangTimer.current = null
      const since = unanswered.current
      if (since === null || !alive.current) return
      const left = since + HOST_HANG_MS - Date.now()
      if (left > 0) hangTimer.current = setTimeout(check, left)
      else {
        // Frozen: every host goes down (and the frozen process with them); this one stays down if it is the frozen one.
        settle()
        onHung(loaded.current)
      }
    }
    if (hangTimer.current) clearTimeout(hangTimer.current)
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
    if (!win || !ready.current || !alive.current) return
    const { layer: l, rate: r, hidden: off, mediaEl: el } = latest.current
    const playing = r > 0 && !off
    const grade = l.graded ? gradeUniforms(l.values) : undefined
    const meta = { frame: l.clipFrame, time: l.clipFrame / fps, sourceFrame: l.sourceFrame, props: l.pageProps ?? [] }
    const key = JSON.stringify([meta.frame, meta.sourceFrame, meta.props, grade && [grade.uExposure, grade.uContrast, grade.uSaturation, grade.uTemperature, grade.uVibrance, [...grade.uWashColor], [...grade.uWashAmount], grade.uWashes]])
    const post = (extra: Partial<HostFrame>, transfer: Transferable[] = []) => {
      posted()
      if (extra.clock?.seek !== undefined) sinceSeek.current = new Set()
      sinceSeek.current.add(meta.frame)
      win.postMessage({ type: 'ovs:host-frame', ...meta, ...(grade ? { grade } : {}), ...extra } satisfies HostFrame, '*', transfer)
    }

    if (init.config.input === 'video') {
      const t = effectTiming(l, fps)
      if (!t) return
      const c = clock.current
      const now = performance.now()
      const cur = c.paused ? c.t : c.t + ((now - c.wall) / 1000) * c.rate
      const step = mediaStep(
        { currentTime: cur, paused: c.paused },
        { at: t.at, play: t.play, fps, rate: playing ? r : 0, layerRate: l.type === 'video' ? l.rate : 1, wavBacked: l.type === 'video' && !!l.speed?.wav, stepped: t.stepped },
      )
      const seek = step.seekTo !== null ? { seek: step.seekTo } : {}
      if (playing) {
        if (key === sent.current && step.seekTo === null && step.run === null && step.playbackRate === c.rate) return
        post({ clock: { ...seek, rate: step.playbackRate, play: true } })
        clock.current = { t: step.seekTo ?? cur, wall: now, rate: step.playbackRate, paused: false }
        sent.current = key
        settle()
        return
      }
      if (inflight.current) return
      if (key === sent.current && step.seekTo === null && step.run === null) return
      post({ clock: { ...seek, rate: 1, play: false } })
      clock.current = { t: step.seekTo ?? cur, wall: now, rate: 1, paused: true }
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
    // A video being seeked brings its new frame with `seeked`.
    if (el instanceof HTMLVideoElement && el.seeking) return
    sent.current = key
    wait()
    if (!fresh) return post({})
    p.sent = p.gen
    createImageBitmap(el!, { premultiplyAlpha: 'none' }).then(
      (bitmap) => {
        if (!alive.current || ref.current?.contentWindow !== win) return bitmap.close()
        post({ bitmap }, [bitmap])
      },
      () => {
        // No picture to take (the element lost it): asked again with its next one.
        p.sent = -1
        sent.current = null
        settle()
      },
    )
  }

  // New pictures of the clip's element (bitmap mode): loaded, seeked, and each frame a playing video shows.
  useEffect(() => {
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

  // The host's answers: only from its own window (a page inside it, or anyone else, is not the host).
  useEffect(() => {
    const onMsg = (e: MessageEvent) => {
      const win = ref.current?.contentWindow
      if (!win || e.source !== win) return
      const d = e.data as HostToStudio | null
      if (!d || typeof d !== 'object') return
      unanswered.current = null
      if (d.type === 'ovs:host-ready') {
        ready.current = true
      } else if (d.type === 'ovs:host-drawn') {
        settle()
        setDrawn(true)
        setFailed(false)
        const w = d.picture?.w
        const h = d.picture?.h
        if (typeof w === 'number' && typeof h === 'number' && w > 0 && h > 0) setPicture((old) => (old && old.w === w && old.h === h ? old : { w, h }))
        // Where the host's video really is (it may have started late or stalled): the clock goes from there, so a
        // video that has drifted is seeked again by the same rule as the clip's own element.
        if (typeof d.mediaTime === 'number' && Number.isFinite(d.mediaTime) && sinceSeek.current.has(d.frame)) {
          clock.current = { ...clock.current, t: d.mediaTime, wall: performance.now() }
        }
      } else if (d.type === 'ovs:host-error') {
        const message = typeof d.message === 'string' ? d.message : ''
        const effect = typeof d.effect === 'number' ? d.effect : null
        setError({ effect, message })
        // The host itself failed (no WebGL, its config, the clip's video): the clip shows without effects until the
        // host draws again. A failing effect passes its input through: the frame keeps showing.
        if (effect === null) {
          setFailed(true)
          settle()
        }
      } else return
      pump.current()
    }
    window.addEventListener('message', onMsg)
    return () => window.removeEventListener('message', onMsg)
  }, [])

  useEffect(() => {
    alive.current = true
    // The host owes its page load, then its ready: a frozen process never loads it.
    posted()
    return () => {
      alive.current = false
      settle()
      if (hangTimer.current) clearTimeout(hangTimer.current)
    }
  }, [])
  useEffect(() => pump.current())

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
  const { box, inner } = placeStyle({ ...v, cropLeft: cl, cropRight: cr, cropTop: ct, cropBottom: cb }, layer, { w: W, h: H }, W, H)
  const style: CSSProperties = { ...box, zIndex: layer.z, pointerEvents: 'none', ...(shown ? {} : { visibility: 'hidden' as const }) }
  const k = stageW / W
  let badge: { text: string; title?: string; sweep?: boolean } | null = null
  if (!hidden) {
    if (error) badge = { text: error.effect === null ? m.preview.effectsUnavailable : m.preview.effectFailed(titles[error.effect] ?? ''), title: error.message }
    else if (!drawn) badge = { text: m.preview.loadingEffect, sweep: true }
  }
  return (
    <>
      <div style={style} data-testid={`effect-${layer.itemId}`} {...(hidden ? { 'data-standby': 'true' } : {})}>
        <div style={inner}>
          <iframe
            ref={ref}
            title={titles.join(', ')}
            src={`/media/effect-host?mt=${enc(mt)}`}
            sandbox="allow-scripts"
            onLoad={() => {
              // A fresh host document: it takes the config, answers ready, then frames.
              loaded.current = true
              ready.current = false
              sent.current = null
              clock.current = { t: 0, wall: 0, rate: 1, paused: true }
              sinceSeek.current = new Set()
              pic.current.sent = -1
              settle()
              // Loaded: the clock for an answer starts again with the config.
              unanswered.current = null
              posted()
              ref.current?.contentWindow?.postMessage(init, '*')
            }}
            // colorScheme: as a scene frame's, so the see-through host is not painted opaque over the stage.
            style={{ border: 0, background: 'transparent', colorScheme: 'normal', display: 'block', width: W, height: H, transform: `scale(${k || 1})`, transformOrigin: '0 0' }}
          />
        </div>
      </div>
      {badge && (
        <span className={badge.sweep ? 'mask-badge sweep' : 'mask-badge'} role="status" title={badge.title} style={{ zIndex: layer.z }}>
          {badge.text}
        </span>
      )}
    </>
  )
}

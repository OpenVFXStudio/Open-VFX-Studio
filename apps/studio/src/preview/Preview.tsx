// Live preview: stacks DOM layers for the frame under the playhead (proxy <video>s, scene iframes, captions),
// plays/pauses with the store playhead as the clock, and hosts the draw-and-comment overlay.
// It is a preview, not the render: the final export may differ (spec).
import { useCallback, useEffect, useMemo, useRef, useState, useSyncExternalStore, type CSSProperties, type KeyboardEvent } from 'react'
import { api, ApiError, assetUrl, getMediaToken } from '../api'
import { useT } from '../i18n'
import { formats } from '../i18n/format'
import { useStudio } from '../store'
import { useGraded } from '../colour/live'
import { Overlay } from './Overlay'
import { OnPicture } from './OnPicture'
import { noteSize, useHand, usePartsOf, withHand } from './inHand'
import { BeforeBadge, LEAVE_FULL, SafeAreas, Switch, useFullScreenEnds, ViewerHead } from './ViewerHead'
import { FullLine } from './FullLine'
import { clampPan, fitZoom, plainLooks, useViewer, zoomTo, type Pan } from './viewer'
import { SPEEDS, usePreviewPrefs } from './prefs'
import { useVoiceTake } from '../voice/useVoiceTake'
import { voiceTake } from '../voice/taking'
import { stopVoice } from '../voice/take'
import { VoiceButton } from '../voice/VoiceButton'
import { VoiceOverPicture } from '../voice/VoiceOverPicture'
import './onePicture'
import { endPart, partSpan, usePart } from './part'
import { FoundBox, SubjectPicker } from './SubjectPicker'
import { ControlEditor } from './ControlEditor'
import { AdjustmentLayer } from './Adjustment'
import { CaptionLayer } from '../words/CaptionLayer'
import { useDraft, withDraft } from '../words/draft'
import { TextOnPicture } from '../words/TextOnPicture'
import { BlurEditor } from './BlurEditor'
import { fitted, useShapeMask } from './shapes'
import { CutTools } from '../cut/CutTools'
import { FollowPoint } from '../track/FollowPoint'
import { ReframePoint } from '../track/ReframePoint'
import { useCut } from '../cut/state'
import { GradedMedia } from './GradedMedia'
import { cutProgress, isCutKind } from '@ovs/project/cuts'
import { channelGain } from '@ovs/project/levels'
import { useFollowDucking } from '../sound/ducking'
import { useSmoothMade } from '../smooth/made'
import { useLiveSound } from '../sound/live'
import { useChannels } from './channels'
import { dropSound, IDENTITY, playSound, restAudio, silence } from './soundGraph'
import { cutGroups, CutStage, Placed } from './CutStage'
import { Badge, EffectFrame, effectContexts, pickEffectHosts, useEffectHostState, type EffectLayer } from './EffectFrame'
import { sceneLabel } from '../timeline/draw'
import { cutLayers, cutsAhead, effectStandby, followLinked, framesPast, layersAt, madeMedia, MEDIA_RATE_MAX, MEDIA_RATE_MIN, madeMediaChanged, maskedReady, maskRequest, mediaStep, mediaTiming, onMadeMedia, placeStyle, sceneStandby, sequenceEnd, shownPicture, shownTime, speedKey, speedReady, speedRequest, steadyRequest, transportClock, videoClocks, videosLoading, type Clock, type Picture, type PlayerLayer } from './player'
import { advance, hands, LEAD_SEC, loopIn, nearLoop, playFrom, startWaiting, swapTwins, useTwins, type Hand } from './transport'
import { onEveryTick, windowHidden } from './ticker'
import { useSizeQuery } from '../timeline/frame'
import { playSpan, toggleLoop } from '../timeline/marks'
import { command, tooltip, withKey, type CommandId } from '../timeline/commands'
import { dialogOpen } from '../ui/dialogKeys'
import { inField } from '../ui/field'
import { letGo } from '../ui/letGo'
import { Video } from '../ui/Video'
import { wheelZoom } from '../ui/wheel'
import { fileShown, useSource } from '../source/shown'
import { sourceKey, toggleSource } from '../source/act'
import { SourceViewer } from '../source/SourceViewer'
import { useOrbBeside } from '../workspace/orbRoom'
import { useWorkspace } from '../workspace/state'
import '../styles/viewer.css'
import { timeCode } from '../timeline/time'

const MAX_RATE = 8

/** A project file served under /media with the media token. */
const mediaUrl = (path: string, mt: string): string => `/media/${path.split('/').map(encodeURIComponent).join('/')}?mt=${encodeURIComponent(mt)}`

/** Placement of a layer from its values at the frame (as the render places it): the box, and the flipped element
 *  inside it that holds the media (the box crops it after the flip). */
function boxStyle(l: PlayerLayer, W: number, H: number, media: Picture | null = null): { box: CSSProperties; inner: CSSProperties } {
  const { box, inner } = placeStyle(l.values, l, shownPicture(l.picture, media), W, H)
  return { box: { ...box, zIndex: l.z, pointerEvents: 'none' }, inner }
}


/** The masked preview proxy of a masked layer: its project path once made (asks the core, then checks again; the
 *  paths made are kept in the player model's `maskedReady`). The core starts a job at every question it has no file
 *  and no running job for: one that failed twice is `failed`, and not asked for again until the clip is changed. */
function useMaskedPath(layer: PlayerLayer | null): { path: string | null; making: boolean; failed: boolean } {
  const q = layer ? maskRequest(layer) : ''
  const [path, setPath] = useState<string | null>(() => (q ? (maskedReady.get(q) ?? null) : null))
  const [failed, setFailed] = useState(false)
  useEffect(() => {
    setFailed(false)
    if (!q) return
    if (maskedReady.has(q)) {
      setPath(maskedReady.get(q)!)
      return
    }
    setPath(null)
    let live = true
    let timer: ReturnType<typeof setTimeout> | undefined
    const jobs = new Set<string>()
    const ask = () =>
      api
        .get<{ state: string; path: string; job?: string }>(`/api/vfx/preview?${q}`)
        .then((r) => {
          if (!live) return
          if (r.state === 'ready') {
            maskedReady.set(q, r.path)
            madeMediaChanged()
            setPath(r.path)
            return
          }
          // Another job than before: the one before ended with no file.
          if (r.job) jobs.add(r.job)
          if (jobs.size > 2) setFailed(true)
          else timer = setTimeout(ask, 1000)
        })
        // The core said no: this stays so until the clip is changed. No answer at all: asked again.
        .catch((e) => {
          if (live && !(e instanceof ApiError)) timer = setTimeout(ask, 2000)
        })
    void ask()
    return () => {
      live = false
      if (timer) clearTimeout(timer)
    }
  }, [q])
  return { path, making: !!q && !path && !failed, failed }
}

/** Forgets the speed media made (tests: each starts with none). */
export function resetSpeedMedia(): void {
  speedReady.clear()
}

type SpeedMedia = { path: string | null; state: 'none' | 'making' | 'ready' | 'unavailable' }

/**
 * A clip's speed media (`/api/speed/*`, Task 11): a reversed clip's reversed proxy or a clip's speed WAV. Asks the
 * core, then again each second while it is being made; stops when the clip leaves the screen or is edited (a new
 * request). `unavailable` (no H.264 encoder, a picture with transparency, a failed job, a refused request): the
 * preview does without it. `retry`: the file did not load (pruned since): forget it and ask again. A new `again` asks once
 * more and plays what is there meanwhile.
 */
export function useSpeedMedia(request: string | null, version = '', again = 0): SpeedMedia & { retry: () => void } {
  const key = request ? speedKey(request, version) : ''
  const known = (): SpeedMedia => {
    if (!key) return { path: null, state: 'none' }
    const path = speedReady.get(key)
    return path ? { path, state: 'ready' } : { path: null, state: 'making' }
  }
  const [media, setMedia] = useState<SpeedMedia>(known)
  const [attempt, setAttempt] = useState(0)
  const asked = useRef(again)
  useEffect(() => {
    const anew = asked.current !== again
    asked.current = again
    const now = known()
    setMedia((m) => (m.path === now.path && m.state === now.state ? m : now))
    if (!request || (speedReady.has(key) && !anew)) return
    let live = true
    let timer: ReturnType<typeof setTimeout> | undefined
    // The job seen making it: another one in its place means that one failed (the core cannot make it).
    let job: string | undefined
    // Unavailable is asked again only when the clip comes back on screen (or is edited): it is not kept.
    const without = () => live && setMedia({ path: null, state: 'unavailable' })
    const ask = () =>
      api
        .get<{ state: string; path?: string; job?: string }>(request)
        .then((r) => {
          if (!live) return
          if (r.state === 'ready' && r.path) {
            speedReady.set(key, r.path)
            madeMediaChanged()
            setMedia({ path: r.path, state: 'ready' })
          } else if (r.state === 'making') {
            if (job && r.job && r.job !== job) return without()
            job = r.job ?? job
            timer = setTimeout(ask, 1000)
          } else without()
        })
        .catch(without)
    void ask()
    return () => {
      live = false
      if (timer) clearTimeout(timer)
    }
    // `key` holds the request and the version.
  }, [key, attempt, again])
  const retry = useCallback(() => {
    speedReady.delete(key)
    madeMediaChanged()
    setAttempt((a) => a + 1)
  }, [key])
  return { ...media, retry }
}

/** How long Play waits for a video that is still loading. */
const PICTURE_WAIT_MS = 2000

/** A loaded picture's own size (a video's after autorotation), or null when it has none yet. */
const sizeOf = (w: number, h: number): Picture | null => (w > 0 && h > 0 ? { w, h } : null)

/**
 * One <video>/<audio>. `at`: the second of its file to show at the playhead (the layer's `mediaSec`, less a masked
 * proxy's shift, or a reversed clip's source second); `play`: the same before it is rounded to a frame, which playing
 * media is kept to. `clock`: how its time is source time (a linked copy follows its original's). `stepped`: it never
 * plays, it is seeked to the frame under the playhead on every frame (a reversed clip with no reversed proxy).
 */
function Media({ layer, url, at, play = at, frame, fps, rate, clock = { base: 0, sign: 1 }, stepped = false, parked = false, onError, onSize, onElement }: { layer: Extract<PlayerLayer, { type: 'video' | 'audio' }>; url: string; at: number; play?: number; /** The playhead the layer was worked out at. */ frame: number; fps: number; rate: number; clock?: Clock; stepped?: boolean; /** It waits for a cut or for the start of a loop (transport.ts): paused, silent, nobody's clock. */ parked?: boolean; /** The file did not load. */ onError?: () => void; /** The video's size once its metadata loads. */ onSize?: (p: Picture | null) => void; /** The element, for the clip's effect frame (null when it goes); a stable function. */ onElement?: OnElement }) {
  const ref = useRef<HTMLVideoElement & HTMLAudioElement>(null)
  /** The rate nudge it plays with (`mediaStep`), 1 for none. */
  const nudge = useRef(1)
  useEffect(() => {
    const el = ref.current
    if (!onElement || !el || layer.type !== 'video') return
    onElement(layer.itemId, el)
    return () => onElement(layer.itemId, null)
  }, [onElement, layer.itemId, layer.type])
  // Rendered again when they change: an element that no audio context carries is told here (soundGraph.ts).
  usePreviewPrefs((s) => s.volume)
  usePreviewPrefs((s) => s.muted || s.hushed)
  // A sound the core has made is stereo, as the render reads it; a file of one channel is a little quieter there than a browser plays it.
  const spread = channelGain(useChannels(layer.type === 'audio' && layer.speedSound && !layer.meanwhile ? null : layer.assetId))
  useEffect(() => {
    const el = ref.current
    return () => {
      // Off the page for good, not only moved on it or its effects run again.
      if (!el || el.isConnected) return
      dropSound(el)
      letGo(el)
    }
  }, [])
  useEffect(() => {
    const el = ref.current
    if (!el || layer.type !== 'video' || parked) return
    videoClocks.set(layer.itemId, { el, clock: { base: clock.base, sign: clock.sign } })
    return () => {
      if (videoClocks.get(layer.itemId)?.el === el) videoClocks.delete(layer.itemId)
    }
  }, [layer.itemId, layer.type, clock.base, clock.sign, parked])
  // A clip whose sound is off (a Subject-on-top copy) plays muted: the sound comes once, from the original. A ramp or a
  // reversed clip plays muted too: its sound is its speed WAV.
  const quiet = layer.type === 'video' && (!layer.hasAudio || !!layer.silent || !!layer.speed?.wav || !!layer.made)
  // The clip's own volume and what the mixer does to it, as in the render.
  const setSound = (el: HTMLMediaElement, off: boolean, playing = false) =>
    off ? silence(el) : playSound(el, { gain: layer.volume * spread, mix: layer.mix ?? IDENTITY, track: layer.track }, playing, playing && !el.paused)
  // When a loop starts again, the waiting element plays at once, before the render that shows it (transport.ts).
  const started = useRef(false)
  const hand = useRef<Hand>({ item: '', parked: false, start: () => undefined, stop: () => undefined })
  Object.assign(hand.current, {
    item: layer.itemId,
    parked,
    start: (r: number) => {
      const el = ref.current
      if (!el || started.current || stepped || r * layer.rate > MEDIA_RATE_MAX) return
      started.current = true
      setSound(el, quiet, true)
      el.preservesPitch = true
      el.playbackRate = Math.max(MEDIA_RATE_MIN, r * layer.rate)
      void Promise.resolve(el.play?.()).catch(() => undefined)
    },
    stop: () => {
      const el = ref.current
      if (!el) return
      started.current = false
      el.pause?.()
      setSound(el, true)
    },
  })
  useEffect(() => {
    const h = hand.current
    hands.add(h)
    return () => void hands.delete(h)
  }, [])
  useEffect(() => {
    const el = ref.current
    if (!el) return
    if (parked && started.current) return
    started.current = false
    // The player model's clock: seek, rate (nudged to keep up), play or pause (`mediaStep`, shared with the effect
    // frame), kept to where the transport's clock is.
    const step = mediaStep(
      { currentTime: el.currentTime, paused: el.paused, nudge: nudge.current },
      { at, play, past: rate > 0 ? framesPast(frame) : 0, fps, rate, layerRate: layer.rate, wavBacked: layer.type === 'video' && (!!layer.speed?.wav || !!layer.made), stepped },
    )
    nudge.current = step.nudge
    const playing = rate > 0 && !stepped && !step.scrub
    // Above 16x the picture steps without sound.
    setSound(el, quiet || parked || step.scrub, playing)
    if (step.seekTo !== null) el.currentTime = step.seekTo
    // A linked copy (Subject on top) keeps to the picture shown of its original while playing, within half a frame:
    // both show the same source time (a copy has its original's time map), each through its own clock.
    const orig = playing && layer.type === 'video' && layer.linkedTo ? shownTime(layer.linkedTo) : undefined
    if (orig !== undefined) {
      const t = followLinked(clock.base + clock.sign * el.currentTime, orig, fps)
      if (t !== null) el.currentTime = (t - clock.base) / clock.sign
    }
    // Speed changes the tempo, never the pitch.
    el.preservesPitch = true
    el.playbackRate = step.playbackRate
    if (step.run === 'play') void Promise.resolve(el.play?.()).catch(() => undefined)
    else if (step.run === 'pause') el.pause?.()
  })
  if (layer.type === 'audio') return <audio ref={ref} src={url} preload="auto" onError={onError} />
  return <video ref={ref} src={url} preload="auto" playsInline onError={onError} onLoadedMetadata={(e) => onSize?.(sizeOf(e.currentTarget.videoWidth, e.currentTarget.videoHeight))} style={{ width: '100%', height: '100%', objectFit: 'contain' }} />
}

/** Tells the preview a clip's own element (its effect frame's pictures, in bitmap mode); null when it goes. */
type OnElement = (itemId: string, el: HTMLVideoElement | HTMLImageElement | null) => void
/** A clip whose effect frame is mounted: whether the frame shows it (its own picture hides then) and where its element
 *  goes. */
type EffectSlot = { shown: boolean; onElement: OnElement }
/** A clip's own box while its effect frame shows it: still there (sound, clock, a linked copy's sync, the pictures a
 *  bitmap host takes), not seen. */
const UNSEEN: CSSProperties = { opacity: 0 }

/** How long a frame of a scene may take before an error its page had is said to be the reason. */
const STUCK_MS = 3000

/** How long the playhead must rest after going back before a forward-only scene page is opened again. */
const BACK_SETTLE_MS = 150

/**
 * One scene iframe. Sandboxed WITHOUT allow-same-origin (R26) so scene code cannot reach the studio's JS or API
 * token; the only channel is postMessage to the bridge in the scene page: ovs:seek -> ovs:seeked. At most one
 * seek is in flight; when it settles the latest wanted frame is sent (latest wins while playing).
 * An HTML scene that OVS seeks itself only moves forward (its JS state cannot run backwards): its reply says
 * forwardOnly, and going back opens the page again before seeking (motion graphics 2).
 * A frame that cannot be drawn is said on the picture, with what the page said went wrong (ovs:trouble); so is what an
 * export would fail with (`stops`), even when the picture came.
 */
function SceneFrame({ layer, hidden, version, mt, W, H, stageW, badges }: { layer: Extract<PlayerLayer, { type: 'scene' }>; hidden?: boolean; version?: string; mt: string; W: number; H: number; stageW: number; badges: HTMLElement | null }) {
  const m = useT()
  const [failed, setFailed] = useState<string | null>(null)
  const trouble = useRef<string | null>(null)
  const stops = useRef(false)
  const late = useRef<{ id?: ReturnType<typeof setTimeout>; over: boolean }>({ over: false })
  useEffect(() => () => clearTimeout(late.current.id), [])
  const ref = useRef<HTMLIFrameElement>(null)
  const loaded = useRef(false)
  const inflight = useRef(false)
  const sent = useRef<{ frame: number; props: string } | null>(null)
  const forwardOnly = useRef(false)
  const furthest = useRef(-1)
  const [reloads, setReloads] = useState(0)
  const backTimer = useRef<{ frame: number; id: ReturnType<typeof setTimeout> } | null>(null)
  useEffect(() => () => {
    if (backTimer.current) clearTimeout(backTimer.current.id)
  }, [])
  usePartsOf(ref, layer.itemId)
  const wanted = useRef({ frame: layer.sceneFrame, props: JSON.stringify(layer.props) })
  wanted.current = { frame: layer.sceneFrame, props: JSON.stringify(layer.props) }

  const pump = () => {
    const win = ref.current?.contentWindow
    if (!win || !loaded.current || inflight.current) return
    const w = wanted.current
    if (sent.current && sent.current.frame === w.frame && sent.current.props === w.props) return
    if (forwardOnly.current && w.frame < furthest.current) {
      // Going back: open the page again once the steps back stop (BACK_SETTLE_MS after the last), not for each.
      if (backTimer.current?.frame === w.frame) return
      if (backTimer.current) clearTimeout(backTimer.current.id)
      backTimer.current = {
        frame: w.frame,
        id: setTimeout(() => {
          backTimer.current = null
          if (!forwardOnly.current || wanted.current.frame >= furthest.current) return pump()
          loaded.current = false
          setReloads((r) => r + 1)
        }, BACK_SETTLE_MS),
      }
      return
    }
    if (backTimer.current) {
      clearTimeout(backTimer.current.id)
      backTimer.current = null
    }
    const propsChanged = sent.current?.props !== w.props
    inflight.current = true
    sent.current = w
    furthest.current = Math.max(furthest.current, w.frame)
    clearTimeout(late.current.id)
    late.current = {
      over: false,
      id: setTimeout(() => {
        late.current.over = true
        if (trouble.current) setFailed(trouble.current)
      }, STUCK_MS),
    }
    win.postMessage({ type: 'ovs:seek', id: layer.itemId, frame: w.frame, ...(propsChanged ? { props: layer.props } : {}) }, '*')
  }
  useEffect(() => {
    const onMsg = (e: MessageEvent) => {
      const d = e.data as { type?: string; id?: string; forwardOnly?: boolean; error?: string | null; stops?: boolean } | null
      if (e.source !== ref.current?.contentWindow) return
      if (d?.type === 'ovs:trouble' && d.error) {
        const why = String(d.error).slice(0, 500)
        trouble.current = d.stops && !stops.current ? why : (trouble.current ?? why)
        stops.current ||= d.stops === true
        if (stops.current || late.current.over) setFailed(trouble.current)
      }
      if (d?.type !== 'ovs:seeked') return
      clearTimeout(late.current.id)
      late.current = { over: false }
      setFailed(d.error ? [String(d.error).slice(0, 500), trouble.current].filter(Boolean).join('\n') : stops.current ? trouble.current : null)
      forwardOnly.current = d.forwardOnly === true
      inflight.current = false
      pump()
    }
    window.addEventListener('message', onMsg)
    return () => window.removeEventListener('message', onMsg)
  })
  useEffect(pump)

  // C2: the page mounts with the project fps/size (server side), this item's duration and its props at load time.
  // Later prop edits go through setProps, so the iframe does not reload for them.
  const initialProps = useRef(JSON.stringify(layer.props))
  const propsQuery = initialProps.current.length <= 8192 ? `&props=${encodeURIComponent(initialProps.current)}` : ''
  // At the scene's own path, the media token in the path: a folder scene's relative files resolve inside it.
  const path = layer.src.split('/').map(encodeURIComponent).join('/')
  const size = useSizeQuery()
  const src = `/media/__ovs__/${encodeURIComponent(mt)}/${path}?scene=1&duration=${layer.duration}${size}${propsQuery}${version ? `&v=${encodeURIComponent(version)}` : ''}${reloads ? `&r=${reloads}` : ''}`
  // Another page: what the last one said is over.
  useEffect(() => {
    trouble.current = null
    stops.current = false
    setFailed(null)
  }, [src])
  // The box is the whole frame on the stage (its scale is in the box's transform): the W×H page is drawn to fit it.
  const k = stageW / W
  const { box, inner } = boxStyle(layer, W, H)
  const shapes = useShapeMask(layer, { w: W, h: H })
  return (
    <>
      {failed && !hidden && (
        <Badge text={m.preview.sceneFailed(sceneLabel(layer))} title={failed} z={layer.z} into={badges}>
          <button type="button" onClick={() => useStudio.getState().askAgent(m.preview.sceneFixText(layer.src, failed))}>
            {m.collection.fix}
          </button>
        </Badge>
      )}
      <div style={{ ...box, ...shapes.style, ...(hidden ? { visibility: 'hidden' as const } : {}) }} data-testid={`scene-${layer.itemId}`}>
        {shapes.svg}
        <div style={inner}>
          <iframe
            ref={ref}
            title={`scene ${layer.src}`}
            src={src}
            sandbox="allow-scripts"
            onLoad={() => {
              loaded.current = true
              inflight.current = false
              sent.current = null
              forwardOnly.current = false
              furthest.current = -1
              pump()
            }}
            // colorScheme: the scene page is light; a frame whose scheme differs from its page is painted opaque (white).
            style={{ border: 0, background: 'transparent', colorScheme: 'normal', width: W, height: H, transform: `scale(${k || 1})`, transformOrigin: '0 0' }}
          />
        </div>
      </div>
    </>
  )
}

/**
 * A video layer; a masked one plays its masked preview proxy (made by the core) once it is ready. A reversed clip
 * plays its reversed proxy forward once the core has made it; until then, when it cannot be made, and always when it
 * is masked or steadied (those files run forward), it shows the frame under the playhead.
 */
function VideoLayer({ layer, mt, W, H, frame, fps, rate, effect, parked }: { layer: Extract<PlayerLayer, { type: 'video' }>; mt: string; W: number; H: number; frame: number; fps: number; rate: number; effect?: EffectSlot; parked?: boolean }) {
  const m = useT()
  const graded = useGraded(layer)
  // A steadied clip plays its steadied file (masked as it is); until that is made, as it was filmed.
  const steadied = useSpeedMedia(steadyRequest(layer), layer.steady?.version)
  const { path, making, failed } = useMaskedPath(steadied.path ? null : layer)
  const reverse = layer.speed?.reverse ? layer.speed : null
  const smoothed = useSpeedMedia(layer.speed?.smooth?.request ?? null, layer.speed?.smooth?.version, useSmoothMade((s) => s.n))
  const smooth = layer.speed?.smooth?.file?.path
  const proxy = useSpeedMedia(reverse && !smooth && !layer.mask && !layer.steady ? speedRequest(layer) : null, reverse?.version)
  const reversed = proxy.path
  const file = smooth ?? steadied.path ?? reversed ?? path
  const url = file ? mediaUrl(file, mt) : assetUrl(layer.assetId, layer.variant, mt) + (layer.version ? `&v=${encodeURIComponent(layer.version)}` : '')
  // Where its element is kept, by the file it plays (the player model's rule, shared with the effect host's video).
  const { at, play, clock, stepped } = mediaTiming(layer, smooth ? 'smooth' : steadied.path ? 'steadied' : reversed ? 'reversed' : path ? 'masked' : 'asset', fps)
  // The size the video plays at (autorotated): a phone video's asset keeps its coded size, turned the other way.
  const [media, setMedia] = useState<Picture | null>(null)
  useEffect(() => noteSize(layer.itemId, media), [layer.itemId, media])
  const { box: place, inner } = boxStyle(layer, W, H, media)
  const shapes = useShapeMask(layer, fitted(shownPicture(layer.picture, media), W, H))
  const box = { ...place, ...shapes.style }
  // While its key's colour is picked the clip shows as it is.
  const uncut = useCut((s) => s.tool?.kind === 'pick' && !s.tool.for && s.tool.item === layer.itemId)
  return (
    <div style={parked ? { ...box, visibility: 'hidden' } : effect?.shown ? { ...box, ...UNSEEN } : box} data-parked={parked || undefined} data-item={parked ? undefined : layer.itemId}>
      {shapes.svg}
      {/* Always this box, graded or not: a first colour edit keeps the same <video> (no reload). The effect frame
          grades a clip it shows itself. */}
      <GradedMedia style={inner} enabled={graded && !effect?.shown} values={layer.values} chroma={uncut || effect?.shown ? undefined : layer.chroma} source={url} id={layer.itemId}>
        <Media layer={layer} url={url} at={at} play={play} frame={frame} fps={fps} rate={rate} clock={clock} stepped={stepped} parked={parked} onError={smooth ? smoothed.retry : steadied.path ? steadied.retry : reversed ? proxy.retry : undefined} onSize={setMedia} onElement={effect?.onElement} />
      </GradedMedia>
      {making && <span className="mask-badge sweep">{m.preview.preparingMask}</span>}
      {failed && <span className="mask-badge">{m.preview.maskFailed}</span>}
      {steadied.state === 'making' && !making && <span className="mask-badge sweep">{m.track.steady.preparing}</span>}
      {steadied.state === 'unavailable' && <span className="mask-badge" title={m.track.steady.shownUnsteadyWhy}>{m.track.steady.shownUnsteady}</span>}
      {/* A reversed clip shows the frame under the playhead until its reversed proxy is made: say so meanwhile. */}
      {proxy.state === 'making' && <span className="mask-badge sweep">{m.preview.preparingReverse}</span>}
    </div>
  )
}

/** A sound layer: the clip's own file, or the sound the core has made for it: a ramp's or a reversed clip's (nothing
 *  until then), a clip's with its tone (without the tone until then). */
function AudioLayer({ layer, mt, frame, fps, rate, parked }: { layer: Extract<PlayerLayer, { type: 'audio' }>; mt: string; frame: number; fps: number; rate: number; parked?: boolean }) {
  const sound = useSpeedMedia(speedRequest(layer), layer.speedSound?.version)
  const wav = layer.meanwhile ? null : sound.path
  if (layer.speedSound && !wav && layer.meanwhile !== 'own') return null
  return <Media layer={layer} url={wav ? mediaUrl(wav, mt) : assetUrl(layer.assetId, layer.variant, mt)} at={layer.mediaSec} play={layer.playSec} frame={frame} fps={fps} rate={rate} parked={parked} onError={wav ? sound.retry : undefined} />
}

/**
 * A blur item: a box over the picture at its place in the stack whose backdrop is blurred (CSS blur, its strength as
 * the radius) or pixelated (an SVG mosaic: one sample per block, blocks `strength` project pixels wide). A preview:
 * the render's gblur and pixelize differ a little.
 */
function BlurLayer({ layer, W, stageW }: { layer: Extract<PlayerLayer, { type: 'blur' }>; W: number; stageW: number }) {
  const k = stageW > 0 ? stageW / W : 1
  const b = layer.bounds
  const id = `ovs-pixelate-${layer.itemId}`
  const block = Math.max(2, Math.round(layer.strength * k))
  const half = block / 2
  const style: CSSProperties = {
    position: 'absolute',
    left: `${b.x * 100}%`,
    top: `${b.y * 100}%`,
    width: `${b.w * 100}%`,
    height: `${b.h * 100}%`,
    zIndex: layer.z,
    pointerEvents: 'none',
    backdropFilter: layer.effect === 'blur' ? `blur(${Math.max(0.5, layer.strength * k)}px)` : `url(#${id})`,
  }
  return (
    <div style={style} data-testid={`blur-${layer.itemId}`}>
      {layer.effect === 'pixelate' && (
        <svg width="0" height="0" aria-hidden="true" style={{ position: 'absolute' }}>
          <filter id={id} x="0" y="0" width="100%" height="100%">
            <feFlood x={half - 1} y={half - 1} width="2" height="2" />
            <feComposite width={block} height={block} />
            <feTile result="dots" />
            <feComposite in="SourceGraphic" in2="dots" operator="in" />
            <feMorphology operator="dilate" radius={half} />
          </filter>
        </svg>
      )}
    </div>
  )
}

/** An image layer; a masked one shows its masked preview (a one-second transparent video made by the core). */
function ImageLayer({ layer, mt, W, H, effect, parked }: { layer: Extract<PlayerLayer, { type: 'image' }>; mt: string; W: number; H: number; effect?: EffectSlot; parked?: boolean }) {
  const m = useT()
  const graded = useGraded(layer)
  const { path, making, failed } = useMaskedPath(layer)
  const wrap = useRef<HTMLDivElement>(null)
  const onElement = effect?.onElement
  // Its picture element (the image, or its masked preview), for its effect frame.
  useEffect(() => {
    const el = wrap.current?.querySelector('video, img') as HTMLVideoElement | HTMLImageElement | null
    if (!onElement || !el) return
    onElement(layer.itemId, el)
    return () => onElement(layer.itemId, null)
  }, [onElement, layer.itemId, path])
  // The size the picture shows at (an image's orientation applied): the asset may hold it the other way round.
  const [media, setMedia] = useState<Picture | null>(null)
  useEffect(() => noteSize(layer.itemId, media), [layer.itemId, media])
  const { box: place, inner } = boxStyle(layer, W, H, media)
  const shapes = useShapeMask(layer, fitted(shownPicture(layer.picture, media), W, H))
  const box = { ...place, ...shapes.style }
  const uncut = useCut((s) => s.tool?.kind === 'pick' && !s.tool.for && s.tool.item === layer.itemId)
  const url = path ? mediaUrl(path, mt) : assetUrl(layer.assetId, layer.variant, mt)
  return (
    <div ref={wrap} data-item={parked ? undefined : layer.itemId} data-parked={parked || undefined} style={parked ? { ...box, visibility: 'hidden' } : effect?.shown ? { ...box, ...UNSEEN } : box}>
      {shapes.svg}
      {/* Always this box, graded or not: a first colour edit keeps the same element (no reload). */}
      <GradedMedia style={inner} enabled={graded && !effect?.shown} values={layer.values} chroma={uncut || effect?.shown ? undefined : layer.chroma} source={url} id={layer.itemId}>
        {path ? (
          <Video src={url} muted playsInline preload="auto" onLoadedMetadata={(e) => setMedia(sizeOf(e.currentTarget.videoWidth, e.currentTarget.videoHeight))} style={{ width: '100%', height: '100%', objectFit: 'contain' }} />
        ) : (
          <img src={url} alt="" onLoad={(e) => setMedia(sizeOf(e.currentTarget.naturalWidth, e.currentTarget.naturalHeight))} style={{ width: '100%', height: '100%', objectFit: 'contain' }} />
        )}
      </GradedMedia>
      {making && <span className="mask-badge sweep">{m.preview.preparingMask}</span>}
      {failed && <span className="mask-badge">{m.preview.maskFailed}</span>}
    </div>
  )
}

type SceneLayer = Extract<PlayerLayer, { type: 'scene' }>
/** How long after playback ends the audio context rests (soundGraph.ts): the meters have fallen by then. */
const AUDIO_REST_MS = 2000

/** What waits at a loop's start (transport.ts). */
type ParkedLayer = Extract<PlayerLayer, { type: 'video' | 'audio' | 'scene' }>
const keyOf = (l: PlayerLayer): string => `${l.itemId}${l.type === 'audio' ? ':sound' : ''}`

/** How long the playhead must rest, while nothing plays, before the clips after the next cuts are made ready: not for
 *  every place it is dragged over. */
const REST_MS = 300
function useAtRest(playhead: number, playing: boolean): boolean {
  const [at, setAt] = useState(-1)
  useEffect(() => {
    if (playing) return
    const t = setTimeout(() => setAt(playhead), REST_MS)
    return () => clearTimeout(t)
  }, [playhead, playing])
  return playing || at === playhead
}

export function Preview() {
  const project = useStudio((s) => s.project)
  // The control editor is its own tool over the picture: the review tools step aside while it is open.
  const editing = useStudio((s) => s.controlEdit !== null)
  // Select subject takes the picture's clicks: the review tools step aside while it is open.
  const picking = useStudio((s) => s.vfxPick !== null)
  const asEdited = useLiveSound(useStudio((s) => s.sequences))
  const before = useViewer((v) => v.before)
  const sequences = before ? plainLooks(asEdited) : asEdited
  const currentSequence = useStudio((s) => s.currentSequence)
  const playhead = useStudio((s) => s.playhead)
  const sceneVersions = useStudio((s) => s.sceneVersions)
  const hasProject = !!project
  // What is being typed into a text of the picture (words/).
  const draft = useDraft((s) => s.on)
  const [mt, setMt] = useState<string | null>(null)
  const [rate, setRate] = useState(0)
  const [stageW, setStageW] = useState(0)
  const stage = useRef<HTMLDivElement>(null)
  const area = useRef<HTMLDivElement>(null)
  const { safe, zoom, pan, full } = useViewer()
  // A file of the project is shown in place of the timeline (source/): that waits, loaded, behind it.
  const source = useSource((s) => s.asset !== null)
  const inspectorOpen = useWorkspace((s) => s.inspectorOpen)
  useFullScreenEnds()
  const bar = useOrbBeside<HTMLDivElement>(`${full} ${hasProject}`)
  const pos = useRef(playhead)
  const m = useT()

  useEffect(() => {
    if (hasProject) void getMediaToken().then(setMt).catch(() => undefined)
  }, [hasProject])

  useEffect(() => {
    const el = stage.current
    if (!el || typeof ResizeObserver === 'undefined') return
    const ro = new ResizeObserver(() => setStageW(el.clientWidth))
    ro.observe(el)
    setStageW(el.clientWidth)
    return () => ro.disconnect()
  }, [hasProject])

  const W0 = project?.width ?? 1
  const H0 = project?.height ?? 1
  /** To a zoom, about a point given from the viewer's middle (left out: the middle itself). */
  const goToZoom = useCallback(
    (to: number | ((from: number) => number), at: Pan = { x: 0, y: 0 }) => {
      const box = area.current
      if (!box) return
      const v = useViewer.getState()
      const room = { w: box.clientWidth, h: box.clientHeight }
      const dpr = window.devicePixelRatio || 1
      const from = v.zoom ?? (fitZoom(room, W0, H0) || 1) * dpr
      const next = zoomTo({ zoom: from, pan: v.pan }, typeof to === 'number' ? to : to(from), at, room, W0 / dpr, H0 / dpr)
      useViewer.setState(next)
    },
    [W0, H0],
  )
  // Ctrl+wheel zooms the picture where the pointer is, a plain wheel moves it once it is larger than the viewer, and so
  // does the middle button. Needs a non-passive listener.
  useEffect(() => {
    const box = area.current
    if (!box) return
    const move = (x: number, y: number) => {
      const { zoom, pan } = useViewer.getState()
      const dpr = window.devicePixelRatio || 1
      if (zoom !== null) useViewer.setState({ pan: clampPan({ x: pan.x + x, y: pan.y + y }, zoom, { w: box.clientWidth, h: box.clientHeight }, W0 / dpr, H0 / dpr) })
    }
    const onWheel = (e: WheelEvent) => {
      const zoomed = useViewer.getState().zoom !== null
      const zoom = wheelZoom(e)
      if (zoom === null && (!zoomed || (e.target as Element | null)?.closest?.('.comment-form'))) return
      e.preventDefault()
      if (zoom === null) return e.shiftKey ? move(-e.deltaY, 0) : move(-e.deltaX, -e.deltaY)
      const r = box.getBoundingClientRect()
      goToZoom((z) => z * Math.exp(-zoom * 0.002), { x: e.clientX - r.left - r.width / 2, y: e.clientY - r.top - r.height / 2 })
    }
    const onDown = (e: PointerEvent) => {
      if (e.button !== 1 || useViewer.getState().zoom === null) return
      e.preventDefault()
      e.stopPropagation()
      box.setPointerCapture?.(e.pointerId)
      let last = e
      const onMove = (n: PointerEvent) => {
        move(n.clientX - last.clientX, n.clientY - last.clientY)
        last = n
      }
      const end = () => {
        box.removeEventListener('pointermove', onMove)
        box.removeEventListener('pointerup', end)
        box.removeEventListener('pointercancel', end)
      }
      box.addEventListener('pointermove', onMove)
      box.addEventListener('pointerup', end)
      box.addEventListener('pointercancel', end)
    }
    box.addEventListener('wheel', onWheel, { passive: false })
    box.addEventListener('pointerdown', onDown, true)
    // A smaller viewer: the picture's edge comes back with it.
    const ro = typeof ResizeObserver === 'undefined' ? null : new ResizeObserver(() => move(0, 0))
    ro?.observe(box)
    return () => {
      box.removeEventListener('wheel', onWheel)
      box.removeEventListener('pointerdown', onDown, true)
      ro?.disconnect()
    }
  }, [hasProject, W0, H0, goToZoom])

  // Made media (a masked or reversed proxy that became ready) changes where an effect frame reads its picture.
  const made = useSyncExternalStore(onMadeMedia, madeMedia)
  // `made` is read through the maps layersAt looks in.
  const ducking = useFollowDucking()
  const still = useMemo(() => layersAt(playhead, { project, sequences, currentSequence, ducking }), [playhead, project, sequences, currentSequence, made, ducking])
  // What is dragged on the picture is where the hand has it.
  const hand = useHand((s) => s.drag)
  const layers = useMemo(() => withHand(still, hand, playhead), [still, hand, playhead])
  const cuts = useMemo(() => cutGroups(layers, playhead), [layers, playhead])
  // Effect frames (clips with page effects) on screen and on standby, within the context budget, in one list in a
  // fixed order as scenes are: a frame keeps its iframe when it comes on screen.
  const onScreenFx = useMemo(() => layers.filter((l): l is EffectLayer => (l.type === 'video' || l.type === 'image') && !!l.pages), [layers])
  const standbyFx = useMemo(() => effectStandby(playhead, { project, sequences, currentSequence }) as EffectLayer[], [playhead, project, sequences, currentSequence, made])
  // What the effects' pages turned out to be (free-form ones count toward the WebGL context budget), and restarts.
  const fxState = useEffectHostState()
  const effectVersions = useStudio((s) => s.effectVersions)
  const [badges, setBadges] = useState<HTMLDivElement | null>(null)
  const { effects, overBudget } = useMemo(() => {
    const pagesOf = new Map([...onScreenFx, ...standbyFx].map((l) => [l.itemId, l.pages ?? []] as const))
    const ids = pickEffectHosts(onScreenFx.map((l) => l.itemId), standbyFx.map((l) => l.itemId), (id) => effectContexts(pagesOf.get(id) ?? [], effectVersions))
    const on = onScreenFx.filter((l) => ids.includes(l.itemId)).map((l) => ({ l, hidden: false }))
    const off = standbyFx.filter((l) => ids.includes(l.itemId) && !on.some((o) => o.l.itemId === l.itemId)).map((l) => ({ l, hidden: true }))
    // Clips on screen left out by the budget show their plain picture, and say why.
    const overBudget = onScreenFx.filter((l) => !ids.includes(l.itemId))
    return { effects: [...on, ...off].sort((a, b) => (a.l.itemId < b.l.itemId ? -1 : a.l.itemId > b.l.itemId ? 1 : 0)), overBudget }
    // fxState: the page forms learnt change the budget.
  }, [onScreenFx, standbyFx, effectVersions, fxState])
  const [fxEls, setFxEls] = useState<Record<string, HTMLVideoElement | HTMLImageElement>>({})
  const [fxShown, setFxShown] = useState<Record<string, boolean>>({})
  const onFxElement = useCallback<OnElement>((id, el) => {
    setFxEls((old) => {
      if (el ? old[id] === el : !(id in old)) return old
      const next = { ...old }
      if (el) next[id] = el
      else delete next[id]
      return next
    })
  }, [])
  const onFxShown = useCallback((id: string, shown: boolean) => {
    setFxShown((old) => (!!old[id] === shown ? old : { ...old, [id]: shown }))
  }, [])
  const slotOf = (id: string): EffectSlot | undefined => (effects.some((e) => !e.hidden && e.l.itemId === id) ? { shown: !!fxShown[id], onElement: onFxElement } : undefined)
  const end = useMemo(() => sequenceEnd(sequences.get(currentSequence ?? '')), [sequences, currentSequence])
  const fps = project?.fps ?? 30
  // Near the end of a loop, its first frame's sound, videos and scenes wait in elements of their own (transport.ts).
  const range = useStudio((s) => s.range)
  /** What a list plays on its own (part.ts): neither the range nor the loop counts. */
  const part = usePart((s) => s.part)
  // A voice being recorded plays straight on: no loop, no end.
  const taking = useStudio((s) => voiceTake(s) !== null)
  const loop = useStudio((s) => s.loop) && !taking && !part
  const second = useTwins((s) => s.second)
  const span = useMemo(() => (part ? partSpan(part, end) : playSpan(range, end)), [part, range, end])
  const near = loop && nearLoop(playhead, rate, span, end, fps)
  const parked = useMemo(
    () => (near ? layersAt(span.from, { project, sequences, currentSequence, ducking }).filter((l): l is ParkedLayer => l.type === 'video' || l.type === 'audio' || l.type === 'scene') : []),
    [near, span.from, project, sequences, currentSequence, made, ducking],
  )
  /** The items that have one waiting. */
  const waiting = useRef<readonly string[]>([])
  waiting.current = [...new Set(parked.map((l) => l.itemId))]
  // What comes after the next cuts waits too, paused on its first frame, in the element it will play in: a clip that only
  // begins to load at its cut leaves the picture black and the sound out for a few frames. Backwards nothing waits.
  const rested = useAtRest(playhead, rate !== 0)
  const readied = useRef<readonly number[]>([])
  const ahead = editing || rate < 0 ? [] : cutsAhead(playhead, Math.max(1, rate), taking ? Infinity : end > 0 && playhead < span.to ? span.to : end, { project, sequences, currentSequence })
  readied.current = rested ? ahead : ahead.filter((f) => readied.current.includes(f))
  const cutFrames = readied.current.join()
  const coming = useMemo(() => {
    const seen = new Set<string>()
    // An item that begins twice (its second part after the transition) has one element.
    return cutFrames.split(',').filter(Boolean).flatMap((f) => cutLayers(Number(f), { project, sequences, currentSequence, ducking }).flatMap((l) => (seen.has(keyOf(l)) ? [] : (seen.add(keyOf(l)), [{ l, from: Number(f) }]))))
  }, [cutFrames, project, sequences, currentSequence, made, ducking])
  /** An item's two elements keep their own keys: which one plays changes, not the elements. */
  const twin = (id: string, isParked: boolean) => (!!second[id] !== isParked ? '~2' : '')
  const keyed = (l: PlayerLayer, isParked: boolean) => `${keyOf(l)}${l.type === 'video' || l.type === 'audio' ? twin(l.itemId, isParked) : ''}`
  const shownKeys = new Set(layers.map(keyOf))
  const atCuts = coming.filter(({ l }) => !shownKeys.has(keyOf(l)) && !waiting.current.includes(l.itemId))
  const cutsNow = useRef(atCuts)
  cutsNow.current = atCuts
  // By key, so elements never move on the page (z-index stacks them). `from`: it waits, for this frame.
  const played = [
    ...layers.map((l) => ({ l, from: null as number | null, key: keyed(l, false) })),
    ...parked.filter((l) => l.type !== 'scene').map((l) => ({ l, from: span.from, key: keyed(l, true) })),
    ...atCuts.map(({ l, from }) => ({ l, from, key: keyed(l, false) })),
  ].sort((a, b) => (a.key < b.key ? -1 : a.key > b.key ? 1 : 0))
  // The core drops the masked previews of another rate (project_settings.rs); the names are the same.
  useEffect(() => () => maskedReady.clear(), [fps])
  /** Pages are laid out once, for a size and a rate: another one is a fresh page. */
  const madeAt = `:${W0}x${H0}@${fps}`
  // Scene frames on screen and on standby (loaded, hidden) in one list in a fixed order: an iframe that moves in the
  // page reloads, so a scene keeps its place when it comes on screen. Stacking is by z-index.
  const scenes = useMemo(() => {
    // A new write of its file is a new frame (fresh page, fresh seek state).
    const keyed = (l: SceneLayer, hidden: boolean, isParked = false) => ({ l, hidden, key: `${l.itemId}:${sceneVersions[l.src] ?? ''}${twin(l.itemId, isParked)}${madeAt}` })
    const on = layers.filter((l): l is SceneLayer => l.type === 'scene').map((l) => keyed(l, false))
    const wait = parked.filter((l): l is SceneLayer => l.type === 'scene').map((l) => keyed(l, true, true))
    const off = sceneStandby(playhead, { project, sequences, currentSequence })
      .filter((l) => !wait.some((w) => w.l.itemId === l.itemId))
      .map((l) => keyed(l, true))
    return [...on, ...wait, ...off].sort((a, b) => (a.key < b.key ? -1 : a.key > b.key ? 1 : 0))
  }, [layers, parked, second, playhead, project, sequences, currentSequence, sceneVersions, madeAt])

  // Playback clock: the playhead advances in real time; J/K/L change the rate (negative = reverse, silent).
  // The media clock reads where the transport is (`framesPast`): the playhead with the fraction of a frame it drops.
  useEffect(() => {
    if (Math.floor(pos.current) !== playhead) pos.current = playhead
    transportClock.pos = pos.current
  }, [playhead])
  useEffect(() => {
    useStudio.setState({ playing: rate !== 0 })
    return () => useStudio.setState({ playing: false })
  }, [rate])
  const voice = useVoiceTake({ rate, setRate, pos, fps })
  /** Play was pressed and the picture is still on its way: the clock waits for it, and so does all that plays. */
  const [held, setHeld] = useState(false)
  const running = held ? 0 : rate
  const pressed = rate !== 0
  useEffect(() => {
    if (!pressed || voiceTake(useStudio.getState()) !== null || !videosLoading()) return
    setHeld(true)
    const until = performance.now() + PICTURE_WAIT_MS
    const go = () => {
      end()
      setHeld(false)
    }
    const end = onEveryTick((now) => {
      if (now >= until || !videosLoading()) go()
    })
    return go
  }, [pressed])
  /** The transport runs for a part, and stops when it is taken away. */
  const playingPart = useRef(false)
  useEffect(() => {
    if (rate !== 0) return
    const t = setTimeout(restAudio, AUDIO_REST_MS)
    return () => clearTimeout(t)
  }, [rate])
  useEffect(() => restAudio, [])
  useEffect(() => {
    if (rate === 0 || held) return
    let last = performance.now()
    voice.began()
    /** Calls off the early start of what waits at the loop's start. */
    let early: ((back: boolean) => void) | null = null
    /** The same of what waits for the cut at `at`. */
    let cutting: { at: number; end(back: boolean): void } | null = null
    const tick = (now: number) => {
      // (The render that ends this may be a frame away.)
      if (fileShown()) return
      // A frame's timestamp is when it began, which can be just before `last`: never run the clock backwards.
      const by = (Math.max(0, now - last) / 1000) * fps * rate
      last = Math.max(last, now)
      const st = useStudio.getState()
      const { range } = st
      const taking = voiceTake(st) !== null
      let { part } = usePart.getState()
      // The playhead was put elsewhere: from there on it is the timeline that plays.
      if (part && (pos.current < part.from || pos.current >= part.to)) {
        playingPart.current = false
        endPart()
        part = null
      }
      const loop = st.loop && !taking && !part
      const span = part ? partSpan(part, end) : playSpan(range, end)
      const to = taking ? advance(pos.current, by, { from: 0, to: 0 }, 0, false) : advance(pos.current, by, span, end, loop)
      pos.current = to.pos
      if (to.stop) {
        useStudio.getState().setPlayhead(pos.current)
        // Not once more before the render that ends this.
        endTicks()
        setRate(0)
        return
      }
      // In the same render as the playhead's move, what waited at the loop's start takes over.
      if (to.wrapped && rate > 0) {
        early?.(false)
        early = null
        swapTwins(waiting.current, rate)
      }
      // It is started a little before, so its sound comes in as the old one stops.
      const left = loop ? loopIn(pos.current, rate, span, end, fps) : Infinity
      if (early && left > 2 * LEAD_SEC) {
        early(true)
        early = null
      }
      // (A hidden window's timers are late: there the beat before does it.)
      const lead = windowHidden() ? 0 : left - LEAD_SEC
      if (!early && left < (lead ? 2 : 1.5) * LEAD_SEC) early = startWaiting(() => waiting.current, rate, lead)
      // So is what waits for a cut: its sound comes in at the cut, and its picture runs.
      const next = rate > 0 ? cutsNow.current.find((c) => c.from > pos.current)?.from : undefined
      const cutIn = next === undefined ? Infinity : (next - pos.current) / (fps * rate)
      if (cutting && (cutting.at !== next || cutIn > 2 * LEAD_SEC)) {
        // At the cut they play on; anywhere else the cut does not come after all.
        cutting.end(cutting.at > pos.current)
        cutting = null
      }
      const cutLead = windowHidden() ? 0 : cutIn - LEAD_SEC
      if (!cutting && next !== undefined && cutIn < (cutLead ? 2 : 1.5) * LEAD_SEC) cutting = { at: next, end: startWaiting(() => cutsNow.current.flatMap((c) => (c.from === next ? [c.l.itemId] : [])), rate, cutLead) }
      // Before the playhead moves: the media of the frame it moves to is kept to this.
      transportClock.pos = pos.current
      // The store refuses everybody else's moves meanwhile.
      if (taking) useStudio.setState({ playhead: Math.floor(pos.current) })
      else useStudio.getState().setPlayhead(Math.floor(pos.current))
    }
    const endTicks = onEveryTick(tick)
    return () => {
      endTicks()
      early?.(true)
      cutting?.end(true)
    }
  }, [rate, held, fps, end])

  // A list's part begins, in place of the one before it, or is taken away.
  useEffect(() => {
    if (!part) {
      if (playingPart.current) setRate(0)
      playingPart.current = false
      return
    }
    if (locked() || voiceTake(useStudio.getState())) return endPart()
    playingPart.current = true
    pos.current = part.from
    useStudio.getState().setPlayhead(part.from)
    setRate(usePreviewPrefs.getState().speed)
  }, [part])
  useEffect(() => {
    if (rate !== 0) return
    playingPart.current = false
    endPart()
  }, [rate])

  // The control editor shows one still picture: opening it pauses, and while it is open playback is locked (the
  // store refuses playhead moves too). A refused action says why next to the transport.
  useEffect(() => {
    if (editing || source) setRate(0)
  }, [editing, source])
  // Playback ends with the timeline (or the project) it was on. A voice being recorded keeps its own (store.ts).
  const projectId = project?.id
  useEffect(() => {
    if (!voiceTake(useStudio.getState())) setRate(0)
  }, [currentSequence, projectId])
  const locked = () => {
    if (!useStudio.getState().controlEdit) return false
    useStudio.setState({ playLockHint: Date.now() })
    return true
  }
  /** Goes to where playing forward starts: the in point from outside the range, the beginning from the end. */
  const toStart = () => {
    const from = playFrom(playhead, playSpan(useStudio.getState().range, end))
    if (from === playhead) return
    pos.current = from
    useStudio.getState().setPlayhead(from)
  }
  /** Play/pause. */
  const toggle = () => {
    if (stopVoice()) return
    if (fileShown()) return toggleSource()
    if (locked()) return setRate(0)
    if (rate !== 0) return setRate(0)
    toStart()
    setRate(usePreviewPrefs.getState().speed)
  }
  const step = (d: number) => {
    if (locked() || voiceTake(useStudio.getState())) return
    setRate(0)
    useStudio.getState().setPlayhead(playhead + d)
  }
  /** What played as the line of full screen was taken in the hand: it goes on once that is let go. */
  const heldRate = useRef(0)
  const holdLine = (inHand: boolean) => {
    if (inHand) heldRate.current = rate
    setRate(inHand ? 0 : heldRate.current)
  }
  // Space plays and pauses from anywhere in the studio (handled on the window below), except while typing.
  const toggleRef = useRef(toggle)
  toggleRef.current = toggle
  useEffect(() => {
    const onSpace = (e: globalThis.KeyboardEvent) => {
      if (e.key !== ' ' || e.defaultPrevented || e.ctrlKey || e.metaKey || e.altKey || dialogOpen()) return
      const t = e.target
      // A slider has no use for Space.
      if (inField(t) && !(t instanceof HTMLInputElement && t.type === 'range')) return
      // Also on a focused button: no click of that button, one toggle.
      e.preventDefault()
      toggleRef.current()
    }
    window.addEventListener('keydown', onSpace)
    return () => window.removeEventListener('keydown', onSpace)
  }, [])
  const onKey = (e: KeyboardEvent) => {
    if (inField(e.target)) return
    // Ctrl+L and the like are other commands (timeline/commands.ts).
    if (e.ctrlKey || e.metaKey || e.altKey) return
    if (fileShown()) return void (sourceKey(e) && e.preventDefault())
    const k = e.key.toLowerCase()
    if (['j', 'k', 'l'].includes(k) && locked()) return e.preventDefault()
    if (k === 'k') setRate(0)
    else if (k === 'l') {
      if (rate === 0) toStart()
      setRate(rate > 0 ? Math.min(rate * 2, MAX_RATE) : 1)
    }
    else if (k === 'j') setRate(rate < 0 ? Math.max(rate * 2, -MAX_RATE) : -1)
    else if (e.key === 'ArrowLeft') step(e.shiftKey ? -10 : -1)
    else if (e.key === 'ArrowRight') step(e.shiftKey ? 10 : 1)
    else return
    e.preventDefault()
  }

  if (!project) return <p className="muted">{m.preview.noProject}</p>
  const { width: W, height: H } = project
  return (
    <div className={`preview-root${full ? ' full' : ''}${source ? ' has-source' : ''}`} data-testid="preview" tabIndex={0} onKeyDown={onKey}>
      <ViewerHead tools={!editing && !picking} inspector={inspectorOpen} onZoom={goToZoom} />
      <div ref={area} className="preview-area">
        <div ref={stage} data-testid="preview-stage" className="stage" style={{ aspectRatio: `${W} / ${H}`, ...(zoom === null ? { width: `min(100cqw, calc(100cqh * ${W / H}))` } : { width: (W * zoom) / (window.devicePixelRatio || 1), translate: `${pan.x}px ${pan.y}px` }) }}>
          {/* Every layer in an element of its own (Placed), so one can go into a transition and back. */}
          <CutStage groups={cuts.groups} stageW={stageW} stageH={(stageW * H) / W}>
          {mt &&
            played.map(({ l: kept, from, key }) => {
              const parked = from !== null
              const own = withDraft(kept, draft)
              // The second picture of a transition page comes in as a dissolve until its page has drawn it.
              const waits = own.cut?.side === 'to' && !isCutKind(own.cut.kind) && (own.type === 'video' || own.type === 'image') && !fxShown[own.itemId]
              const l = waits ? { ...own, values: { ...own.values, opacity: own.values.opacity * cutProgress(own.cut!, playhead) } } : own
              const at = parked ? { frame: from, rate: 0, parked } : { frame: playhead, rate: running }
              const layer = () => { switch (l.type) {
                case 'video':
                  return <VideoLayer layer={l} mt={mt} W={W} H={H} fps={fps} {...at} effect={parked ? undefined : slotOf(l.itemId)} />
                case 'audio':
                  // Its own key: a ramp's or a reversed clip's WAV plays beside its video, under the same item id.
                  return <AudioLayer layer={l} mt={mt} fps={fps} {...at} />
                case 'image':
                  return <ImageLayer layer={l} mt={mt} W={W} H={H} parked={parked} effect={parked ? undefined : slotOf(l.itemId)} />
                case 'scene':
                  return null // below, with the scenes on standby
                case 'caption':
                  return <CaptionLayer id={l.itemId} text={l.text} look={l.look} spoken={l.spoken} z={l.z} W={W} H={H} stageW={stageW} at={l.values} />
                case 'blur':
                  return <BlurLayer layer={l} W={W} stageW={stageW} />
                case 'adjustment':
                  return <AdjustmentLayer layer={l} W={W} H={H} />
              } }
              return l.type === 'scene' ? null : <Placed key={key} at={parked ? undefined : cuts.sideOf.get(kept)}>{layer()}</Placed>
            })}
          {mt &&
            scenes.map(({ l, hidden, key }) => (
              <Placed key={key} at={cuts.sideOf.get(l)}>
                <SceneFrame layer={withDraft(l, draft)} hidden={hidden} version={sceneVersions[l.src]} mt={mt} W={W} H={H} stageW={stageW} badges={badges} />
              </Placed>
            ))}
          {mt &&
            effects.map(({ l, hidden }) => (
              <Placed key={`${l.itemId}${madeAt}`} at={cuts.sideOf.get(l)}>
                <EffectFrame layer={l} mt={mt} W={W} H={H} stageW={stageW} frame={playhead} fps={fps} rate={hidden ? 0 : running} hidden={hidden} mediaEl={hidden ? null : (fxEls[l.itemId] ?? null)} onShown={onFxShown} badges={badges} />
              </Placed>
            ))}
          </CutStage>
          {/* The scenes' and effect frames' badges, one list so several clips' badges never cover each other. */}
          <div ref={setBadges} className="effect-badges" />
          {overBudget.map((l) => (
            <Badge key={`budget:${l.itemId}`} text={m.preview.effectsOverBudget} z={l.z} into={badges} />
          ))}
          {safe && <SafeAreas />}
          <Overlay />
          <OnPicture layers={layers} />
          <FoundBox />
          {!editing && <BlurEditor />}
          <TextOnPicture onOpen={() => setRate(0)} />
          <CutTools />
          <FollowPoint />
          <SubjectPicker />
          <ControlEditor />
        </div>
        <BeforeBadge />
        <ReframePoint />
        <VoiceOverPicture />
      </div>
      {full && !taking && (
        <FullLine at={playhead} end={end} fps={fps} range={range} markers={sequences.get(currentSequence ?? '')?.markers ?? []} onGo={(f) => useStudio.getState().setPlayhead(f)} onHold={holdLine} />
      )}
      <div ref={bar} className="transport">
        <div className="transport-time">
          <span data-testid="timecode" className="timecode">{timeCode(playhead, fps)}</span>
          <span className="timecode-total">/ {timeCode(end, fps)}</span>
          <LockHint />
        </div>
        <div role="group" aria-label={m.preview.playback} className="transport-group">
          <Go id="rangeIn" d="M9 5H6v14h3M11 12h8" extra />
          <Go id="prevCut" d="M6 6v12M18 6l-8 6 8 6z" />
          <button className="icon step" aria-label={m.preview.previousFrame} title={withKey(m.preview.previousFrame, 'arrowleft')} onClick={() => step(-1)}>
            <Icon d="M15 6l-7 6 7 6" />
          </button>
          <button
            data-testid="btn-play"
            className="icon play"
            aria-label={rate === 0 ? m.preview.play : m.preview.pause}
            title={withKey(rate === 0 ? m.preview.play : m.preview.pause, 'space')}
            onClick={toggle}
          >
            <Icon d={rate === 0 ? 'M8 5.5v13l11-6.5z' : 'M8 5h3v14H8zM13 5h3v14h-3z'} filled />
          </button>
          <button className="icon step" aria-label={m.preview.nextFrame} title={withKey(m.preview.nextFrame, 'arrowright')} onClick={() => step(1)}>
            <Icon d="M9 6l7 6-7 6" />
          </button>
          <Go id="nextCut" d="M18 6v12M6 6l8 6-8 6z" />
          <Go id="rangeOut" d="M15 5h3v14h-3M5 12h8" extra />
          <button className="icon loop" aria-label={range ? m.preview.loopRange : m.preview.loopAll} title={range ? m.preview.loopRange : m.preview.loopAll} aria-pressed={loop} onClick={toggleLoop}>
            <Icon d="M17 2.5l3.5 3.5L17 9.5M3.5 11V9.5A3.5 3.5 0 0 1 7 6h13.5M7 21.5L3.5 18 7 14.5M20.5 13v1.5A3.5 3.5 0 0 1 17 18H3.5" />
          </button>
          <PlaySpeed rate={rate} onPick={(v) => rate !== 0 && setRate(v)} />
          <VoiceButton />
        </div>
        {full ? (
          <div className="transport-end">
            <PreviewVolume />
            <Switch id="fullScreen" on d={LEAVE_FULL} label={m.viewer.leaveFull} />
          </div>
        ) : (
          <PreviewVolume />
        )}
      </div>
      <SourceViewer mt={mt} moved={full} />
    </div>
  )
}

/** A command of the timeline in the transport (`extra`: the first to go when there is little room). */
function Go({ id, d, extra = false }: { id: CommandId; d: string; extra?: boolean }) {
  const m = useT()
  const enabled = useStudio((s) => command(id).enabled(s))
  return (
    <button className={extra ? 'icon extra' : 'icon cut'} aria-label={command(id).title(m)} title={tooltip(id, m)} disabled={!enabled} onClick={() => command(id).run?.()}>
      <Icon d={d} />
    </button>
  )
}

/** How long the transport says why playback is locked, after the last refused action. */
const LOCK_HINT_MS = 2500

/** "Close the editor to play", for a moment after Play, a frame step or a playhead move was refused while the
 *  control editor is open. */
function LockHint() {
  const m = useT()
  const at = useStudio((s) => s.playLockHint)
  const open = useStudio((s) => s.controlEdit !== null)
  const [shown, setShown] = useState(false)
  useEffect(() => {
    // Only a refusal of the last moment: opening the editor again does not bring back an old one.
    const left = LOCK_HINT_MS - (Date.now() - at)
    if (!at || !open || left <= 0) return setShown(false)
    setShown(true)
    const t = setTimeout(() => setShown(false), left)
    return () => clearTimeout(t)
  }, [at, open])
  return (
    <span role="status" className="transport-hint">
      {shown ? m.preview.closeEditor : ''}
    </span>
  )
}

/** How fast the preview plays (the voices keep their pitch; the video stays as it is). While J, K, L play at another speed it
 *  says that one. */
function PlaySpeed({ rate, onPick }: { rate: number; onPick(v: number): void }) {
  const m = useT()
  const speed = usePreviewPrefs((s) => s.speed)
  const now = rate || speed
  const byMouse = useRef(false)
  const say = (v: number) => `${formats().num(v, 2)}×`
  return (
    <select
      className={now === 1 ? 'transport-speed' : 'transport-speed on'}
      aria-label={m.preview.speed}
      title={m.preview.speed}
      value={now}
      onPointerDown={() => (byMouse.current = true)}
      onKeyDown={() => (byMouse.current = false)}
      onChange={(e) => {
        const v = Number(e.target.value)
        usePreviewPrefs.getState().setSpeed(v)
        onPick(v)
        // Else the next Space would open the list again.
        if (byMouse.current) e.target.blur()
      }}
    >
      {[...SPEEDS, ...(SPEEDS.some((v) => v === now) ? [] : [now])].map((v) => (
        <option key={v} value={v}>
          {say(v)}
        </option>
      ))}
    </select>
  )
}

/** How loud the preview plays, and mute (the speaker); not the clips' own volume, nor the render's. */
export function PreviewVolume() {
  const m = useT()
  const { volume, muted, setVolume, setMuted } = usePreviewPrefs()
  const silent = muted || volume === 0
  const label = muted ? m.preview.unmute : m.preview.mute
  return (
    <div role="group" aria-label={m.preview.volume} className="transport-group transport-volume">
      <button className="icon" aria-label={label} title={label} aria-pressed={muted} onClick={() => setMuted(!muted)}>
        <Icon d={silent ? 'M4 9h4l5-4v14l-5-4H4zM16 9.5l5 5M21 9.5l-5 5' : 'M4 9h4l5-4v14l-5-4H4zM16.5 9a4 4 0 0 1 0 6M19 6.5a7.5 7.5 0 0 1 0 11'} />
      </button>
      <input
        type="range"
        min={0}
        max={1}
        step={0.05}
        aria-label={m.preview.volume}
        value={volume}
        onChange={(e) => {
          setVolume(Number(e.target.value))
          if (muted) setMuted(false)
        }}
      />
    </div>
  )
}

/** A 24 px line (or filled) icon for the transport. */
export function Icon({ d, filled = false }: { d: string; filled?: boolean }) {
  return (
    <svg viewBox="0 0 24 24" aria-hidden="true" className={filled ? 'filled' : undefined}>
      <path d={d} />
    </svg>
  )
}

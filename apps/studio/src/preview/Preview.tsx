// Live preview: stacks DOM layers for the frame under the playhead (proxy <video>s, scene iframes, captions),
// plays/pauses with the store playhead as the clock, and hosts the draw-and-comment overlay.
// It is a preview, not the render: the final export may differ (spec).
import { useEffect, useMemo, useRef, useState, type CSSProperties, type KeyboardEvent } from 'react'
import { api, assetUrl, getMediaToken } from '../api'
import { useT } from '../i18n'
import { useStudio } from '../store'
import { Overlay, ReviewTools } from './Overlay'
import { usePreviewPrefs } from './prefs'
import { FoundBox, SubjectPicker } from './SubjectPicker'
import { ControlEditor } from './ControlEditor'
import { BlurEditor } from './BlurEditor'
import { GradedMedia } from './GradedMedia'
import { followLinked, layersAt, needsResync, placeStyle, sceneStandby, shownPicture, type Picture, type PlayerLayer } from './player'

const MAX_RATE = 8

/** Frame count of the current sequence (end of the last item), used to stop playback at the end. */
function sequenceEnd(seq: { tracks: { items: { start: number; type: string; duration?: number; in?: number; out?: number }[] }[] } | undefined): number {
  let end = 0
  for (const t of seq?.tracks ?? []) for (const it of t.items) end = Math.max(end, it.start + (it.type === 'clip' || it.type === 'sequence' ? (it.out ?? 0) - (it.in ?? 0) : (it.duration ?? 0)))
  return end
}

/** Placement of a layer from its values at the frame (as the render places it): the box, and the flipped element
 *  inside it that holds the media (the box crops it after the flip). */
function boxStyle(l: PlayerLayer, W: number, H: number, media: Picture | null = null): { box: CSSProperties; inner: CSSProperties } {
  const { box, inner } = placeStyle(l.values, l, shownPicture(l.picture, media), W, H)
  return { box: { ...box, zIndex: l.z, pointerEvents: 'none' }, inner }
}

/** Playing video elements by item id, so a linked copy can follow its original's clock. */
const videoEls = new Map<string, { el: HTMLVideoElement; shift: number }>()

/** Masked preview proxies already made, by request. */
const maskedReady = new Map<string, string>()

/** The masked preview proxy of a masked layer: its project path once made (asks the core, then checks again). */
function useMaskedPath(layer: PlayerLayer): { path: string | null; making: boolean } {
  const mask = layer.type === 'video' || layer.type === 'image' ? layer.mask : undefined
  const assetId = layer.type === 'video' || layer.type === 'image' ? layer.assetId : ''
  const q = mask ? `asset=${encodeURIComponent(assetId)}&mask=${encodeURIComponent(mask.assetId)}&invert=${mask.invert ? 1 : 0}&feather=${mask.feather}&grow=${mask.grow}` : ''
  const [path, setPath] = useState<string | null>(() => (q ? (maskedReady.get(q) ?? null) : null))
  useEffect(() => {
    if (!q) return
    if (maskedReady.has(q)) {
      setPath(maskedReady.get(q)!)
      return
    }
    setPath(null)
    let live = true
    let timer: ReturnType<typeof setTimeout> | undefined
    const ask = () =>
      api
        .get<{ state: string; path: string }>(`/api/vfx/preview?${q}`)
        .then((r) => {
          if (!live) return
          if (r.state === 'ready') {
            maskedReady.set(q, r.path)
            setPath(r.path)
          } else timer = setTimeout(ask, 1000)
        })
        .catch(() => undefined)
    void ask()
    return () => {
      live = false
      if (timer) clearTimeout(timer)
    }
  }, [q])
  return { path, making: !!q && !path }
}

/** A loaded picture's own size (a video's after autorotation), or null when it has none yet. */
const sizeOf = (w: number, h: number): Picture | null => (w > 0 && h > 0 ? { w, h } : null)

function Media({ layer, url, fps, rate, shift = 0, onSize }: { layer: Extract<PlayerLayer, { type: 'video' | 'audio' }>; url: string; fps: number; rate: number; shift?: number; /** The video's size once its metadata loads. */ onSize?: (p: Picture | null) => void }) {
  const ref = useRef<HTMLVideoElement & HTMLAudioElement>(null)
  const previewVolume = usePreviewPrefs((s) => s.volume)
  const previewMuted = usePreviewPrefs((s) => s.muted)
  useEffect(() => {
    const el = ref.current
    if (!el || layer.type !== 'video') return
    videoEls.set(layer.itemId, { el, shift })
    return () => {
      if (videoEls.get(layer.itemId)?.el === el) videoEls.delete(layer.itemId)
    }
  }, [layer.itemId, layer.type, shift])
  useEffect(() => {
    const el = ref.current
    if (!el) return
    // The clip's own volume, times how loud the user wants the preview (the transport's volume control).
    el.volume = layer.volume * previewVolume
    // A clip whose sound is off (a Subject-on-top copy) plays muted: the sound comes once, from the original.
    el.muted = previewMuted || (layer.type === 'video' && (!layer.hasAudio || !!layer.silent))
    const playing = rate > 0
    const target = layer.mediaSec - shift
    // While playing, only fix drift larger than a frame; when paused or scrubbing, land on the exact frame.
    if (playing ? needsResync(el.currentTime, target, fps) : Math.abs(el.currentTime - target) > 1e-3) el.currentTime = target
    // A linked copy (Subject on top) keeps to its original's clock while playing, within half a frame.
    const orig = layer.type === 'video' && layer.linkedTo ? videoEls.get(layer.linkedTo) : undefined
    if (playing && orig) {
      const t = followLinked(el.currentTime + shift, orig.el.currentTime + orig.shift, fps)
      if (t !== null) el.currentTime = t - shift
    }
    el.playbackRate = playing ? rate : 1
    if (playing && el.paused) void Promise.resolve(el.play?.()).catch(() => undefined)
    else if (!playing && !el.paused) el.pause?.()
  })
  if (layer.type === 'audio') return <audio ref={ref} src={url} preload="auto" />
  return <video ref={ref} src={url} preload="auto" playsInline onLoadedMetadata={(e) => onSize?.(sizeOf(e.currentTarget.videoWidth, e.currentTarget.videoHeight))} style={{ width: '100%', height: '100%', objectFit: 'contain' }} />
}

/** How long the playhead must rest after going back before a forward-only scene page is opened again. */
const BACK_SETTLE_MS = 150

/**
 * One scene iframe. Sandboxed WITHOUT allow-same-origin (R26) so scene code cannot reach the studio's JS or API
 * token; the only channel is postMessage to the bridge in the scene page: ovs:seek -> ovs:seeked. At most one
 * seek is in flight; when it settles the latest wanted frame is sent (latest wins while playing).
 * An HTML scene that OVS seeks itself only moves forward (its JS state cannot run backwards): its reply says
 * forwardOnly, and going back opens the page again before seeking (motion graphics 2).
 */
function SceneFrame({ layer, hidden, version, mt, W, H, stageW }: { layer: Extract<PlayerLayer, { type: 'scene' }>; hidden?: boolean; version?: string; mt: string; W: number; H: number; stageW: number }) {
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
    win.postMessage({ type: 'ovs:seek', id: layer.itemId, frame: w.frame, ...(propsChanged ? { props: layer.props } : {}) }, '*')
  }
  useEffect(() => {
    const onMsg = (e: MessageEvent) => {
      const d = e.data as { type?: string; id?: string; forwardOnly?: boolean } | null
      if (e.source !== ref.current?.contentWindow || d?.type !== 'ovs:seeked') return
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
  const src = `/media/__ovs__/${encodeURIComponent(mt)}/${path}?scene=1&duration=${layer.duration}${propsQuery}${version ? `&v=${encodeURIComponent(version)}` : ''}${reloads ? `&r=${reloads}` : ''}`
  // The box is the whole frame on the stage (its scale is in the box's transform): the W×H page is drawn to fit it.
  const k = stageW / W
  const { box, inner } = boxStyle(layer, W, H)
  return (
    <div style={{ ...box, ...(hidden ? { visibility: 'hidden' as const } : {}) }} data-testid={`scene-${layer.itemId}`}>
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
  )
}

/** A video layer; a masked one plays its masked preview proxy (made by the core) once it is ready. */
function VideoLayer({ layer, mt, W, H, fps, rate }: { layer: Extract<PlayerLayer, { type: 'video' }>; mt: string; W: number; H: number; fps: number; rate: number }) {
  const m = useT()
  const { path, making } = useMaskedPath(layer)
  const url = path ? `/media/${path.split('/').map(encodeURIComponent).join('/')}?mt=${encodeURIComponent(mt)}` : assetUrl(layer.assetId, layer.variant, mt) + (layer.version ? `&v=${encodeURIComponent(layer.version)}` : '')
  // The size the video plays at (autorotated): a phone video's asset keeps its coded size, turned the other way.
  const [media, setMedia] = useState<Picture | null>(null)
  const { box, inner } = boxStyle(layer, W, H, media)
  return (
    <div style={box}>
      {/* Always this box, graded or not: a first colour edit keeps the same <video> (no reload). */}
      <GradedMedia style={inner} enabled={!!layer.graded} values={layer.values} source={url} id={layer.itemId}>
        <Media layer={layer} url={url} fps={fps} rate={rate} shift={path && layer.mask ? layer.mask.fromSec : 0} onSize={setMedia} />
      </GradedMedia>
      {making && <span className="mask-badge sweep">{m.preview.preparingMask}</span>}
    </div>
  )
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
function ImageLayer({ layer, mt, W, H }: { layer: Extract<PlayerLayer, { type: 'image' }>; mt: string; W: number; H: number }) {
  const m = useT()
  const { path, making } = useMaskedPath(layer)
  // The size the picture shows at (an image's orientation applied): the asset may hold it the other way round.
  const [media, setMedia] = useState<Picture | null>(null)
  const { box, inner } = boxStyle(layer, W, H, media)
  const url = path ? `/media/${path.split('/').map(encodeURIComponent).join('/')}?mt=${encodeURIComponent(mt)}` : assetUrl(layer.assetId, layer.variant, mt)
  return (
    <div style={box}>
      {/* Always this box, graded or not: a first colour edit keeps the same element (no reload). */}
      <GradedMedia style={inner} enabled={!!layer.graded} values={layer.values} source={url} id={layer.itemId}>
        {path ? (
          <video src={url} muted playsInline preload="auto" onLoadedMetadata={(e) => setMedia(sizeOf(e.currentTarget.videoWidth, e.currentTarget.videoHeight))} style={{ width: '100%', height: '100%', objectFit: 'contain' }} />
        ) : (
          <img src={url} alt="" onLoad={(e) => setMedia(sizeOf(e.currentTarget.naturalWidth, e.currentTarget.naturalHeight))} style={{ width: '100%', height: '100%', objectFit: 'contain' }} />
        )}
      </GradedMedia>
      {making && <span className="mask-badge sweep">{m.preview.preparingMask}</span>}
    </div>
  )
}

export function Preview() {
  const project = useStudio((s) => s.project)
  // The control editor is its own tool over the picture: the review tools step aside while it is open.
  const editing = useStudio((s) => s.controlEdit !== null)
  // Select subject takes the picture's clicks: the review tools step aside while it is open.
  const picking = useStudio((s) => s.vfxPick !== null)
  const sequences = useStudio((s) => s.sequences)
  const currentSequence = useStudio((s) => s.currentSequence)
  const playhead = useStudio((s) => s.playhead)
  const sceneVersions = useStudio((s) => s.sceneVersions)
  const [mt, setMt] = useState<string | null>(null)
  const [rate, setRate] = useState(0)
  const [stageW, setStageW] = useState(0)
  const stage = useRef<HTMLDivElement>(null)
  const pos = useRef(playhead)
  const m = useT()

  const hasProject = !!project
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

  const layers = useMemo(() => layersAt(playhead, { project, sequences, currentSequence }), [playhead, project, sequences, currentSequence])
  // Scene frames on screen and on standby (loaded, hidden) in one list in a fixed order: an iframe that moves in the
  // page reloads, so a scene keeps its place when it comes on screen. Stacking is by z-index.
  const scenes = useMemo(() => {
    const on = layers.filter((l): l is Extract<PlayerLayer, { type: 'scene' }> => l.type === 'scene').map((l) => ({ l, hidden: false }))
    const off = sceneStandby(playhead, { project, sequences, currentSequence }).map((l) => ({ l, hidden: true }))
    return [...on, ...off].sort((a, b) => (a.l.itemId < b.l.itemId ? -1 : a.l.itemId > b.l.itemId ? 1 : 0))
  }, [layers, playhead, project, sequences, currentSequence])

  // Playback clock: the playhead advances in real time; J/K/L change the rate (negative = reverse, silent).
  useEffect(() => {
    if (Math.floor(pos.current) !== playhead) pos.current = playhead
  }, [playhead])
  const end = useMemo(() => sequenceEnd(sequences.get(currentSequence ?? '') as never), [sequences, currentSequence])
  const fps = project?.fps ?? 30
  useEffect(() => {
    if (rate === 0) return
    let raf = 0
    let last = performance.now()
    const tick = (now: number) => {
      // A frame's timestamp is when it began, which can be just before `last`: never run the clock backwards.
      pos.current += (Math.max(0, now - last) / 1000) * fps * rate
      last = Math.max(last, now)
      // Stop at the start only when playing in reverse, and at the end only when playing forward.
      if ((rate < 0 && pos.current <= 0) || (rate > 0 && end > 0 && pos.current >= end)) {
        pos.current = Math.min(Math.max(pos.current, 0), Math.max(end - 1, 0))
        useStudio.getState().setPlayhead(pos.current)
        setRate(0)
        return
      }
      useStudio.getState().setPlayhead(Math.floor(pos.current))
      raf = requestAnimationFrame(tick)
    }
    raf = requestAnimationFrame(tick)
    return () => cancelAnimationFrame(raf)
  }, [rate, fps, end])

  // The control editor shows one still picture: opening it pauses, and while it is open playback is locked (the
  // store refuses playhead moves too). A refused action says why next to the transport.
  useEffect(() => {
    if (editing) setRate(0)
  }, [editing])
  const locked = () => {
    if (!useStudio.getState().controlEdit) return false
    useStudio.setState({ playLockHint: Date.now() })
    return true
  }
  /** Play/pause; Play at the end starts from the beginning. */
  const toggle = () => {
    if (locked()) return setRate(0)
    if (rate !== 0) return setRate(0)
    if (end > 0 && playhead >= end - 1) {
      pos.current = 0
      useStudio.getState().setPlayhead(0)
    }
    setRate(1)
  }
  const step = (d: number) => {
    if (locked()) return
    setRate(0)
    useStudio.getState().setPlayhead(playhead + d)
  }
  // Space plays and pauses from anywhere in the studio (handled on the window below), except while typing.
  const toggleRef = useRef(toggle)
  toggleRef.current = toggle
  useEffect(() => {
    const onSpace = (e: globalThis.KeyboardEvent) => {
      if (e.key !== ' ' || e.defaultPrevented || e.ctrlKey || e.metaKey || e.altKey) return
      const t = e.target as HTMLElement | null
      if (t && (t.tagName === 'INPUT' || t.tagName === 'TEXTAREA' || t.tagName === 'SELECT' || t.isContentEditable)) return
      // Also on a focused button: no click of that button, one toggle.
      e.preventDefault()
      toggleRef.current()
    }
    window.addEventListener('keydown', onSpace)
    return () => window.removeEventListener('keydown', onSpace)
  }, [])
  const onKey = (e: KeyboardEvent) => {
    const tag = (e.target as HTMLElement).tagName
    if (tag === 'INPUT' || tag === 'TEXTAREA') return
    const k = e.key.toLowerCase()
    if (['j', 'k', 'l'].includes(k) && locked()) return e.preventDefault()
    if (k === 'k') setRate(0)
    else if (k === 'l') setRate(rate > 0 ? Math.min(rate * 2, MAX_RATE) : 1)
    else if (k === 'j') setRate(rate < 0 ? Math.max(rate * 2, -MAX_RATE) : -1)
    else if (e.key === 'ArrowLeft') step(e.shiftKey ? -10 : -1)
    else if (e.key === 'ArrowRight') step(e.shiftKey ? 10 : 1)
    else return
    e.preventDefault()
  }

  if (!project) return <p className="muted">{m.preview.noProject}</p>
  const { width: W, height: H } = project
  return (
    <div className="preview-root" data-testid="preview" tabIndex={0} onKeyDown={onKey}>
      <div className="preview-area">
        <div ref={stage} data-testid="preview-stage" className="stage" style={{ aspectRatio: `${W} / ${H}`, width: `min(100cqw, calc(100cqh * ${W / H}))` }}>
          {mt &&
            layers.map((l) => {
              switch (l.type) {
                case 'video':
                  return <VideoLayer key={l.itemId} layer={l} mt={mt} W={W} H={H} fps={fps} rate={rate} />
                case 'audio':
                  return <Media key={l.itemId} layer={l} url={assetUrl(l.assetId, l.variant, mt)} fps={fps} rate={rate} />
                case 'image':
                  return <ImageLayer key={l.itemId} layer={l} mt={mt} W={W} H={H} />
                case 'scene':
                  return null // below, with the scenes on standby
                case 'caption':
                  return (
                    <div key={l.itemId} className="caption-layer" data-style={l.style} style={{ zIndex: l.z }}>
                      {l.text}
                    </div>
                  )
                case 'blur':
                  return <BlurLayer key={l.itemId} layer={l} W={W} stageW={stageW} />
              }
            })}
          {mt &&
            scenes.map(({ l, hidden }) => (
              // A new write of its file is a new frame (fresh page, fresh seek state).
              <SceneFrame key={`${l.itemId}:${sceneVersions[l.src] ?? ''}`} layer={l} hidden={hidden} version={sceneVersions[l.src]} mt={mt} W={W} H={H} stageW={stageW} />
            ))}
          <Overlay />
          <FoundBox />
          {!editing && <BlurEditor />}
          <SubjectPicker />
          <ControlEditor />
        </div>
      </div>
      <div className="transport">
        <div role="group" aria-label={m.preview.playback} className="transport-group">
          <button className="icon" aria-label={m.preview.previousFrame} title={m.preview.previousFrame} onClick={() => step(-1)}>
            <Icon d="M7 6v12M18 6l-8 6 8 6z" />
          </button>
          <button
            data-testid="btn-play"
            className="icon play"
            aria-label={rate === 0 ? m.preview.play : m.preview.pause}
            title={rate === 0 ? m.preview.play : m.preview.pause}
            onClick={toggle}
          >
            <Icon d={rate === 0 ? 'M8 5.5v13l11-6.5z' : 'M8 5h3v14H8zM13 5h3v14h-3z'} filled />
          </button>
          <button className="icon" aria-label={m.preview.nextFrame} title={m.preview.nextFrame} onClick={() => step(1)}>
            <Icon d="M17 6v12M6 6l8 6-8 6z" />
          </button>
        </div>
        <span data-testid="timecode" className="timecode">{m.preview.timecode(playhead, fps)}{rate !== 0 && rate !== 1 ? ` ${rate}x` : ''}</span>
        <LockHint />
        {!editing && !picking && <ReviewTools />}
        <PreviewVolume />
      </div>
    </div>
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

/** How loud the preview plays, and mute (the speaker); not the clips' own volume, nor the render's. */
function PreviewVolume() {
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
function Icon({ d, filled = false }: { d: string; filled?: boolean }) {
  return (
    <svg viewBox="0 0 24 24" aria-hidden="true" className={filled ? 'filled' : undefined}>
      <path d={d} />
    </svg>
  )
}

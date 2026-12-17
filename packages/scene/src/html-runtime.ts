// The runtime injected into HTML scenes (spec: motion graphics 2, goal 1). It runs before any scene script and:
// - puts the page's JS time on a virtual clock (requestAnimationFrame, timers, performance.now, Date, Math.random)
//   that only moves when OVS seeks, one frame at a time, so rAF loops and libraries draw the frame asked for;
// - pauses CSS animations and transitions and Web Animations at the scene time since each started;
// - defines `window.ovs` (the animation kit plus frame, fps, props, hold and onFrame) and `window.__ovs` (the page
//   protocol: ready, durationInFrames, seek, setProps, and forwardOnly: going back needs a fresh page).
// Effect pages (effect-runtime.ts) install it with `clock: 'jump'`: a seek goes straight to its frame, forward or back
// (the due timers run, rAF once, Math.random reseeded from the frame number), a callback's error fails the seek, and
// it settles without waiting for real frames (see HtmlRuntimeOptions).
import { Easing, cubicBezier, steps } from './easing'
import { interpolate } from './interpolate'
import { interpolateColors } from './color'
import { noise, noise2, wiggle } from './noise'
import { seriesAt, loopFrame, stagger, staggerProgress } from './timing'
import { typeOn, splitWords, splitLetters, countUp } from './text'
import { transition } from './transition'
import { drawOn, morph, circleReveal } from './path'
import { safeArea, fitText } from './layout'
import { spring } from './spring'
import { acquireHold, activeHolds, holdMark, holdsIdle, releaseHoldsFrom } from './holds'
import { assetIn } from './asset'
import { frameSeed } from './effect-protocol'

/** What `Date.now()` reads at frame 0: fixed, so a scene that prints the date draws the same on every page. */
export const EPOCH = Date.UTC(2026, 0, 1)

interface Config {
  fps?: number
  width?: number
  height?: number
  durationInFrames?: number
  props?: Record<string, unknown>
  holdTimeoutMs?: number
}

type Timer = { id: number; at: number; fn: (...a: unknown[]) => void; args: unknown[]; every?: number; depth: number }

// eslint-disable-next-line @typescript-eslint/no-explicit-any
type Win = any

const MAX_CALLS_PER_STEP = 100_000

function mulberry32(seed: number): () => number {
  let a = seed >>> 0
  return () => {
    a = (a + 0x6d2b79f5) | 0
    let t = Math.imul(a ^ (a >>> 15), 1 | a)
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296
  }
}

export interface HtmlRuntimeOptions {
  /**
   * `forward` (scenes): the clock steps through every frame up to the one asked for, one rAF each, and never goes
   * back. `jump` (effect pages, a pure function of input, props and frame): the clock goes straight to the frame,
   * forward or back; the timers due by then run, rAF runs once, Math.random starts again from `frameSeed(frame)`
   * (after the timers too, so rAF and onFrame see the same values however many timers ran); an error in a timer, rAF
   * or onFrame callback fails the seek (the effect runtime reports it with the frame) and lets go of the holds taken
   * for that frame; and a frame settles without real frames (a hidden frame never runs rAF): holds, images, fonts
   * and one task.
   */
  clock?: 'forward' | 'jump'
}

export function installHtmlRuntime(win: Win, options: HtmlRuntimeOptions = {}): void {
  // Once per page: a second install would wrap the clock and the animation hooks again.
  if (win.__ovs) return
  const jump = options.clock === 'jump'
  const cfg = (): Config => win.__OVS_CONFIG__ ?? {}
  const fps = () => cfg().fps ?? 30
  const holdTimeoutMs = () => cfg().holdTimeoutMs ?? 30000
  const real = {
    setTimeout: win.setTimeout.bind(win) as (fn: () => void, ms?: number) => number,
    clearTimeout: win.clearTimeout.bind(win) as (id: number) => void,
    raf: typeof win.requestAnimationFrame === 'function' ? win.requestAnimationFrame.bind(win) : null,
    Date: win.Date as DateConstructor,
  }
  const raise = (e: unknown) => real.setTimeout(() => { throw e })

  // ---- the clock -------------------------------------------------------------------------------------------
  let now = 0
  let rendered = -1
  let nextId = 1
  const timers = new Map<number, Timer>()
  const rafs = new Map<number, (t: number) => void>()
  /** How deep in timer callbacks we are: like browsers, timeouts nested 5 deep wait at least 4 ms. */
  let nesting = 0
  const toFn = (fn: unknown) => (typeof fn === 'function' ? fn : () => win.eval(String(fn))) as Timer['fn']
  /** The jump clock's errors of the frame being made (its seek fails with the first); otherwise errors are raised. */
  let caught: unknown[] | null = null
  const call = (fn: (...a: unknown[]) => void, args: unknown[]) => {
    try {
      fn.apply(win, args)
    } catch (e) {
      if (caught) return void caught.push(e)
      raise(e)
    }
  }

  win.setTimeout = (fn: unknown, ms?: number, ...args: unknown[]) => {
    const id = nextId++
    const depth = nesting + 1
    const delay = Math.max(depth >= 5 ? 4 : 0, Number(ms) || 0)
    timers.set(id, { id, at: now + delay, fn: toFn(fn), args, depth })
    return id
  }
  win.setInterval = (fn: unknown, ms?: number, ...args: unknown[]) => {
    const id = nextId++
    const every = Math.max(1, Number(ms) || 0)
    timers.set(id, { id, at: now + every, fn: toFn(fn), args, every, depth: nesting + 1 })
    return id
  }
  win.clearTimeout = win.clearInterval = (id: number) => void timers.delete(id)
  win.requestAnimationFrame = (cb: (t: number) => void) => {
    const id = nextId++
    rafs.set(id, cb)
    return id
  }
  win.cancelAnimationFrame = (id: number) => void rafs.delete(id)
  Object.defineProperty(win.performance, 'now', { value: () => now, configurable: true, writable: true })

  const RealDate = real.Date
  function OvsDate(this: unknown, ...a: unknown[]) {
    if (!new.target) return new RealDate(EPOCH + now).toString()
    return a.length ? new (RealDate as unknown as new (...x: unknown[]) => Date)(...a) : new RealDate(EPOCH + now)
  }
  OvsDate.prototype = RealDate.prototype
  OvsDate.now = () => EPOCH + now
  OvsDate.parse = RealDate.parse
  OvsDate.UTC = RealDate.UTC
  win.Date = OvsDate
  win.Math.random = mulberry32(0x0f5cea7e)

  // ---- animations ------------------------------------------------------------------------------------------
  const births = new Map<Animation, number>()
  /** Puts an animation on scene time: born now (the first time), paused; every frame sets its time. */
  const hold = (a: Animation) => {
    if (!births.has(a)) births.set(a, now)
    try {
      a.pause()
    } catch {
      /* an animation that cannot pause keeps its own time */
    }
  }
  const scanAnimations = () => {
    const list: Animation[] = win.document.getAnimations?.() ?? []
    for (const a of list) if (!births.has(a)) hold(a)
  }
  // Held from the moment they start, not from the next frame OVS shows. Before its first frame a page waits (its own
  // load, and the other pages of a render opening one after another) while the real clock runs: an animation that
  // finished there and took itself away (Motion writes its end state and cancels it) was never seen, and that page
  // drew the end state from frame 0. Web Animations start through animate() or play(); CSS ones start by themselves as
  // styles apply, so every real frame looks for them too.
  const animate = win.Element?.prototype?.animate
  if (typeof animate === 'function') {
    win.Element.prototype.animate = function (this: Element, ...args: unknown[]) {
      const a = animate.apply(this, args)
      hold(a)
      return a
    }
  }
  // Every other way an animation starts again on the real clock: held at once too. play() on a cancelled (idle)
  // animation starts it over, from the scene time it is played at.
  const proto = win.Animation?.prototype
  if (proto) {
    for (const name of ['play', 'reverse', 'finish', 'updatePlaybackRate'] as const) {
      const native = proto[name]
      if (typeof native !== 'function') continue
      proto[name] = function (this: Animation, ...args: unknown[]) {
        const over = this.playState === 'idle'
        const r = native.apply(this, args)
        if (over) births.set(this, now)
        hold(this)
        return r
      }
    }
    const start = Object.getOwnPropertyDescriptor(proto, 'startTime')
    if (start?.set && start.get) {
      Object.defineProperty(proto, 'startTime', {
        ...start,
        set(this: Animation, t: number | null) {
          start.set!.call(this, t)
          hold(this)
        },
      })
    }
  }
  if (real.raf) {
    const look = () => {
      // Asked for first, so an error in the scan cannot end the loop; nothing to do while the page is hidden.
      real.raf?.(look)
      if (!win.document.hidden) scanAnimations()
    }
    real.raf(look)
  }
  const applyAnimations = () => {
    for (const [a, born] of births) {
      try {
        // Cancelled (a removed class, a replaced transition, commitStyles() and cancel()): let it go. Pausing it would
        // bring it back in effect.
        if (a.playState === 'idle') {
          births.delete(a)
          continue
        }
        // Paused every time: a library may have played it again.
        a.pause()
        a.currentTime = now - born
      } catch {
        /* a cancelled animation */
      }
    }
  }

  const runTimersUntil = (t: number) => {
    for (let calls = 0; ; calls++) {
      if (calls > MAX_CALLS_PER_STEP) throw new Error('OVS: timers keep firing without time passing (a 0 ms setInterval?)')
      let next: Timer | undefined
      for (const tm of timers.values()) {
        if (tm.at <= t && (!next || tm.at < next.at || (tm.at === next.at && tm.id < next.id))) next = tm
      }
      if (!next) break
      now = Math.max(now, next.at)
      if (next.every !== undefined) next.at += next.every
      else timers.delete(next.id)
      nesting = next.depth
      call(next.fn, next.args)
      nesting = 0
      scanAnimations()
    }
    now = t
  }

  const channel = typeof win.MessageChannel === 'function' ? new win.MessageChannel() : null
  const yieldTask = (): Promise<void> =>
    new Promise((resolve) => {
      if (!channel) return void real.setTimeout(resolve, 0)
      channel.port1.onmessage = () => resolve()
      channel.port2.postMessage(0)
    })

  const stepTo = async (frame: number) => {
    const dt = 1000 / fps()
    for (let k = rendered + 1; k <= frame; k++) {
      runTimersUntil(k * dt)
      const batch = [...rafs.values()]
      rafs.clear()
      for (const cb of batch) call(cb as Timer['fn'], [now])
      scanAnimations()
      applyAnimations()
      rendered = k
      await yieldTask()
    }
  }

  /** The jump clock: straight to `frame`, forward or back. Timers that fell due on the way run in order on their own
   * times; going back runs none again (they ran or still wait for their time). Math.random starts from the frame's
   * seed for the timers, and again for rAF and onFrame, so their values do not depend on how many timers ran. */
  const jumpTo = (frame: number) => {
    win.Math.random = mulberry32(frameSeed(frame))
    const t = frame * (1000 / fps())
    if (t < now) now = t
    runTimersUntil(t)
    win.Math.random = mulberry32(frameSeed(frame))
    const batch = [...rafs.values()]
    rafs.clear()
    for (const cb of batch) call(cb as Timer['fn'], [now])
    scanAnimations()
    applyAnimations()
    rendered = frame
  }

  // ---- settling --------------------------------------------------------------------------------------------
  const realTask = (): Promise<void> => new Promise((r) => real.setTimeout(r, 0))
  const realFrame = (): Promise<void> => new Promise((r) => (real.raf ? real.raf(() => r()) : real.setTimeout(r, 16)))
  const imagesLoaded = async () => {
    const pending = Array.from(win.document.images as ArrayLike<HTMLImageElement>).filter((img) => !img.complete)
    if (!pending.length) return
    const timeout = holdTimeoutMs()
    await Promise.all(
      pending.map(
        (img) =>
          new Promise<void>((resolve, reject) => {
            const t = real.setTimeout(() => reject(new Error(`seek timed out after ${timeout}ms waiting for the image ${img.src}`)), timeout)
            const done = () => {
              real.clearTimeout(t)
              resolve()
            }
            img.addEventListener('load', done, { once: true })
            img.addEventListener('error', done, { once: true })
          }),
      ),
    )
  }
  const settle = async () => {
    for (let guard = 0; guard < 100; guard++) {
      await holdsIdle(holdTimeoutMs(), real)
      await imagesLoaded()
      if (win.document.fonts?.ready) await win.document.fonts.ready
      if (jump) {
        // An effect page may sit in a hidden frame, where rAF never runs; a page drawing to its own canvas needs no
        // paint. One task lets what the frame started (an image's load handler, a rejected promise) land in it.
        await realTask()
      } else {
        await realFrame()
        await realFrame()
      }
      if (activeHolds().length === 0) return
    }
    throw new Error(`seek did not settle; holds still appearing: ${activeHolds().join(', ')}`)
  }

  // ---- window.ovs and window.__ovs -------------------------------------------------------------------------
  let frame = 0
  /** Set by setProps; until then the config's (the preview injects it after this runtime). */
  let props: Record<string, unknown> | null = null
  const frameCallbacks: Array<(f: number) => void> = []
  const ovs = {
    Easing, cubicBezier, steps, interpolate, interpolateColors, noise, noise2, wiggle, spring,
    seriesAt, loopFrame, stagger, staggerProgress, typeOn, splitWords, splitLetters, countUp,
    transition, drawOn, morph, circleReveal, safeArea, fitText,
    /** A project file's URL (`ovs.asset('media/logo.png')`), wherever the page is served. */
    asset: (path: string) => assetIn(win, path),
    /** Keep the frame from being captured until the returned function is called. */
    hold: (label = 'hold') => acquireHold(label),
    /** Run `cb(frame)` every time OVS shows a frame (after the clock and the animations have moved). */
    onFrame: (cb: (f: number) => void) => void frameCallbacks.push(cb),
  }
  // `time` and `props` can be redefined: an effect page takes them from the host's frame message.
  Object.defineProperties(ovs, {
    frame: { get: () => frame, enumerable: true },
    fps: { get: fps, enumerable: true },
    time: { get: () => frame / fps(), enumerable: true, configurable: true },
    width: { get: () => cfg().width ?? 1920, enumerable: true },
    height: { get: () => cfg().height ?? 1080, enumerable: true },
    durationInFrames: { get: () => cfg().durationInFrames ?? 1, enumerable: true },
    props: { get: () => props ?? cfg().props ?? {}, enumerable: true, configurable: true },
  })
  win.ovs = ovs

  let queue: Promise<void> = Promise.resolve()
  const enqueue = (fn: () => Promise<void>): Promise<void> => {
    const run = queue.then(fn)
    queue = run.catch(() => undefined)
    return run
  }
  const show = async (f: number) => {
    frame = f
    for (const cb of frameCallbacks) {
      if (jump) cb.call(win, f)
      else call(cb as Timer['fn'], [f])
    }
    // The jump clock: a timer's or rAF's error fails the frame before it settles.
    if (caught?.length) throw caught[0]
    // What the frame callbacks started is held at the scene time too.
    scanAnimations()
    applyAnimations()
    await settle()
  }
  const loaded = new Promise<void>((resolve) => {
    if (win.document.readyState === 'complete') resolve()
    else win.addEventListener('load', () => resolve(), { once: true })
  })

  win.__ovs = {
    forwardOnly: !jump,
    ready: enqueue(async () => {
      await loaded
      await settle()
    }),
    get durationInFrames() {
      return cfg().durationInFrames ?? 1
    },
    seek: (f: number) =>
      enqueue(async () => {
        const target = Math.round(f)
        if (jump) {
          // A frame that fails lets go of the holds taken for it, so the next frame does not wait for them.
          const mark = holdMark()
          caught = []
          try {
            jumpTo(target)
            await show(target)
          } catch (e) {
            releaseHoldsFrom(mark)
            throw e
          } finally {
            caught = null
          }
          return
        }
        if (target < rendered) {
          throw new Error(`OVS: this scene seeks only forward (at frame ${rendered}, asked for ${target}); load the page again to go back`)
        }
        await stepTo(target)
        applyAnimations()
        await show(target)
      }),
    setProps: (p: Record<string, unknown>) =>
      enqueue(async () => {
        props = p
        await show(frame)
      }),
  }
}

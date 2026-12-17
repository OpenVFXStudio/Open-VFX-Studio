// HTML scenes that seek by themselves (spec goal 1): a virtual clock for JS time, CSS/Web Animations paused at the
// frame's time, `window.ovs` (the kit + frame, hold, onFrame), and forward-only seeking.
import { describe, it, expect } from 'vitest'
import { JSDOM } from 'jsdom'
import { installHtmlRuntime, EPOCH } from '../src/html-runtime'

type W = any

function page(body = '', config: Record<string, unknown> = {}): W {
  const dom = new JSDOM(`<!doctype html><html><head></head><body>${body}</body></html>`, {
    runScripts: 'outside-only',
    pretendToBeVisual: true,
  })
  const w = dom.window as W
  w.__OVS_CONFIG__ = { fps: 10, width: 100, height: 100, durationInFrames: 50, props: { name: 'x' }, holdTimeoutMs: 2000, ...config }
  installHtmlRuntime(w)
  return w
}

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms))

describe('the virtual clock', () => {
  it('runs rAF loops, timers, performance.now and Date on scene time', async () => {
    const w = page()
    w.eval(`
      window.log = []
      window.start = Date.now()
      function loop(ts) { window.last = ts; window.calls = (window.calls || 0) + 1; requestAnimationFrame(loop) }
      requestAnimationFrame(loop)
      setTimeout(() => log.push('t250@' + performance.now()), 250)
      setInterval(() => log.push('i@' + performance.now()), 300)
    `)
    expect(w.start).toBe(EPOCH)
    await w.__ovs.ready
    await w.__ovs.seek(0)
    expect(w.last).toBe(0)
    await w.__ovs.seek(7) // 700 ms at 10 fps
    expect(w.last).toBe(700)
    expect(w.calls).toBe(8) // one rAF per frame 0..7
    expect(w.performance.now()).toBe(700)
    expect(w.log).toEqual(['t250@250', 'i@300', 'i@600'])
    expect(w.Date.now()).toBe(EPOCH + 700)
    expect(new w.Date().getTime()).toBe(EPOCH + 700)
    expect(new w.Date(5).getTime()).toBe(5)
  })

  it('Math.random is seeded, so every page draws the same particles', () => {
    const a = page(), b = page()
    const draw = (w: W) => w.eval('[Math.random(), Math.random(), Math.random()]')
    expect(draw(a)).toEqual(draw(b))
    expect(new Set(draw(page())).size).toBe(3)
  })

  it('seeks only forward and says so', async () => {
    const w = page()
    await w.__ovs.ready
    expect(w.__ovs.forwardOnly).toBe(true)
    await w.__ovs.seek(5)
    await w.__ovs.seek(5)
    await expect(w.__ovs.seek(3)).rejects.toThrow(/forward/)
  })

  it("the jump clock (effect pages) goes straight to any frame: due timers run, rAF once, the frame's own random", async () => {
    const dom = new JSDOM('<!doctype html><html><head></head><body></body></html>', { runScripts: 'outside-only', pretendToBeVisual: true })
    const w = dom.window as W
    w.__OVS_CONFIG__ = { fps: 10, holdTimeoutMs: 2000 }
    installHtmlRuntime(w, { clock: 'jump' })
    w.eval(`
      window.log = []
      window.calls = 0
      function loop(ts) { window.last = ts; window.calls++; requestAnimationFrame(loop) }
      requestAnimationFrame(loop)
      setTimeout(() => log.push('t250@' + performance.now()), 250)
      setTimeout(() => log.push('t350@' + performance.now()), 350)
      ovs.onFrame((f) => { window.drawn = f; window.r = Math.random() })
    `)
    expect(w.__ovs.forwardOnly).toBe(false)
    await w.__ovs.ready
    await w.__ovs.seek(3) // 300 ms at 10 fps: one rAF, the 250 ms timer, not the 350 ms one
    expect([w.calls, w.last, w.drawn, w.log]).toEqual([1, 300, 3, ['t250@250']])
    const at3 = w.r
    await w.__ovs.seek(9)
    expect([w.calls, w.last, w.drawn, w.log]).toEqual([2, 900, 9, ['t250@250', 't350@350']])
    await w.__ovs.seek(3) // back: no forward-only error, no timer twice
    expect([w.calls, w.last, w.drawn, w.performance.now()]).toEqual([3, 300, 3, 300])
    expect(w.log).toHaveLength(2)
    expect(w.r).toBe(at3)
    await w.__ovs.seek(4)
    expect(w.r).not.toBe(at3)
    // An onFrame error fails that seek (the effect runtime reports it with the frame); the next one draws.
    w.eval(`ovs.onFrame((f) => { if (f === 5) throw new Error('bad five') })`)
    await expect(w.__ovs.seek(5)).rejects.toThrow(/bad five/)
    await w.__ovs.seek(6)
    expect(w.drawn).toBe(6)
    // A timer's error fails the seek it fired in, and is not raised again later (outside any frame).
    const errors: string[] = []
    w.addEventListener('error', (e: { message: string }) => errors.push(e.message))
    w.eval(`setTimeout(() => { throw new Error('timer broke') }, 50)`)
    await expect(w.__ovs.seek(7)).rejects.toThrow(/timer broke/)
    await sleep(40)
    expect(errors).toEqual([])
  })

  it('the jump clock settles without real frames (a hidden frame never runs rAF)', async () => {
    const dom = new JSDOM('<!doctype html><html><head></head><body></body></html>', { runScripts: 'outside-only', pretendToBeVisual: true })
    const w = dom.window as W
    w.requestAnimationFrame = () => 0
    w.__OVS_CONFIG__ = { fps: 10, holdTimeoutMs: 2000 }
    installHtmlRuntime(w, { clock: 'jump' })
    w.eval(`ovs.onFrame((f) => { window.drawn = f })`)
    await w.__ovs.ready
    await w.__ovs.seek(4)
    expect(w.drawn).toBe(4)
  })

  it('a scene keeps the forward clock', async () => {
    const w = page()
    expect(w.__ovs.forwardOnly).toBe(true)
  })

  it('an error in a timer still reaches the page as an uncaught error', async () => {
    const w = page()
    const errors: string[] = []
    w.addEventListener('error', (e: { message: string }) => errors.push(e.message))
    w.eval(`setTimeout(() => { throw new Error('boom in timer') }, 100)`)
    await w.__ovs.seek(2)
    await sleep(30)
    expect(errors.join()).toMatch(/boom in timer/)
  })
})

describe('CSS and Web Animations', () => {
  it('are paused at the scene time since they started', async () => {
    const w = page()
    const make = () => ({ currentTime: null as number | null, paused: false, pause() { this.paused = true } })
    const anims = [make()]
    w.document.getAnimations = () => anims
    const late = make()
    w.__late = () => anims.push(late)
    w.eval(`setTimeout(() => window.__late(), 250)`)
    await w.__ovs.seek(4)
    expect(anims[0]!.paused).toBe(true)
    expect(anims[0]!.currentTime).toBe(400)
    expect(late.paused).toBe(true)
    expect(late.currentTime).toBe(150)
  })

  /**
   * A stand-in Web Animation (one class per page, as each window has its own). Like a browser's: play() and the other
   * ways to start it run it on the real clock; cancel() makes it idle, and pausing an idle one brings it back.
   */
  const fakeAnimation = () =>
    class {
      currentTime: number | null = null
      paused = false
      cancelled = false
      rate = 1
      st: number | null = null
      get playState() {
        return this.cancelled ? 'idle' : this.paused ? 'paused' : 'running'
      }
      play() {
        this.cancelled = false
        this.paused = false
      }
      pause() {
        this.cancelled = false
        this.paused = true
      }
      cancel() {
        this.cancelled = true
      }
      // A browser starts these natively, not through the page's Animation.prototype.play.
      run() {
        this.cancelled = false
        this.paused = false
      }
      reverse() {
        this.rate = -this.rate
        this.run()
      }
      finish() {
        this.run()
      }
      updatePlaybackRate(r: number) {
        this.rate = r
        this.run()
      }
      get startTime() {
        return this.st
      }
      set startTime(t: number | null) {
        this.st = t
        this.run()
      }
    }
  /** A page whose elements have `animate()` (jsdom has none), set up before the runtime as in a browser. */
  function animatingPage(): W {
    const dom = new JSDOM('<!doctype html><body><div id="a"></div></body>', { runScripts: 'outside-only', pretendToBeVisual: true })
    const w = dom.window as W
    const Anim = fakeAnimation()
    w.Animation = Anim
    // Like a browser's: starts the animation without going through Animation.prototype.play.
    w.Element.prototype.animate = function () {
      const a = new Anim()
      a.paused = false
      return a
    }
    w.document.getAnimations = () => []
    w.__OVS_CONFIG__ = { fps: 10, durationInFrames: 50 }
    installHtmlRuntime(w)
    return w
  }

  it('a Web Animation is on scene time from the moment it starts, not from the first seek', async () => {
    // A page that waits for others to open before its first frame: on the real clock a library's animation could
    // finish and take itself away (getAnimations no longer lists it) before the runtime ever saw it.
    const w = animatingPage()
    w.eval(`window.a = document.getElementById('a').animate([{ opacity: 0 }, { opacity: 1 }], 500)`)
    expect(w.a.paused).toBe(true)
    await w.__ovs.seek(3)
    expect(w.a.paused).toBe(true)
    expect(w.a.currentTime).toBe(300)
  })

  it('a Web Animation played between frames (a promise or an event) stays on scene time', async () => {
    const w = animatingPage()
    await w.__ovs.seek(2)
    w.eval(`window.b = new Animation(); window.b.play()`)
    expect(w.b.paused).toBe(true)
    await w.__ovs.seek(4)
    expect(w.b.currentTime).toBe(200)
    w.b.play()
    expect(w.b.paused).toBe(true)
  })

  it('a cancelled animation stays cancelled and is let go (a removed class, a replaced transition, commit and cancel)', async () => {
    const w = animatingPage()
    w.eval(`window.a = document.getElementById('a').animate([{ opacity: 0 }, { opacity: 1 }], 500)`)
    await w.__ovs.seek(2)
    w.a.cancel()
    await w.__ovs.seek(4)
    expect(w.a.playState).toBe('idle')
    expect(w.a.currentTime).toBe(200)
  })

  it('an animation cancelled and played again starts over at the scene time it is played', async () => {
    const w = animatingPage()
    w.eval(`window.a = document.getElementById('a').animate([{ opacity: 0 }, { opacity: 1 }], 500)`)
    await w.__ovs.seek(2)
    w.a.cancel()
    w.a.play()
    expect(w.a.paused).toBe(true)
    await w.__ovs.seek(5)
    expect(w.a.currentTime).toBe(300)
    w.a.cancel()
    await w.__ovs.seek(6)
    w.a.play()
    await w.__ovs.seek(8)
    expect(w.a.currentTime).toBe(200)
  })

  it('reverse, finish, updatePlaybackRate and setting startTime leave it on scene time', async () => {
    const w = animatingPage()
    w.eval(`window.a = document.getElementById('a').animate([{ opacity: 0 }, { opacity: 1 }], 500)`)
    await w.__ovs.seek(1)
    for (const go of [() => w.a.reverse(), () => w.a.finish(), () => w.a.updatePlaybackRate(2), () => (w.a.startTime = 0)]) {
      go()
      expect(w.a.paused).toBe(true)
    }
    await w.__ovs.seek(3)
    expect(w.a.currentTime).toBe(300)
  })

  it('the real-frame look for CSS animations survives an error and rests while the page is hidden', async () => {
    const w = page()
    const css = new (fakeAnimation())()
    let calls = 0
    let hidden = false
    Object.defineProperty(w.document, 'hidden', { get: () => hidden, configurable: true })
    w.document.getAnimations = () => {
      calls++
      if (calls === 1) throw new Error('once')
      return [css]
    }
    await sleep(80)
    expect(css.paused).toBe(true)
    hidden = true
    await sleep(40)
    const at = calls
    await sleep(80)
    expect(calls).toBe(at)
  })

  it('installing twice changes nothing (one clock, one set of hooks)', async () => {
    const w = animatingPage()
    const first = w.__ovs
    const timeout = w.setTimeout
    const animate = w.Element.prototype.animate
    installHtmlRuntime(w)
    expect(w.__ovs).toBe(first)
    expect(w.setTimeout).toBe(timeout)
    expect(w.Element.prototype.animate).toBe(animate)
  })

  it('a CSS animation that appears before the first seek is held on the next real frame', async () => {
    const w = page()
    const css = new (fakeAnimation())()
    const anims = [] as (typeof css)[]
    w.document.getAnimations = () => anims
    anims.push(css)
    await sleep(60)
    expect(css.paused).toBe(true)
    await w.__ovs.seek(3)
    expect(css.currentTime).toBe(300)
  })
})

describe('window.ovs', () => {
  it('has the kit, the frame, the props and onFrame', async () => {
    const w = page()
    w.eval(`ovs.onFrame(f => { document.body.dataset.f = f + ':' + ovs.interpolate(f, [0, 10], [0, 100]) })`)
    await w.__ovs.seek(5)
    expect(w.document.body.dataset.f).toBe('5:50')
    expect(w.ovs.frame).toBe(5)
    expect(w.ovs.fps).toBe(10)
    expect(w.ovs.time).toBe(0.5)
    expect(w.ovs.width).toBe(100)
    expect(w.ovs.props).toEqual({ name: 'x' })
    expect(w.__ovs.durationInFrames).toBe(50)
    for (const name of ['transition', 'typeOn', 'interpolateColors', 'noise', 'wiggle', 'spring', 'drawOn', 'morph', 'staggerProgress', 'seriesAt', 'fitText', 'safeArea']) {
      expect(typeof w.ovs[name], name).toBe('function')
    }
    expect(w.ovs.Easing.outBounce(1)).toBe(1)
    await w.__ovs.setProps({ name: 'y' })
    expect(w.ovs.props).toEqual({ name: 'y' })
  })

  it('reads the config when it comes after the runtime (the preview injects it later)', async () => {
    const dom = new JSDOM('<!doctype html><body></body>', { runScripts: 'outside-only', pretendToBeVisual: true })
    const w = dom.window as W
    installHtmlRuntime(w)
    w.__OVS_CONFIG__ = { fps: 25, durationInFrames: 40, props: { title: 'late' } }
    expect(w.ovs.props).toEqual({ title: 'late' })
    expect(w.ovs.fps).toBe(25)
    await w.__ovs.setProps({ title: 'set' })
    expect(w.ovs.props).toEqual({ title: 'set' })
  })

  it('ovs.asset resolves a project file the way the page is served (render or preview)', () => {
    const w = page()
    w.__OVS_ASSET_BASE__ = 'http://127.0.0.1:5000/media/'
    w.__OVS_ASSET_QUERY__ = '?mt=abc'
    expect(w.ovs.asset('media/내 로고.png')).toBe('http://127.0.0.1:5000/media/media/%EB%82%B4%20%EB%A1%9C%EA%B3%A0.png?mt=abc')
    expect(w.ovs.asset('https://example.com/a.png')).toBe('https://example.com/a.png')
  })

  it('a hold keeps the frame from settling until it is released', async () => {
    const w = page()
    w.eval(`window.release = ovs.hold('data')`)
    let done = false
    const p = w.__ovs.seek(1).then(() => (done = true))
    await sleep(40)
    expect(done).toBe(false)
    w.release()
    await p
    expect(done).toBe(true)
  })

  it('an image that never loads fails the frame, naming it', async () => {
    const w = page('<img src="https://example.invalid/slow.png">', { holdTimeoutMs: 100 })
    const img = w.document.querySelector('img')
    Object.defineProperty(img, 'complete', { value: false })
    await expect(w.__ovs.seek(0)).rejects.toThrow(/slow\.png/)
  })
})

describe('review fixes', () => {
  it('a hold that is never released times out naming it, on the real clock (the page clock stands still)', async () => {
    const dom = new JSDOM('<!doctype html><body></body>', { runScripts: 'outside-only', pretendToBeVisual: true })
    const w = dom.window as W
    const realSet = w.setTimeout.bind(w)
    const delays: number[] = []
    w.setTimeout = (fn: () => void, ms?: number) => (delays.push(ms ?? 0), realSet(fn, ms))
    w.__OVS_CONFIG__ = { fps: 10, durationInFrames: 50, holdTimeoutMs: 80 }
    installHtmlRuntime(w)
    w.eval(`window.release = ovs.hold('weather data')`)
    await expect(w.__ovs.seek(1)).rejects.toThrow(/weather data/)
    expect(delays).toContain(80)
    w.release() // holds are per module: let the next page go
  })

  it("an image loading during a seek clears OVS's own wait on the real clock, never one of the scene's timers", async () => {
    const dom = new JSDOM('<!doctype html><body><img src="https://example.invalid/a.png"></body>', { runScripts: 'outside-only', pretendToBeVisual: true })
    const w = dom.window as W
    const realClear = w.clearTimeout.bind(w)
    const cleared: unknown[] = []
    w.clearTimeout = (id: number) => (cleared.push(id), realClear(id))
    w.__OVS_CONFIG__ = { fps: 10, durationInFrames: 50 }
    installHtmlRuntime(w)
    const img = w.document.querySelector('img')
    let complete = false
    Object.defineProperty(img, 'complete', { get: () => complete })
    w.eval(`window.ticks = 0; for (let i = 0; i < 50; i++) setInterval(() => window.ticks++, 100)`)
    const done = w.__ovs.seek(1)
    await sleep(20)
    complete = true
    img.dispatchEvent(new w.Event('load'))
    await done
    expect(cleared).toHaveLength(1)
    await w.__ovs.seek(10)
    expect(w.ticks).toBe(500)
  })

  it('animations made in onFrame, and ones the scene plays again, are held at the scene time', async () => {
    const w = page()
    const make = () => ({ currentTime: null as number | null, paused: false, pause() { this.paused = true }, play() { this.paused = false } })
    const anims: ReturnType<typeof make>[] = []
    w.document.getAnimations = () => anims
    w.__make = () => anims.push(make())
    w.eval(`ovs.onFrame((f) => { if (f === 3) window.__make() })`)
    await w.__ovs.seek(3)
    expect(anims[0]!.paused).toBe(true)
    expect(anims[0]!.currentTime).toBe(0)
    anims[0]!.play()
    await w.__ovs.seek(5)
    expect(anims[0]!.paused).toBe(true)
    expect(anims[0]!.currentTime).toBe(200)
  })

  it('a chain of 0 ms timeouts moves on like in a browser instead of failing', async () => {
    const w = page()
    w.eval(`(function poll() { if (performance.now() < 500) setTimeout(poll, 0); else window.doneAt = performance.now() })()`)
    await w.__ovs.seek(10)
    expect(w.doneAt).toBeGreaterThanOrEqual(500)
  })
})

// The mark that moves (src/mark): still at rest, the light going round at work, the short sign when done; nothing runs while
// it is at rest, while the window is hidden or for someone who asked for less motion.
import { readFileSync } from 'node:fs'
import path from 'node:path'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { cleanup, render, waitFor } from '@testing-library/react'
import { LiveMark } from '../src/mark/LiveMark'
import { AppMark } from '../src/panels/AppMark'
import { after, COLUMNS, PIECES, SHEETS, steps } from '../src/mark/player'
import { signAfter } from '../src/panels/AgentDock'

const file = (name: string) => readFileSync(path.join(__dirname, '../src/mark', name))

class Move {
  static all: Move[] = []
  currentTime = 0
  rate = 1
  playState = 'running'
  onfinish: (() => void) | null = null
  timing: OptionalEffectTiming
  effect = { updateTiming: (t: OptionalEffectTiming) => void Object.assign(this.timing, t) }
  constructor(
    public of: string,
    timing: OptionalEffectTiming,
  ) {
    this.timing = timing
    Move.all.push(this)
  }
  updatePlaybackRate(r: number) {
    this.rate = r
  }
  pause() {
    this.playState = 'paused'
  }
  play() {
    this.playState = 'running'
  }
  cancel() {
    this.playState = 'idle'
  }
  finish() {
    this.playState = 'finished'
    this.onfinish?.()
  }
}
const running = () => Move.all.filter((a) => a.playState === 'running').map((a) => a.of)
const plays = () => document.querySelector<HTMLElement>('.live-mark')!.dataset.plays
let hidden = false
const hide = (h: boolean) => {
  hidden = h
  document.dispatchEvent(new Event('visibilitychange'))
}
let less = false

beforeEach(() => {
  Move.all = []
  hidden = less = false
  vi.stubGlobal('matchMedia', (q: string) => ({ matches: q.includes('reduce') && less, media: q, addEventListener() {}, removeEventListener() {} }))
  vi.spyOn(document, 'hidden', 'get').mockImplementation(() => hidden)
  const img = HTMLImageElement.prototype as unknown as Record<string, unknown>
  img.decode = () => Promise.resolve()
  ;(HTMLElement.prototype as unknown as Record<string, unknown>).animate = function (this: HTMLElement, _k: unknown, t: OptionalEffectTiming) {
    return new Move(this.dataset.sheet!, t)
  }
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
  vi.restoreAllMocks()
  delete (HTMLImageElement.prototype as unknown as Record<string, unknown>).decode
  delete (HTMLElement.prototype as unknown as Record<string, unknown>).animate
})

/** Ends the piece that plays, and gives the next one. */
const end = async () => {
  const n = Move.all.length
  Move.all.at(-1)!.finish()
  await waitFor(() => expect(Move.all.length > n || plays() === undefined).toBe(true))
  return plays()
}
const put = async (sign: 'rest' | 'working' | 'done', first: string) => {
  const r = render(<LiveMark sign={sign} />)
  await waitFor(() => expect(plays()).toBe(first))
  return (s: 'rest' | 'working' | 'done') => r.rerender(<LiveMark sign={s} />)
}

describe('the course of the pieces', () => {
  it('rest, start, work, stop, done, rest: work is left only through stop', () => {
    expect((['rest', 'start', 'work', 'stop', 'done'] as const).map((p) => after(p, 'working'))).toEqual(['start', 'work', 'work', 'start', 'start'])
    expect((['start', 'work', 'stop', 'done'] as const).map((p) => after(p, 'done'))).toEqual(['stop', 'stop', 'done', 'rest'])
    expect((['rest', 'start', 'work', 'stop', 'done'] as const).map((p) => after(p, 'rest'))).toEqual(['rest', 'stop', 'stop', 'rest', 'rest'])
  })
})

describe('the mark on the orb', () => {
  it('at rest is one still picture: nothing runs and no sheet is read', () => {
    render(<LiveMark sign="rest" />)
    expect([Move.all.length, plays()]).toEqual([0, undefined])
    expect([...document.querySelectorAll('.live-mark img')].map((i) => i.hasAttribute('src'))).toEqual([true, false, false, false, false])
  })

  it('starts, goes round while at work, runs to the seam, stops, gives the sign and rests', async () => {
    const show = await put('working', 'start')
    expect(await end()).toBe('work')
    const work = Move.all[1]!
    expect(work.timing.iterations).toBe(Infinity)
    work.currentTime = 5000 // a quarter into the second lap
    show('done')
    expect([work.timing.iterations, plays()]).toEqual([2, 'work'])
    expect((4000 - 1000) / work.rate).toBeLessThanOrEqual(450)
    expect(await end()).toBe('stop')
    expect(await end()).toBe('done')
    expect(running()).toEqual(['done'])
    expect(await end()).toBeUndefined()
    expect(running()).toEqual([])
  })

  it('work that ends while it starts: start, stop, done', async () => {
    const show = await put('working', 'start')
    show('done')
    expect(plays()).toBe('start')
    expect([await end(), await end(), await end()]).toEqual(['stop', 'done', undefined])
  })

  it('stopped by the user: it comes to rest without the sign', async () => {
    const show = await put('working', 'start')
    await end()
    show('rest')
    expect([await end(), await end()]).toEqual(['stop', undefined])
  })

  it('work that begins again before the seam goes on; during stop or the sign it starts after them', async () => {
    const show = await put('working', 'start')
    await end()
    show('done')
    show('working')
    expect([Move.all[1]!.timing.iterations, Move.all[1]!.rate]).toEqual([Infinity, 1])
    show('done')
    await end()
    show('working')
    expect(running()).toEqual(['stop'])
    expect(await end()).toBe('start')
  })

  it('stands still while the window is hidden and goes on when it is back; leaves nothing running', async () => {
    hidden = true
    const { unmount } = render(<LiveMark sign="working" />)
    await waitFor(() => expect(Move.all.length).toBe(1))
    expect(running()).toEqual([])
    hide(false)
    expect(running()).toEqual(['start'])
    hide(true)
    expect(running()).toEqual([])
    hide(false)
    unmount()
    expect(running()).toEqual([])
  })

  it('is a still picture for someone who asked for less motion', async () => {
    less = true
    const { rerender } = render(<LiveMark sign="working" />)
    rerender(<LiveMark sign="done" />)
    await new Promise((r) => setTimeout(r, 5))
    expect([Move.all.length, plays()]).toEqual([0, undefined])
  })
})

describe('when the sign of work done shows', () => {
  it('after work the agent finished by itself, not after a stop or a failure', () => {
    expect(signAfter('rest', 'ready', 'working', false)).toBe('working')
    expect(signAfter('working', 'working', 'ready', false)).toBe('done')
    expect(signAfter('working', 'working', 'ready', true)).toBe('rest')
    expect(signAfter('working', 'working', 'error', false)).toBe('rest')
    expect(signAfter('working', 'working', 'idle', false)).toBe('rest')
    expect(signAfter('done', 'ready', 'idle', false)).toBe('done') // it plays to its end
    expect(signAfter('rest', 'starting', 'ready', false)).toBe('rest')
  })
})

describe('the files', () => {
  const webp = (b: Buffer) => ({ w: 1 + b.readUIntLE(24, 3), h: 1 + b.readUIntLE(27, 3) }) // VP8X
  const png = (b: Buffer) => ({ w: b.readUInt32BE(16), h: b.readUInt32BE(20) })

  it('the sheets hold what the player shows: 12 pictures in a row, 30 a second', () => {
    for (const name of PIECES) {
      const s = SHEETS[name]
      const { w, h } = webp(file(`${name}-frames.webp`))
      expect([name, h]).toEqual([name, (w / COLUMNS) * Math.ceil(s.frames / COLUMNS)])
      expect(s.frames).toBe(Math.round(s.seconds * 30))
      expect(png(file('rest.png'))).toEqual({ w: w / COLUMNS, h: w / COLUMNS })
    }
    expect(steps(SHEETS.done)).toHaveLength(SHEETS.done.frames + 1)
    expect(steps({ frames: 120, seconds: 4 })[13]).toMatchObject({ transform: `translate(${-100 / 12}%, -10%)`, offset: 13 / 120 })
  })

  it('the title bar takes the file drawn for the screen’s scale, one pixel for one pixel', () => {
    render(<AppMark />)
    expect(document.querySelector('.app-mark')!.getAttribute('srcset')).toMatch(/1x, .* 1\.25x, .* 1\.5x, .* 2x$/)
    expect([20, 24, 32, 40].map((n) => png(file(`clear-${n}.png`)))).toEqual([20, 24, 32, 40].map((n) => ({ w: n, h: n })))
  })

  it('on the green of the home screen the mark stands on its dark tile', () => {
    render(<AppMark tile />)
    expect(document.querySelector('.app-mark')!.getAttribute('srcset')).toMatch(/icon-20.*1x, .*icon-24.* 1\.25x, .*icon-32.* 1\.5x, .*icon-40.* 2x$/)
    expect([20, 24, 32, 40].map((n) => png(file(`icon-${n}.png`)))).toEqual([20, 24, 32, 40].map((n) => ({ w: n, h: n })))
  })
})

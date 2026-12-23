// The opening's course (src/opening/opening.ts): the hand over in its order, and the studio shown whatever goes wrong.
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { COVER, LATE, startOpening, type Picture, type Stage } from '../src/opening/opening.js'

const PICTURE: Picture = { width: 1, height: 1, bgra: new Uint8Array(4) }
let log: string[] = []
let hold = 0
let capture: () => Promise<Picture | null>
const stage = (): Stage => {
  const say = (name: string) => () => void log.push(name)
  return {
    back: (p) => void log.push(p ? 'back' : 'back: plain'),
    through: say('through'),
    raise: say('raise'),
    close: say('close'),
    capture: () => capture(),
    showStudio: say('studio'),
    raiseStudio: say('raise studio'),
    logo: say('logo'),
    logoHold: () => hold,
    closeLogo: say('close logo'),
    after: (ms, then) => void setTimeout(then, ms),
  }
}
const done = vi.fn()
const start = (film = true) => startOpening(stage(), film, done)
const wait = (ms: number) => vi.advanceTimersByTimeAsync(ms)

beforeEach(() => {
  vi.useFakeTimers()
  log = []
  hold = 0
  capture = async () => PICTURE
  done.mockReset()
  return () => vi.useRealTimers()
})

describe('the film', () => {
  it('hands over: the studio beneath it once its place is covered, raised after Windows has opened it, then the film goes', async () => {
    const o = start()
    o.said({ kind: 'out' })
    o.ready()
    await wait(0)
    expect(log).toEqual(['back'])
    o.said({ kind: 'covered' })
    expect(log).toEqual(['back', 'studio'])
    await wait(239)
    expect(log).toHaveLength(2)
    await wait(1)
    expect(log.slice(2)).toEqual(['raise studio', 'raise'])
    await wait(60)
    expect(log.at(-1)).toBe('through')
    expect(done).not.toHaveBeenCalled()
    o.said({ kind: 'gone' })
    await wait(100)
    expect(log.slice(5)).toEqual(['close logo', 'close'])
    expect([done.mock.calls.length, o.over]).toEqual([1, true])
  })

  it('waits as long as the studio needs', async () => {
    const o = start()
    o.said({ kind: 'out' })
    await wait(20_000)
    expect(log).toEqual([])
    o.ready()
    await wait(0)
    expect(log).toEqual(['back'])
  })

  it('not out yet when the studio is ready: a moment more, then the studio without it', async () => {
    const quick = start()
    quick.ready()
    await wait(LATE - 1)
    quick.said({ kind: 'out' })
    await wait(1)
    expect(log).toEqual(['back'])
    quick.end()

    log = []
    const late = start()
    late.ready()
    await wait(LATE)
    expect(log).toEqual(['studio', 'close logo', 'close'])
    late.said({ kind: 'out' })
    late.said({ kind: 'covered' })
    await wait(5000)
    expect(log).toHaveLength(3)
  })

  it('never later than the limit after ready, also when the page hangs or the picture never comes', async () => {
    capture = () => new Promise(() => undefined)
    const o = start()
    o.said({ kind: 'out' })
    o.ready()
    await wait(COVER - 1)
    expect(log).toEqual([])
    await wait(1)
    expect(log).toEqual(['studio', 'close logo', 'close'])
  })

  it('no picture of the studio: the rows are plain', async () => {
    capture = () => Promise.reject(new Error('no'))
    const o = start()
    o.said({ kind: 'out' })
    o.ready()
    await wait(0)
    expect(log).toEqual(['back: plain'])
  })

  it('never says it is gone: it is closed all the same', async () => {
    const o = start()
    o.said({ kind: 'out' })
    o.ready()
    await wait(0)
    o.said({ kind: 'covered' })
    await wait(240 + 60 + 1500)
    expect(log.slice(-2)).toEqual(['close logo', 'close'])
    expect(done).toHaveBeenCalledTimes(1)
  })
})

describe('a click on its place', () => {
  it('jumps to the standing window', async () => {
    const o = start()
    o.said({ kind: 'out' })
    o.ready()
    await wait(0)
    o.said({ kind: 'skip' })
    expect(log).toEqual(['back', 'studio', 'close logo', 'close'])
    await wait(5000)
    expect(done).toHaveBeenCalledTimes(1)
  })

  it('before the studio is ready: the film goes on, and the studio comes at once when it is', async () => {
    const o = start()
    o.said({ kind: 'out' })
    o.said({ kind: 'skip' })
    await wait(3000)
    expect(log).toEqual([])
    o.ready()
    expect(log).toEqual(['studio', 'close logo', 'close'])
  })
})

describe('the logo instead', () => {
  it('from the start for less motion; held as long as it has to be seen', async () => {
    hold = 250
    const o = start(false)
    expect(log).toEqual(['logo'])
    o.ready()
    await wait(249)
    expect(log).toEqual(['logo'])
    await wait(1)
    expect(log).toEqual(['logo', 'studio', 'close logo', 'close'])
  })

  it('when the card cannot do the film: it comes before the clear window goes, so that OVS always has a window', async () => {
    const o = start()
    o.said({ kind: 'failed', why: 'webgl' })
    expect(log).toEqual(['logo', 'close'])
    o.ready()
    await wait(0)
    expect(log.slice(2)).toEqual(['studio', 'close logo', 'close'])
  })

  it('a film that breaks while it hands over: the studio at once, no logo', async () => {
    const o = start()
    o.said({ kind: 'out' })
    o.ready()
    await wait(0)
    o.said({ kind: 'failed', why: 'lost' })
    expect(log).toEqual(['back', 'studio', 'close logo', 'close'])
  })
})

describe('OVS closes during it', () => {
  it.each(['before', 'out', 'handing', 'covered'])('%s: all of it goes at once, and nothing of it comes back', async (when) => {
    const o = start()
    if (when !== 'before') o.said({ kind: 'out' })
    if (when === 'handing' || when === 'covered') o.ready()
    await wait(0)
    if (when === 'covered') o.said({ kind: 'covered' })
    log = []
    o.end()
    expect(log).toEqual(['close logo', 'close'])
    o.ready()
    o.said({ kind: 'covered' })
    await wait(5000)
    expect(log).toHaveLength(2)
    expect(done).not.toHaveBeenCalled()
  })
})

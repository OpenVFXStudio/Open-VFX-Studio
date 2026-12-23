// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from 'vitest'
import { applyOps, createProject, freshLook, type CaptionLook, type Op } from '@ovs/project'
import { layersAt } from '../src/preview/player'

const me = { kind: 'human', name: 'me' } as const
const line = (seq: string, track: string, id: string, start: number, duration: number): Op => ({ op: 'addItem', sequence: seq, track, item: { id, type: 'caption', start, duration, text: id, style: 'default' } })

function made(look?: CaptionLook, size = { width: 1920, height: 1080 }) {
  const { project, sequence } = createProject('t', { fps: 30, ...size })
  const patch = look ? { patch: { look } } : {}
  const r = applyOps({ project, sequences: new Map([[sequence.id, sequence]]) }, [
    { op: 'addTrack', sequence: sequence.id, kind: 'caption', name: 'one', id: 'c1', ...patch },
    { op: 'addTrack', sequence: sequence.id, kind: 'caption', name: 'two', id: 'c2', ...patch },
    line(sequence.id, 'c1', 'a', 0, 60),
    line(sequence.id, 'c2', 'b', 30, 60),
    line(sequence.id, 'c2', 'far', 1000, 60),
  ], me, new Map())
  if (!r.ok) throw new Error(r.error.message)
  return { ...r.state, currentSequence: sequence.id }
}
const ys = (src: ReturnType<typeof made>, at: number) => Object.fromEntries(layersAt(at, src).map((l) => [l.itemId, l.values.y]))

describe('captions at the same time in the preview', () => {
  afterEach(() => vi.restoreAllMocks())

  it('moves the second track over the first, as the render does, and keeps it there when the first has gone', () => {
    const src = made()
    expect(ys(src, 40)).toEqual({ a: 0, b: -65 })
    expect(ys(src, 70)).toEqual({ b: -65 })
    expect(ys(src, 1010)).toEqual({ far: 0 })
  })

  it('measures captions with a look where they are drawn', () => {
    vi.spyOn(Element.prototype, 'getBoundingClientRect').mockImplementation(function (this: Element) {
      const page = !!this.getAttribute('aria-hidden')
      return (page ? new DOMRect(0, 0, 1920, 1080) : new DOMRect(700, 920, 520, 74)) as DOMRect
    })
    // 74 px less the empty strip of 5 (9 less the outline of 4) above and below, and the gap of 9.
    expect(ys(made({}), 40)).toEqual({ a: 0, b: -73 })
    expect(ys(made({ dy: 0 }), 40).b).toBe(-73)
    expect(ys(made({ dy: -10 }), 40)).toEqual({ a: 0, b: 0 })
    // Two new tracks of a tall picture: raised by themselves, not by hand.
    const tall = { width: 1080, height: 1920 }
    expect(ys(made(freshLook(tall), tall), 40).b).toBeLessThan(0)
  })
})

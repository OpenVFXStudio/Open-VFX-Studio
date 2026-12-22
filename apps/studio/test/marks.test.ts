// Markers, the in / out range and loop as functions (timeline/marks.ts), which the toolbar, the menus and the keys call.
import { beforeEach, describe, expect, it } from 'vitest'
import type { Marker, Op, Project } from '@ovs/project'
import { useStudio } from '../src/store'
import { addMarkerAtPlayhead, clearRange, marksInSight, nextMark, playSpan, prevMark, setRangeIn, setRangeOut, toggleLoop, useMarks, withEdge } from '../src/timeline/marks'
import { buildFixture } from './fixtures'

const mark = (id: string, at: number, label = ''): Marker => ({ id, at, label, kind: 'marker' })
let sent: Op[][] = []
const st = () => useStudio.getState()

function open(markers: Marker[] = []) {
  const fx = buildFixture()
  const seq = { ...fx.sequences.get(fx.seqId)!, markers }
  sent = []
  useMarks.setState({ open: null })
  useStudio.setState({
    project: fx.project, sequences: new Map([[seq.id, seq], ['other', { ...seq, id: 'other', markers: [] }]]), currentSequence: seq.id, playhead: 0, controlEdit: null,
    range: null, loop: false, agentWork: { editing: [], stopped: null }, applyLocal: async (ops: Op[]) => void sent.push(ops),
  })
  return seq.id
}

describe('markers', () => {
  beforeEach(() => void open())

  it('M puts a marker at the playhead, as one edit', () => {
    const seq = st().currentSequence
    st().setPlayhead(42)
    addMarkerAtPlayhead()
    expect(sent).toEqual([[{ op: 'addMarker', sequence: seq, marker: { id: expect.any(String), at: 42, label: '', kind: 'marker' } }]])
  })

  it('on a frame that has a marker it opens that one instead of putting a second on it', () => {
    open([mark('m1', 42)])
    st().setPlayhead(42)
    addMarkerAtPlayhead()
    expect(sent).toEqual([])
    expect(useMarks.getState().open).toBe('m1')
  })

  it('waits while an agent works', () => {
    useStudio.setState({ agentWork: { editing: [{ actor: 'a', runId: 'r', description: '', sinceSec: 0 }], stopped: null } })
    addMarkerAtPlayhead()
    expect(sent).toEqual([])
  })

  it('next and previous go to the nearest marker either way, whatever their order in the file, and stay at the last', () => {
    open([mark('c', 90), mark('a', 10), mark('b', 40)])
    nextMark()
    expect(st().playhead).toBe(10)
    nextMark()
    nextMark()
    nextMark()
    expect(st().playhead).toBe(90)
    prevMark()
    expect(st().playhead).toBe(40)
  })

  it('only those in sight are drawn, from the left, a name where it has room before the next', () => {
    const view = { startFrame: 100, framesPerPx: 1, scrollY: 0 }
    const shown = marksInSight([mark('far', 900, 'Far'), mark('b', 220, 'B'), mark('a', 200, 'Long name'), mark('before', 50, 'x'), mark('n', 300)], view, 400)
    expect(shown.map((s) => [s.marker.id, s.x])).toEqual([['a', 100], ['b', 120], ['n', 200]])
    // 20 px to the next marker: no room for a name.
    expect(shown[0]!.room).toBe(0)
    expect(shown[1]!.room).toBeGreaterThan(40)
  })

  it('a name just before the next marker out of sight still has that room only', () => {
    const view = { startFrame: 0, framesPerPx: 1, scrollY: 0 }
    expect(marksInSight([mark('a', 380, 'Name'), mark('b', 410)], view, 400)[0]!.room).toBeLessThan(24)
  })

  it('a name ends before an end of the range, so that can be taken', () => {
    const view = { startFrame: 0, framesPerPx: 1, scrollY: 0 }
    const room = (...ends: number[]) => marksInSight([mark('a', 100, 'Name'), mark('b', 300)], view, 400, ends)[0]!.room
    expect(room()).toBe(185)
    // The one before it does not count; its name starts 8 px after the marker and stops 2 before the end.
    expect(room(50, 200)).toBe(90)
    expect(room(110)).toBe(0)
  })
})

describe('the in / out range', () => {
  beforeEach(() => void open())
  const at = (f: number) => st().setPlayhead(f)

  it('I and O take the playhead; one alone runs from the start or to the end of the video (400)', () => {
    at(50)
    setRangeIn()
    expect(st().range).toEqual({ in: 50, out: 400 })
    at(120)
    setRangeOut()
    expect(st().range).toEqual({ in: 50, out: 120 })
    clearRange()
    expect(st().range).toBeNull()
    setRangeOut()
    expect(st().range).toEqual({ in: 0, out: 120 })
  })

  it('an in point past the out point drops the old out point, and the other way round', () => {
    useStudio.setState({ range: { in: 50, out: 120 } })
    at(200)
    setRangeIn()
    expect(st().range).toEqual({ in: 200, out: 400 })
    at(100)
    setRangeOut()
    expect(st().range).toEqual({ in: 0, out: 100 })
  })

  it('is never empty, and an out point on the last frame takes that frame in', () => {
    at(0)
    setRangeOut()
    expect(st().range).toEqual({ in: 0, out: 1 })
    at(399)
    setRangeOut()
    expect(st().range).toEqual({ in: 0, out: 400 })
    at(900)
    setRangeIn()
    expect(st().range).toEqual({ in: 900, out: 901 })
  })

  it('belongs to its sequence: another one has its own, and coming back finds it again', () => {
    const seq = st().currentSequence!
    useStudio.setState({ range: { in: 50, out: 120 } })
    st().setCurrentSequence('other')
    expect(st().range).toBeNull()
    useStudio.setState({ range: { in: 1, out: 2 } })
    st().setCurrentSequence(seq)
    expect(st().range).toEqual({ in: 50, out: 120 })
    useStudio.setState({ project: { ...st().project!, id: 'p2' } as Project })
    expect(st().range).toBeNull()
  })

  it('a dragged end stops one frame from the other and at frame 0', () => {
    const r = { in: 50, out: 120 }
    expect(withEdge(r, 'in', 300)).toEqual({ in: 119, out: 120 })
    expect(withEdge(r, 'in', -4)).toEqual({ in: 0, out: 120 })
    expect(withEdge(r, 'out', 3)).toEqual({ in: 50, out: 51 })
  })

  it('what plays: the range up to the end of the video, or all of it when the range lies after it', () => {
    expect(playSpan(null, 400)).toEqual({ from: 0, to: 400 })
    expect(playSpan({ in: 50, out: 120 }, 400)).toEqual({ from: 50, to: 120 })
    expect(playSpan({ in: 350, out: 900 }, 400)).toEqual({ from: 350, to: 400 })
    expect(playSpan({ in: 500, out: 900 }, 400)).toEqual({ from: 0, to: 400 })
  })

  it('loop is a switch', () => {
    toggleLoop()
    expect(st().loop).toBe(true)
    toggleLoop()
    expect(st().loop).toBe(false)
  })
})

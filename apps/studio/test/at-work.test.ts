// @vitest-environment jsdom
import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { EVERY_MS, tellAtWork } from '../src/atWork'
import { useStudio } from '../src/store'

let sent: { type: string; sequence: string; at: number }[] = []
let stop: () => void

beforeEach(() => {
  vi.useFakeTimers()
  sent = []
  useStudio.setState({ project: { id: 'p' } as never, currentSequence: 'main', playhead: 12, playing: false })
  stop = tellAtWork(useStudio, (m) => sent.push(JSON.parse(m) as (typeof sent)[0]))
})
afterEach(() => {
  stop()
  vi.useRealTimers()
  useStudio.setState({ project: null, playing: false, playhead: 0 })
})

const move = (): boolean => window.dispatchEvent(new Event('pointermove'))

test('the first touch is told at once, the last one within a few seconds, and then nothing', () => {
  move()
  expect(sent).toEqual([{ type: 'here', sequence: 'main', at: 12 }])
  useStudio.setState({ playhead: 40 })
  move()
  move()
  expect(sent).toHaveLength(1)
  vi.advanceTimersByTime(EVERY_MS)
  expect(sent.map((s) => s.at)).toEqual([12, 40])
  vi.advanceTimersByTime(EVERY_MS * 4)
  expect(sent).toHaveLength(2)
})

test('playing is told for as long as it goes on', () => {
  useStudio.setState({ playing: true })
  vi.advanceTimersByTime(EVERY_MS * 3)
  expect(sent).toHaveLength(4)
  useStudio.setState({ playing: false })
  vi.advanceTimersByTime(EVERY_MS * 4)
  expect(sent).toHaveLength(5)
})

test('on the home screen nothing is told', () => {
  useStudio.setState({ project: null })
  move()
  vi.advanceTimersByTime(EVERY_MS * 2)
  expect(sent).toHaveLength(0)
})

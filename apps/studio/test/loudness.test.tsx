// The loudness of the whole video in the mixer: measured when asked, faded after an edit, and what the export is made to.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react'
import type { Op } from '@ovs/project'
import { api } from '../src/api'
import { Loudness } from '../src/sound/Loudness'
import { useStudio } from '../src/store'
import { buildFixture } from './fixtures'

let mix: Record<string, unknown>
let sent: Op[][]
const Shown = () => {
  const project = useStudio((s) => s.project)!
  return <Loudness project={project} sequence="q" />
}
const wait = (ms: number) => act(async () => void (await vi.advanceTimersByTimeAsync(ms)))
const edit = () => act(() => useStudio.setState((s) => ({ project: { ...s.project! } })))
beforeEach(() => {
  vi.useFakeTimers()
  const fx = buildFixture()
  sent = []
  mix = { state: 'none', target: -14 }
  useStudio.setState({ project: fx.project, sequences: fx.sequences, currentSequence: fx.seqId, applyLocal: vi.fn(async (ops: Op[]) => void sent.push(ops)) })
  vi.spyOn(api, 'get').mockImplementation(async () => mix as never)
  vi.spyOn(api, 'post').mockImplementation(async () => (mix = { state: 'making', job: 'j', target: -14 }) as never)
})
afterEach(() => {
  cleanup()
  vi.useRealTimers()
  vi.restoreAllMocks()
})

describe('the loudness of the video', () => {
  it('is measured when asked, and is old after an edit until it is known again', async () => {
    render(<Shown />)
    await wait(500)
    expect(screen.getByRole('status').textContent).toBe('Not measured')
    expect(api.post).not.toHaveBeenCalled()
    fireEvent.click(screen.getByRole('button', { name: 'Measure' }))
    await wait(10)
    expect(screen.getByRole('status').textContent).toBe('Measuring…')
    mix = { state: 'ready', lufs: -19.62, truePeak: -3, target: -14 }
    await wait(600)
    expect(screen.getByRole('status').textContent).toBe('-19.6 LUFS')
    mix = { state: 'none', target: -14 }
    edit()
    await wait(500)
    expect(screen.getByRole('status').className).toContain('old')
    // An undo: the core still knows the sound as it was.
    mix = { state: 'ready', lufs: -19.62, truePeak: -3, target: -14 }
    edit()
    await wait(500)
    expect(screen.getByRole('status').className).not.toContain('old')
  })
  it('another sequence does not show the loudness of the one before', async () => {
    mix = { state: 'ready', lufs: -19.62, truePeak: -3, target: -14 }
    const project = useStudio.getState().project!
    const { rerender } = render(<Loudness project={project} sequence="q" />)
    await wait(500)
    expect(screen.getByRole('status').textContent).toBe('-19.6 LUFS')
    mix = { state: 'none', target: -14 }
    rerender(<Loudness project={project} sequence="r" />)
    expect(screen.getByRole('status').textContent).toBe('Not measured')
    await wait(500)
    expect(screen.getByRole('status').textContent).toBe('Not measured')
  })
  it('says so when it could not be measured, and lets one try again', async () => {
    render(<Shown />)
    fireEvent.click(screen.getByRole('button', { name: 'Measure' }))
    await wait(10)
    mix = { state: 'none', target: -14 }
    await wait(600)
    expect(screen.getByRole('status').textContent).toBe('Did not work')
    expect(screen.getByRole('button', { name: 'Again' })).toBeTruthy()
  })
  it("starts at YouTube's loudness; another is one click and one edit", () => {
    render(<Shown />)
    expect((screen.getByRole('radio', { name: 'YouTube' }) as HTMLInputElement).checked).toBe(true)
    fireEvent.click(screen.getByRole('radio', { name: 'TV' }))
    fireEvent.click(screen.getByRole('radio', { name: 'As mixed' }))
    expect(sent).toEqual([[{ op: 'setLoudness', lufs: -23 }], [{ op: 'setLoudness', lufs: null }]])
  })
})

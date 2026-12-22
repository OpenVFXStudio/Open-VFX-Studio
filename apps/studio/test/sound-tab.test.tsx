// The Sound tab's sections (sound/SoundSections.tsx): pan, tone and voice of the selected clip.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import type { ClipItem, ClipSound, Op, Sequence } from '@ovs/project'
import { api } from '../src/api'
import { resetSpeedMedia } from '../src/preview/Preview'
import { PanSection, ToneSection, VoiceSection } from '../src/sound/SoundSections'
import { soundClipOf } from '../src/sound/inspected'
import { useStudio } from '../src/store'
import { buildFixture } from './fixtures'

const clip = (id: string, asset: string, start: number, sound?: ClipSound): ClipItem => ({ id, type: 'clip', start, version: 3, asset, in: 0, out: 30, volumeDb: 0, transform: { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 }, ...(sound ? { sound } : {}) })
let sent: Op[][]
let seq: Sequence
beforeEach(() => {
  const fx = buildFixture()
  const a = Object.values(fx.project.assets)[0]!
  const project = { ...fx.project, assets: { m: { ...a, id: 'm', kind: 'audio' as const, hasAudio: true }, still: { ...a, id: 'still', kind: 'image' as const, hasAudio: false } } }
  seq = { ...fx.sequences.get(fx.seqId)!, tracks: [{ id: 'A', kind: 'audio', name: 'A', muted: false, items: [clip('x', 'm', 0, { pan: 0.5, low: 3, denoise: 0.4 }), clip('y', 'm', 30, { pan: -1, high: 2 }), clip('z', 'm', 60, { low: 3, denoise: 0.4 })] }, { id: 'V', kind: 'video', name: 'V', muted: false, items: [clip('s', 'still', 0)] }] }
  sent = []
  useStudio.setState({ project, sequences: new Map([[seq.id, seq]]), currentSequence: seq.id, selection: ['x'], applyLocal: vi.fn(async (ops: Op[]) => void sent.push(ops)) })
})
afterEach(() => {
  cleanup()
  resetSpeedMedia()
  vi.restoreAllMocks()
})
const slider = (name: string) => screen.getByRole('slider', { name }) as HTMLInputElement
const drag = (name: string, to: number) => {
  fireEvent.change(slider(name), { target: { value: String(to) } })
  fireEvent.pointerUp(slider(name))
}
const edit = (item: string, sound: unknown) => ({ op: 'setItem', sequence: seq.id, item, patch: { sound }, expect: 3 })

describe('the Sound tab', () => {
  it('is about a selected clip with sound', () => {
    expect(soundClipOf(useStudio.getState())?.item.id).toBe('x')
    useStudio.setState({ selection: ['s'] })
    expect(soundClipOf(useStudio.getState())).toBeNull()
    const { container } = render(<><PanSection /><ToneSection /><VoiceSection /></>)
    expect(container.childElementCount).toBe(0)
  })

  it('each setting is one edit of that setting alone', () => {
    vi.spyOn(api, 'get').mockResolvedValue({ state: 'making' })
    render(<><PanSection /><ToneSection /><VoiceSection /></>)
    expect([slider('Left / right').value, slider('Bass').value, slider('Remove noise').value, slider('Clarity').value]).toEqual(['50', '3', '40', '0'])
    drag('Left / right', -30)
    drag('Bass', -4.5)
    drag('Clarity', 60)
    expect(sent).toEqual([[edit('x', { pan: -0.3 })], [edit('x', { low: -4.5 })], [edit('x', { clarity: 0.6 })]])
    fireEvent.click(screen.getAllByRole('button', { name: 'Reset' })[0]!)
    expect(sent.at(-1)).toEqual([edit('x', { low: 0, mid: 0, high: 0 })])
  })

  it('gives the other clips of the track the same settings, off ones too, and leaves their pan', () => {
    vi.spyOn(api, 'get').mockResolvedValue({ state: 'making' })
    render(<VoiceSection />)
    fireEvent.click(screen.getByRole('button', { name: 'Use for the whole track' }))
    expect(sent).toEqual([[edit('y', { low: 3, mid: 0, high: 0, even: 0, clarity: 0, denoise: 0.4 })]])
  })

  it('asks for the sound at once and says so until it is made', async () => {
    let ready = false
    const get = vi.spyOn(api, 'get').mockImplementation(async () => (ready ? { state: 'ready', path: 'cache/speed/a.wav' } : { state: 'making', job: 'j' }) as never)
    render(<><ToneSection /><VoiceSection /></>)
    expect(screen.getAllByRole('status')).toHaveLength(1)
    expect(screen.getByRole('status').textContent).toMatch(/Making the sound/)
    await waitFor(() => expect(get).toHaveBeenCalledWith(expect.stringMatching(/^\/api\/speed\/sound\?.*item=x&speed=null.*tone=%7B%22low%22%3A3%2C%22denoise%22%3A0.4%7D$/)))
    ready = true
    await waitFor(() => expect(screen.queryByRole('status')).toBeNull(), { timeout: 3000 })
  })

  it('waits while an agent edits', () => {
    vi.spyOn(api, 'get').mockResolvedValue({ state: 'making' })
    render(<ToneSection />)
    act(() => useStudio.setState({ agentWork: { ...useStudio.getState().agentWork, editing: ['r'] } } as never))
    expect(slider('Bass').disabled).toBe(true)
  })
})

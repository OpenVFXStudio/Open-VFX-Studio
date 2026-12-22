// The Sound tab's sections (sound/SoundSections.tsx): pan, tone and voice of the selected clip.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import type { ClipItem, ClipSound, Op, Sequence } from '@ovs/project'
import { api } from '../src/api'
import { resetSpeedMedia } from '../src/preview/Preview'
import { layersAt, speedRequest } from '../src/preview/player'
import { NoiseSection } from '../src/sound/NoiseSection'
import { DuckSection, PanSection, ToneSection, VoiceSection } from '../src/sound/SoundSections'
import { soundClipOf } from '../src/sound/inspected'
import { useStudio } from '../src/store'
import { buildFixture } from './fixtures'

const clip = (id: string, asset: string, start: number, sound?: ClipSound): ClipItem => ({ id, type: 'clip', start, version: 3, asset, in: 0, out: 30, volumeDb: 0, transform: { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 }, ...(sound ? { sound } : {}) })
const NOISE = { unsteady: null, model: null, cleaned: { everyone: false, oneVoice: false }, older: false, seconds: { everyone: null, oneVoice: null } }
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
    vi.spyOn(api, 'get').mockImplementation(async (url: string) => (url.startsWith('/api/noise?') ? NOISE : { state: 'making' }) as never)
    render(<><PanSection /><NoiseSection /><ToneSection /><VoiceSection /></>)
    expect([slider('Left / right').value, slider('Bass').value, slider('Hum and hiss').value, slider('Clarity').value]).toEqual(['50', '3', '40', '0'])
    drag('Left / right', -30)
    drag('Bass', -4.5)
    drag('Clarity', 60)
    expect(sent).toEqual([[edit('x', { pan: -0.3 })], [edit('x', { low: -4.5 })], [edit('x', { clarity: 0.6 })]])
    fireEvent.click(screen.getAllByRole('button', { name: 'Reset' })[1]!)
    expect(sent.at(-1)).toEqual([edit('x', { low: 0, mid: 0, high: 0 })])
    fireEvent.click(screen.getAllByRole('button', { name: 'Reset' })[0]!)
    expect(sent.at(-1)).toEqual([edit('x', { denoise: 0 })])
  })

  it('gives the other clips of the track the same settings, off ones too, and leaves their pan', () => {
    vi.spyOn(api, 'get').mockImplementation(async (url: string) => (url.startsWith('/api/noise?') ? NOISE : { state: 'making' }) as never)
    render(<VoiceSection />)
    fireEvent.click(screen.getByRole('button', { name: 'Apply to track' }))
    expect(sent).toEqual([[edit('y', { low: 3, mid: 0, high: 0, even: 0, clarity: 0, denoise: 0.4 })]])
  })

  it('asks for the sound at once and says so until it is made', async () => {
    let ready = false
    const get = vi.spyOn(api, 'get').mockImplementation(async (url: string) => (url.startsWith('/api/noise?') ? NOISE : ready ? { state: 'ready', path: 'cache/speed/a.wav' } : { state: 'making', job: 'j' }) as never)
    render(<><NoiseSection /><ToneSection /><VoiceSection /></>)
    expect(screen.getAllByRole('status')).toHaveLength(1)
    expect(screen.getByRole('status').textContent).toMatch(/Making the sound/)
    await waitFor(() => expect(get).toHaveBeenCalledWith(expect.stringMatching(/^\/api\/speed\/sound\?.*item=x&speed=null.*tone=%7B%22low%22%3A3%2C%22denoise%22%3A0.4%7D$/)))
    ready = true
    await waitFor(() => expect(screen.queryByRole('status')).toBeNull(), { timeout: 3000 })
  })

  it('says what Hum and hiss is for, and names the other tool when the noise comes and goes', async () => {
    let unsteady: boolean | null = null
    let ready = false
    vi.spyOn(api, 'get').mockImplementation(async (url: string) => (url.startsWith('/api/noise?') ? { ...NOISE, unsteady } : ready ? { state: 'ready', path: 'cache/speed/a.wav' } : { state: 'making', job: 'j' }) as never)
    render(<NoiseSection />)
    expect(screen.getByText(/^For steady noise/)).toBeTruthy()
    // Measured when the sound is made: asked again then.
    unsteady = true
    ready = true
    await waitFor(() => expect(screen.getByText(/Remove noise is the tool/)).toBeTruthy(), { timeout: 3000 })
    expect(screen.queryByText(/^For steady noise/)).toBeNull()
  })

  it('plays the clip without its noise tools while Before is on', () => {
    vi.spyOn(api, 'get').mockImplementation(async (url: string) => (url.startsWith('/api/noise?') ? NOISE : { state: 'making' }) as never)
    const { unmount } = render(<NoiseSection />)
    const asked = (frame: number) => decodeURIComponent(speedRequest(layersAt(frame).find((l) => l.type === 'audio')!) ?? '')
    expect(asked(5)).toMatch(/tone={"low":3,"denoise":0.4}$/)
    const before = screen.getByRole('button', { name: 'Before' })
    fireEvent.click(before)
    expect(before.getAttribute('aria-pressed')).toBe('true')
    expect(asked(5)).toMatch(/tone={"low":3}&without=noise$/)
    // Only this clip, and only while its panel is there.
    expect(asked(65)).toMatch(/tone={"low":3,"denoise":0.4}$/)
    unmount()
    expect(asked(5)).toMatch(/tone={"low":3,"denoise":0.4}$/)
  })

  it('lets the track step back under speech: for the tracks named so, by how much and how fast', () => {
    const music = { ...seq.tracks[0]!, name: 'Music' }
    const more = [{ id: 'N', kind: 'audio', name: 'Narration', muted: false, items: [clip('n', 'm', 0)] }, { id: 'F', kind: 'audio', name: 'Sounds', muted: false, items: [clip('f', 'm', 0)] }] as Sequence['tracks']
    const show = (duck?: object) => act(() => useStudio.setState({ sequences: new Map([[seq.id, { ...seq, tracks: [duck ? { ...music, duck: duck as never } : music, ...more] }]]) }))
    const op = (duck: unknown) => [{ op: 'setTrack', sequence: seq.id, track: 'A', patch: { duck } }]
    show()
    render(<DuckSection />)
    const on = screen.getByRole('switch', { name: 'Make this track quieter while someone speaks' }) as HTMLInputElement
    fireEvent.click(on)
    expect(sent).toEqual([op({ by: 12, fade: 0.5, under: ['N'] })])
    show({ by: 12, fade: 0.5, under: ['N'] })
    expect(on.checked).toBe(true)
    drag('How much', 18)
    expect(sent.at(-1)).toEqual(op({ by: 18, fade: 0.5, under: ['N'] }))
    // The only one stays: a track that steps back for nobody is one that is off.
    expect((screen.getByRole('checkbox', { name: /Narration/ }) as HTMLInputElement).disabled).toBe(true)
    fireEvent.click(screen.getByRole('checkbox', { name: /Sounds/ }))
    expect(sent.at(-1)).toEqual(op({ by: 12, fade: 0.5, under: ['N', 'F'] }))
    show({ by: 12, fade: 0.5 })
    expect(screen.getAllByRole('checkbox').map((c) => (c as HTMLInputElement).checked)).toEqual([true, true])
    fireEvent.click(on)
    expect(sent.at(-1)).toEqual(op(null))
  })

  it('waits while an agent edits', () => {
    vi.spyOn(api, 'get').mockImplementation(async (url: string) => (url.startsWith('/api/noise?') ? NOISE : { state: 'making' }) as never)
    render(<ToneSection />)
    act(() => useStudio.setState({ agentWork: { ...useStudio.getState().agentWork, editing: ['r'] } } as never))
    expect(slider('Bass').disabled).toBe(true)
  })
})

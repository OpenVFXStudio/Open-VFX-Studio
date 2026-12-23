// @vitest-environment jsdom
// "From speech" in the Captions panel: a speech model that is here writes captions for the clips selected or the whole
// timeline that is open; without one the button says what it needs, and nothing is downloaded.
import { act, cleanup, fireEvent, render, screen, within } from '@testing-library/react'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import * as P from '@ovs/project'
import { api } from '../src/api'
import { forgetModels, useNeeds } from '../src/needs/state'
import { HUMAN, useStudio } from '../src/store'
import { CaptionsPanel } from '../src/words/CaptionsPanel'
import { useWriting } from '../src/words/speech'

const first = useStudio.getState()
const speech = { id: 'hears', name: 'Hears', kind: 'captions', installed: true, capabilities: ['speech-to-text'], inputs: [{ id: 'sound', type: 'asset', label: 'Sound' }] }
const file = (id: string, hasAudio = true) => ({ id, path: `${id}.mp4`, kind: 'video', durationFrames: 900, srcFps: 30, width: 16, height: 9, hasAudio, vfr: false, proxy: null, meta: {} }) as unknown as P.Asset
const clip = (id: string, asset: string, start: number, len: number, o: Partial<P.ClipItem> = {}) => ({ id, type: 'clip', start, version: 1, asset, in: 0, out: len, volumeDb: 0, transform: P.DEFAULT_TRANSFORM, ...o }) as P.ClipItem
let post: ReturnType<typeof vi.spyOn>

async function open(models: unknown[], items: P.ClipItem[], captions: P.CaptionItem[] = []) {
  vi.spyOn(api, 'get').mockImplementation((async () => ({ gpu: { vendor: 'none', name: '', vramGb: 0 }, models })) as never)
  let n = 0
  post = vi.spyOn(api, 'post').mockImplementation((async () => ({ id: `j${++n}`, kind: 'generate', state: 'queued', log: [], result: null })) as never) as never
  const made = P.createProject('T')
  // Not the main timeline: captions land in the one that is open.
  const seq = { ...made.sequence, id: 'open', tracks: [{ id: 'V1', kind: 'video' as const, name: 'V1', muted: false, items }, ...(captions.length ? [{ id: 'K', kind: 'caption' as const, name: 'K', muted: false, items: captions }] : [])] }
  useStudio.setState({ ...first, project: { ...made.project, assets: { talk: file('talk'), more: file('more'), mute: file('mute', false) } }, sequences: new Map([[made.sequence.id, made.sequence], ['open', seq]]), currentSequence: 'open', selection: [], jobs: [] } as never)
  await act(async () => void render(<CaptionsPanel />))
}
const button = () => screen.getByRole('button', { name: 'From speech' }) as HTMLButtonElement
const press = () => act(async () => void fireEvent.click(button()))

beforeEach(() => {
  forgetModels()
  useWriting.setState({ jobs: [] })
})
afterEach(() => {
  cleanup()
  vi.restoreAllMocks()
  useStudio.setState(first, true)
})

describe('From speech', () => {
  it('writes captions for every file heard on the timeline that is open', async () => {
    await open([{ ...speech, id: 'other', installed: false }, speech], [clip('a', 'talk', 0, 90), clip('b', 'more', 90, 200), clip('c', 'mute', 300, 30), clip('d', 'talk', 400, 30, { audio: false })])
    expect(button().title).toBe('Writes down what is said on the timeline')
    await press()
    expect(post.mock.calls).toEqual(['more', 'talk'].map((f) => ['/api/generate', { model: 'hears', inputs: { sound: f }, sequence: 'open', actor: HUMAN }]))
    // Not twice while it writes.
    expect(button().disabled).toBe(true)
    act(() => useStudio.setState((s) => ({ jobs: s.jobs.map((j) => ({ ...j, state: 'done', result: { captions: 2 } })) })))
    expect(button().disabled).toBe(false)
    expect(useStudio.getState().toast).toBeNull()
  })

  it('for the clips selected when some are, and says when nobody speaks in them', async () => {
    await open([speech], [clip('a', 'talk', 0, 90), clip('b', 'talk', 90, 90)])
    act(() => useStudio.setState({ selection: ['b'] }))
    expect(button().title).toBe('Writes down what is said in the selected clip')
    await press()
    expect(post.mock.calls).toEqual([['/api/generate', { model: 'hears', inputs: { sound: 'talk' }, sequence: 'open', clips: ['b'], actor: HUMAN }]])
    act(() => useStudio.setState((s) => ({ jobs: s.jobs.map((j) => ({ ...j, state: 'done', result: { captions: 0 } })) })))
    expect(useStudio.getState().toast).toBe('No speech was found, so no captions were added.')
  })

  it('is off when nothing on the timeline has sound', async () => {
    await open([speech], [clip('c', 'mute', 0, 30)])
    expect(button().disabled).toBe(true)
    expect(button().title).toBe('No clip on the timeline has sound')
  })

  it('without a speech model says so and opens the card; nothing is asked for', async () => {
    await open([], [clip('a', 'talk', 0, 90)])
    screen.getByRole('button', { name: 'From speech: needs a model' })
    await press()
    expect(useNeeds.getState().need).toEqual({ tool: 'From speech', job: 'speech-to-text' })
    expect(post).not.toHaveBeenCalled()
  })

  const line = (id: string, start: number, o: Partial<P.CaptionItem> = {}): P.CaptionItem => ({ id, type: 'caption', start, version: 1, duration: 30, text: 'Hi', style: 'default', ...o })
  const again = async () => {
    fireEvent.click(screen.getByRole('button', { name: 'More' }))
    await act(async () => void fireEvent.click(screen.getByRole('menuitem', { name: 'From speech' })))
  }

  it('is in the menu once there are lines; those a model wrote make room without a question', async () => {
    await open([speech], [clip('a', 'talk', 0, 90)], [line('k', 0, { heard: 'talk' }), line('title', 200)])
    await again()
    expect(screen.queryByRole('alertdialog')).toBeNull()
    expect(post.mock.calls).toEqual([['/api/generate', { model: 'hears', inputs: { sound: 'talk' }, sequence: 'open', actor: HUMAN }]])
  })

  it('asks before lines somebody typed or changed go: Replace, New track, or nothing', async () => {
    await open([speech], [clip('a', 'talk', 0, 90)], [line('k', 0), line('l', 40, { heard: 'talk' }), line('title', 200)])
    const box = () => screen.queryByRole('alertdialog', { name: 'From speech' })
    await again()
    expect(box()!.textContent).toContain('1 line here was typed or changed by hand.')
    fireEvent.keyDown(document.activeElement!, { key: 'Escape' })
    expect(post).not.toHaveBeenCalled()
    for (const [name, typed] of [['Replace', 'replace'], ['New track', 'newTrack']] as const) {
      post.mockClear()
      act(() => useWriting.setState({ jobs: [] }))
      await again()
      await act(async () => void fireEvent.click(within(box()!).getByRole('button', { name })))
      expect(post.mock.calls).toEqual([['/api/generate', { model: 'hears', inputs: { sound: 'talk' }, sequence: 'open', typed, actor: HUMAN }]])
    }
  })
})

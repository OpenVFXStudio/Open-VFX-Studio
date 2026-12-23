// A voice recorded while the timeline plays (spec: 2026-12-23-voice-while-watching): the button beside Play and Shift+R,
// the countdown and the bar on the picture, the preview that plays silent from the playhead and tells the core when its
// clock began, Stop, and what is said when it went wrong. The microphone is a made one.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { Preview, resetSpeedMedia } from '../src/preview/Preview'
import { usePreviewPrefs } from '../src/preview/prefs'
import { useStudio } from '../src/store'
import { useCommandKeys } from '../src/timeline/commands'
import type { RecordingView } from '../src/recorder/bridge'
import { en } from '../src/i18n/en'
import { voiceMic } from '../src/voice/take'
import { buildFixture } from './fixtures'

let posts: { url: string; body: any }[] = []
let live: ((v: { count: number; level: number }) => void) | null = null
let start: ReturnType<typeof vi.fn>
let getUserMedia: ReturnType<typeof vi.fn>
let seqId = ''

const view = (over: Partial<RecordingView> = {}): RecordingView => ({
  id: 'v1', phase: 'countdown', by: { kind: 'human', name: 'user' }, note: null,
  sources: { screen: null, systemSound: false, webcam: null, mic: { id: 'default', name: 'USB Mic' } },
  timeline: true, sequence: seqId, dir: 'media/recordings/x', askedAt: 1, startedAt: null, reason: null, error: null, utcOffsetMin: 540,
  result: null, elapsedMs: 0, at: 1, voice: { at: 150 }, ...over,
})
const now = (v: RecordingView | null) => act(() => useStudio.getState().handleEvent({ type: 'recording', recording: v, recorder: true } as any))
const posted = (end: string) => posts.filter((p) => p.url.endsWith(end))

function Window() {
  useCommandKeys()
  return <Preview />
}

beforeEach(() => {
  posts = []
  live = null
  localStorage.clear()
  const fx = buildFixture()
  seqId = fx.seqId
  start = vi.fn(async () => ({ ok: true, status: 200, body: {} }))
  ;(window as any).ovsDesktop = {
    shell: 'electron',
    recorder: { sources: vi.fn(), answer: vi.fn(), start, onLive: (cb: typeof live) => ((live = cb), () => (live = null)) },
  }
  getUserMedia = vi.fn(async () => ({ getTracks: () => [{ stop: vi.fn() }] }))
  Object.defineProperty(navigator, 'mediaDevices', {
    configurable: true,
    value: {
      getUserMedia,
      enumerateDevices: async () => [
        { deviceId: 'default', kind: 'audioinput', label: 'Default - USB Mic' },
        { deviceId: 'mic2', kind: 'audioinput', label: 'Headset' },
      ],
    },
  })
  vi.stubGlobal('fetch', async (url: string, init?: { method?: string; body?: string }) => {
    const u = String(url)
    if (init?.method === 'POST') posts.push({ url: u, body: JSON.parse(init.body ?? '{}') })
    return new Response(JSON.stringify(u === '/api/session' ? { mediaToken: 't' } : { jobs: [], comments: [], history: { entries: [], runs: [] }, agents: [] }), { status: 200 })
  })
  HTMLMediaElement.prototype.pause = () => undefined
  HTMLMediaElement.prototype.play = async () => undefined
  resetSpeedMedia()
  useStudio.setState({ project: fx.project, sequences: fx.sequences, currentSequence: fx.seqId, playhead: 150, comments: [], selection: [], recording: null, recorderAvailable: true, loop: false, range: null, toast: null })
})
afterEach(() => {
  cleanup()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
  delete (window as any).ovsDesktop
  delete (navigator as any).mediaDevices
  useStudio.setState({ project: null, sequences: new Map(), currentSequence: null, recording: null, recorderAvailable: false, toast: null })
})

describe('the button', () => {
  it('records the microphone alone from the playhead; Shift+R does the same', async () => {
    render(<Window />)
    fireEvent.click(screen.getByRole('button', { name: en.voice.record }))
    await waitFor(() => expect(start).toHaveBeenCalledTimes(1))
    expect(start.mock.calls[0]![0]).toMatchObject({ sources: { screen: 'none', systemSound: false, mic: 'default' }, voice: { at: 150 }, sequence: seqId, timeline: true })
    fireEvent.keyDown(window, { key: 'R', code: 'KeyR', shiftKey: true })
    await waitFor(() => expect(start).toHaveBeenCalledTimes(2))
  })

  it('is not there without the desktop app’s recorder, and waits while something else is recorded', () => {
    const { unmount } = render(<Window />)
    now(view({ phase: 'recording', voice: null }))
    expect(screen.getByRole('button', { name: en.voice.record })).toHaveProperty('disabled', true)
    unmount()
    useStudio.setState({ recorderAvailable: false, recording: null })
    render(<Window />)
    expect(screen.queryByRole('button', { name: en.voice.record })).toBeNull()
  })

  it('the arrow chooses the microphone, which is kept for voices only', async () => {
    render(<Window />)
    fireEvent.click(screen.getByRole('button', { name: en.voice.which }))
    const select = await screen.findByRole('combobox', { name: en.recording.mic })
    await waitFor(() => expect(getUserMedia).toHaveBeenCalledWith({ audio: { deviceId: { exact: 'default' }, echoCancellation: false, noiseSuppression: false, autoGainControl: false } }))
    fireEvent.change(select, { target: { value: 'mic2' } })
    expect(voiceMic()).toEqual({ id: 'mic2', name: 'Headset' })
    fireEvent.pointerDown(document.body)
    await waitFor(() => expect(screen.queryByRole('dialog', { name: en.voice.which })).toBeNull())
    fireEvent.click(screen.getByRole('button', { name: en.voice.record }))
    await waitFor(() => expect(start.mock.calls[0]![0].sources.mic).toBe('mic2'))
  })

  it('says it when Windows forbids the microphone', async () => {
    getUserMedia.mockRejectedValue(Object.assign(new Error('Permission denied by system'), { name: 'NotAllowedError' }))
    render(<Window />)
    fireEvent.click(screen.getByRole('button', { name: en.voice.which }))
    expect(await screen.findByText(en.recording.noPermission('mic'))).toBeTruthy()
  })
})

describe('while it is recorded', () => {
  it('counts down on the still picture, silent, then plays from there past the end and says when', async () => {
    // The screen's frames and the clock they are read by are turned by hand: how fast this machine is does not matter.
    let clock = 0
    let nr = 0
    const frames = new Map<number, FrameRequestCallback>()
    vi.stubGlobal('requestAnimationFrame', (on: FrameRequestCallback) => (frames.set(++nr, on), nr))
    vi.stubGlobal('cancelAnimationFrame', (id: number) => void frames.delete(id))
    vi.spyOn(performance, 'now').mockImplementation(() => clock)
    const pass = (ms: number) =>
      act(() => {
        clock += ms
        const due = [...frames.values()]
        frames.clear()
        for (const on of due) on(clock)
      })
    useStudio.setState({ loop: true, range: { start: 0, end: 160 } as any })
    render(<Window />)
    now(view())
    expect(usePreviewPrefs.getState().hushed).toBe(true)
    act(() => live!({ count: 3, level: 0.4 }))
    expect(screen.getByText('3')).toBeTruthy()
    expect(screen.getByRole('meter').getAttribute('aria-valuenow')).toBe('0.4')
    expect(useStudio.getState().playing).toBe(false)
    const before = Date.now()
    now(view({ phase: 'recording', startedAt: 2 }))
    expect(useStudio.getState().playing).toBe(true)
    await waitFor(() => expect(posted('/api/recordings/v1/played')).toHaveLength(1))
    expect(posted('/played')[0]!.body.at).toBeGreaterThanOrEqual(before)
    // Past the range's end, with Loop on.
    for (let i = 0; i < 10; i++) pass(100)
    expect(useStudio.getState().playhead).toBe(150 + useStudio.getState().project!.fps)
    expect(screen.queryByText('3')).toBeNull()
  })

  it('nobody moves the playhead under the speaker; Space, Escape, K and Shift+R stop it, once', () => {
    render(<Window />)
    now(view({ phase: 'recording' }))
    const at = useStudio.getState().playhead
    act(() => {
      useStudio.getState().setPlayhead(5)
      useStudio.getState().setCurrentSequence('other')
    })
    expect(useStudio.getState().playhead).toBeGreaterThanOrEqual(at)
    expect(useStudio.getState().currentSequence).toBe(seqId)
    fireEvent.keyDown(window, { key: 'l', code: 'KeyL' })
    fireEvent.keyDown(window, { key: 'Delete' })
    expect(posted('/stop')).toHaveLength(0)
    let n = 0
    for (const k of [{ key: ' ' }, { key: 'Escape' }, { key: 'k', code: 'KeyK' }, { key: 'R', code: 'KeyR', shiftKey: true }]) {
      fireEvent.keyDown(window, k)
      expect(posted('/api/recordings/v1/stop')).toHaveLength(++n)
    }
    fireEvent.keyDown(window, { key: ' ', repeat: true })
    expect(posted('/stop')).toHaveLength(n)
  })

  it('Stop: back where it began, heard again; words typed meanwhile stay words', async () => {
    render(
      <>
        <Window />
        <input aria-label="name" />
      </>,
    )
    now(view({ phase: 'recording' }))
    fireEvent.keyDown(screen.getByLabelText('name'), { key: ' ' })
    expect(posted('/stop')).toHaveLength(0)
    fireEvent.click(screen.getByRole('button', { name: en.recording.stop }))
    expect(posted('/stop')).toHaveLength(1)
    now(view({ phase: 'saving' }))
    await waitFor(() => expect(useStudio.getState().playing).toBe(false))
    expect(useStudio.getState().playhead).toBe(150)
    expect(usePreviewPrefs.getState().hushed).toBe(false)
    expect(screen.queryByRole('button', { name: en.recording.stop })).toBeNull()
  })

  it('a window loaded again in the middle goes on from where the voice is by now', () => {
    render(<Window />)
    now(view({ phase: 'recording', voice: { at: 150, playedAt: Date.now() - 2000 } }))
    const fps = useStudio.getState().project!.fps
    return waitFor(() => expect(useStudio.getState().playhead).toBeGreaterThanOrEqual(150 + 2 * fps)).then(() => expect(posted('/played')).toHaveLength(0))
  })

  it('stops when the project is closed under it', () => {
    render(<Window />)
    now(view({ phase: 'recording' }))
    act(() => useStudio.setState({ project: null }))
    expect(posted('/stop')).toHaveLength(1)
  })
})

describe('how it ended', () => {
  const end = (over: Partial<RecordingView>) => {
    render(<Window />)
    now(view({ phase: 'recording' }))
    now(view(over))
    return useStudio.getState().toast
  }
  it('says what went wrong', () => expect(end({ phase: 'failed', error: { code: 'NoPermission', message: 'x' } })).toBe(en.recording.noPermission('mic')))
  it('says that the microphone went away and the words are kept', () => expect(end({ phase: 'done', result: { endedEarly: ['mic'] } })).toBe(en.voice.micGone))
  it('says nothing of a good one, nor of one called off', () => {
    expect(end({ phase: 'done', result: {} })).toBeNull()
    cleanup()
    expect(end({ phase: 'failed', error: { code: 'NothingRecorded', message: 'x' } })).toBeNull()
  })
})

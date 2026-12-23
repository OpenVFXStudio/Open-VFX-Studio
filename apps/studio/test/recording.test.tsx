// Recording in the studio: File › Record… (Ctrl+Shift+R) and the Media tab's Record open the Record dialog, which
// starts through the desktop bridge; the title bar's timer; an agent's ask in the notice strip; Settings › Recording.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { ProjectBar } from '../src/panels/Layout'
import { MediaPanel } from '../src/panels/MediaPanel'
import { RecordingAsk } from '../src/panels/RecordingAsk'
import { Home } from '../src/home/Home'
import { canRecord, formatElapsed, loadChoices, RECORD_CHOICES_KEY } from '../src/recording'
import { createStudioStore, HUMAN, useStudio } from '../src/store'
import type { RecordingView } from '../src/recorder/bridge'
import { en } from '../src/i18n/en'
import { ko } from '../src/i18n/ko'
import { buildFixture } from './fixtures'

type Call = { method: string; url: string; body: any }
let calls: Call[] = []
let settings: Record<string, unknown> = {}

const reply = (body: unknown = {}, ok = true, status = 200) => ({ ok, status, body })
let bridge: { sources: ReturnType<typeof vi.fn>; start: ReturnType<typeof vi.fn>; answer: ReturnType<typeof vi.fn> }
const stops: ReturnType<typeof vi.fn>[] = []
let getUserMedia: ReturnType<typeof vi.fn>

const SOURCES = [
  { id: 'screen:0:0', name: 'Display 1', kind: 'screen', thumbnail: 'data:image/png;base64,AA==' },
  { id: 'window:7:0', name: 'Notes', kind: 'window', thumbnail: 'data:image/png;base64,AA==' },
]
const DEVICES = [
  { deviceId: 'default', kind: 'audioinput', label: 'Default - USB Mic', groupId: 'g1' },
  { deviceId: 'communications', kind: 'audioinput', label: 'Communications - USB Mic', groupId: 'g1' },
  { deviceId: 'mic1', kind: 'audioinput', label: 'USB Mic', groupId: 'g1' },
  { deviceId: 'cam1', kind: 'videoinput', label: 'HD Webcam', groupId: 'g2' },
]

beforeEach(() => {
  calls = []
  settings = { recordWithoutAsking: false }
  localStorage.clear()
  vi.stubGlobal('fetch', async (url: string, init?: { method?: string; body?: string }) => {
    const u = String(url)
    const method = init?.method ?? 'GET'
    const body = init?.body ? JSON.parse(init.body) : undefined
    calls.push({ method, url: u, body })
    const ok = (v: unknown) => new Response(JSON.stringify(v), { status: 200 })
    if (u === '/api/recent') return ok({ projects: [] })
    if (u === '/api/settings' && method === 'PUT') {
      settings = { ...settings, ...body }
      return ok(settings)
    }
    if (u === '/api/settings') return ok(settings)
    return ok({})
  })
  bridge = {
    sources: vi.fn(async () => SOURCES),
    start: vi.fn(async () => reply({ recording: view({ phase: 'countdown' }), waitingForUser: false })),
    answer: vi.fn(async () => reply(view({ phase: 'countdown' }))),
  }
  ;(window as any).ovsDesktop = { shell: 'electron', pick: vi.fn(async () => []), recorder: bridge }
  stops.length = 0
  getUserMedia = vi.fn(async () => {
    const stop = vi.fn()
    stops.push(stop)
    const track = { stop, kind: 'video' }
    return { getTracks: () => [track], getVideoTracks: () => [track], getAudioTracks: () => [] }
  })
  Object.defineProperty(navigator, 'mediaDevices', { configurable: true, value: { enumerateDevices: vi.fn(async () => DEVICES), getUserMedia } })
  useStudio.setState({ recorderAvailable: true, recording: null })
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
  delete (window as any).ovsDesktop
  delete (navigator as any).mediaDevices
  useStudio.setState({ project: null, dir: null, sequences: new Map(), currentSequence: null, recording: null, recorderAvailable: false, newProjectOpen: false, lang: 'en', tab: 'media' })
})

function withProject() {
  const fx = buildFixture()
  useStudio.setState({ project: fx.project, dir: 'C:/work/Fx', sequences: fx.sequences, currentSequence: fx.seqId })
  return fx
}

function view(over: Partial<RecordingView> = {}): RecordingView {
  return {
    id: 'r1',
    phase: 'asking',
    by: { kind: 'agent', name: 'Claude Code' },
    note: 'The export demo',
    sources: { screen: { id: 'screen:0:0', name: 'Display 1' }, systemSound: false, webcam: null, mic: { id: 'mic1', name: 'USB Mic' } },
    timeline: true,
    sequence: 'seq1',
    dir: 'media/recordings/2026-12-09_10-00-00',
    askedAt: 1_000,
    startedAt: null,
    reason: null,
    error: null,
    utcOffsetMin: 540,
    result: null,
    elapsedMs: 0,
    at: 1_000,
    ...over,
  }
}

const openFile = () => fireEvent.click(screen.getByRole('menuitem', { name: 'File' }))
const recordKeys = () => fireEvent.keyDown(window, { key: 'R', ctrlKey: true, shiftKey: true })

describe('can record', () => {
  it('only in the desktop app with its recorder connected', () => {
    expect(canRecord()).toBe(true)
    useStudio.setState({ recorderAvailable: false })
    expect(canRecord()).toBe(false)
    useStudio.setState({ recorderAvailable: true })
    delete (window as any).ovsDesktop
    expect(canRecord()).toBe(false)
  })

  it('formats the elapsed time as the bar does', () => {
    expect(formatElapsed(0)).toBe('00:00')
    expect(formatElapsed(5_400)).toBe('00:05')
    expect(formatElapsed(192_000)).toBe('03:12')
    expect(formatElapsed(3_723_000)).toBe('1:02:03')
  })
})

describe('the store', () => {
  it('applies recording events and ignores recorder commands', () => {
    const st = useStudio.getState()
    st.handleEvent({ type: 'recording', recording: view(), recorder: true } as any)
    expect(useStudio.getState().recording?.id).toBe('r1')
    expect(useStudio.getState().recorderAvailable).toBe(true)
    st.handleEvent({ type: 'recorder_command', command: { do: 'stop' } } as any)
    expect(useStudio.getState().recording?.id).toBe('r1')
    st.handleEvent({ type: 'recording', recording: null, recorder: false } as any)
    expect(useStudio.getState().recording).toBeNull()
    expect(useStudio.getState().recorderAvailable).toBe(false)
  })

  it("load()'s current recording does not overwrite a newer recording event", async () => {
    let answer: (v: unknown) => void = () => undefined
    const fakeApi = {
      get: (path: string) => (path === '/api/recordings/current' ? new Promise((r) => (answer = r)) : Promise.reject(new Error('no project'))),
      post: async () => ({}),
      put: async () => ({}),
      delete: async () => ({}),
    }
    const store = createStudioStore(fakeApi as any)
    void store.getState().load().catch(() => undefined)
    store.getState().handleEvent({ type: 'recording', recording: view({ phase: 'recording' }), recorder: true } as any)
    answer({ recording: null, recorder: false })
    await store.getState().whenIdle()
    expect(store.getState().recording?.phase).toBe('recording')
    expect(store.getState().recorderAvailable).toBe(true)
  })
})

describe('File › Record…', () => {
  it('is in File with Ctrl+Shift+R, and in the shortcuts list, only when OVS can record', () => {
    withProject()
    render(<ProjectBar />)
    openFile()
    expect(within(screen.getByRole('menu')).getByRole('menuitem', { name: /Record…/ }).textContent).toContain('Ctrl+Shift+R')
    fireEvent.keyDown(window, { key: '?' })
    expect(within(screen.getByRole('dialog', { name: 'Keyboard shortcuts' })).getByText('Ctrl+Shift+R')).toBeTruthy()
  })

  it('is not there without the recorder', () => {
    withProject()
    useStudio.setState({ recorderAvailable: false })
    render(<ProjectBar />)
    openFile()
    expect(within(screen.getByRole('menu')).queryByRole('menuitem', { name: /Record/ })).toBeNull()
    recordKeys()
    expect(screen.queryByRole('dialog', { name: 'Record' })).toBeNull()
  })

  it('in the desktop app Ctrl+Shift+R is always taken (never a reload), even when it does nothing', () => {
    withProject()
    useStudio.setState({ recording: view({ phase: 'recording' }) })
    render(<ProjectBar />)
    const busy = new KeyboardEvent('keydown', { key: 'R', ctrlKey: true, shiftKey: true, bubbles: true, cancelable: true })
    window.dispatchEvent(busy)
    expect(busy.defaultPrevented).toBe(true)
    expect(screen.queryByRole('dialog', { name: 'Record' })).toBeNull()
    // In a text field too.
    const field = document.createElement('input')
    document.body.appendChild(field)
    const typing = new KeyboardEvent('keydown', { key: 'R', ctrlKey: true, shiftKey: true, bubbles: true, cancelable: true })
    field.dispatchEvent(typing)
    expect(typing.defaultPrevented).toBe(true)
    field.remove()
  })

  it('Ctrl+Shift+R opens the Record dialog', async () => {
    withProject()
    render(<ProjectBar />)
    recordKeys()
    expect(await screen.findByRole('dialog', { name: 'Record' })).toBeTruthy()
  })
})

describe('the Record dialog', () => {
  it('keeps the room of the screens and windows while the shell lists them', async () => {
    withProject()
    bridge.sources.mockImplementationOnce(() => new Promise(() => undefined))
    render(<ProjectBar />)
    recordKeys()
    const d = await screen.findByRole('dialog', { name: 'Record' })
    await waitFor(() => expect(d.querySelectorAll('.record-sources .skel').length).toBeGreaterThan(0))
    expect(within(d).queryByRole('radiogroup')).toBeNull()
  })

  it('a Mac that keeps the screen from OVS: says where to allow it, and the mic alone can still be recorded', async () => {
    withProject()
    bridge.sources.mockRejectedValueOnce({ code: 'NoPermission', device: 'screen', message: 'x' })
    render(<ProjectBar />)
    recordKeys()
    const d = await screen.findByRole('dialog', { name: 'Record' })
    expect(await within(d).findByText(/Screen & System Audio Recording/)).toBeTruthy()
    fireEvent.click(within(d).getByRole('radio', { name: 'No screen' }))
    const mic = within(d).getByRole('combobox', { name: 'Mic' }) as HTMLSelectElement
    await waitFor(() => expect(mic.options.length).toBe(3))
    fireEvent.change(mic, { target: { value: 'mic1' } })
    fireEvent.click(within(d).getByRole('button', { name: 'Start recording' }))
    await waitFor(() => expect(bridge.start).toHaveBeenCalledTimes(1))
    expect(bridge.start.mock.calls[0]![0].sources).toMatchObject({ screen: 'none', mic: 'mic1' })
  })

  it('starts with Put on the timeline on, and sends the chosen sources and the open sequence through the bridge', async () => {
    const fx = withProject()
    render(<ProjectBar />)
    recordKeys()
    const d = await screen.findByRole('dialog', { name: 'Record' })
    expect((within(d).getByRole('checkbox', { name: 'Put on the timeline' }) as HTMLInputElement).checked).toBe(true)
    // Screens and windows as thumbnails; the primary screen chosen first.
    const notes = await within(d).findByRole('radio', { name: /Notes/ })
    expect((within(d).getByRole('radio', { name: /Display 1/ }) as HTMLInputElement).checked).toBe(true)
    fireEvent.click(notes)
    expect(within(d).getByText('Everything you hear on this computer.')).toBeTruthy()
    fireEvent.click(within(d).getByRole('checkbox', { name: 'Computer sound' }))
    // Chromium's `communications` entry is not offered; `default` says which device it is.
    const mic = within(d).getByRole('combobox', { name: 'Mic' }) as HTMLSelectElement
    await waitFor(() => expect([...mic.options].map((o) => o.textContent)).toEqual(['No mic', 'Default mic (USB Mic)', 'USB Mic']))
    fireEvent.change(mic, { target: { value: 'mic1' } })
    fireEvent.click(within(d).getByRole('button', { name: 'Start recording' }))
    await waitFor(() => expect(bridge.start).toHaveBeenCalledTimes(1))
    expect(bridge.start.mock.calls[0]![0]).toEqual({ sources: { screen: 'window:7:0', systemSound: true, mic: 'mic1' }, timeline: true, sequence: fx.seqId, actor: HUMAN })
    await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Record' })).toBeNull())
    // Kept for next time.
    expect(JSON.parse(localStorage.getItem(RECORD_CHOICES_KEY)!)).toEqual({ screen: 'window:7:0', systemSound: true, webcam: null, mic: 'mic1', timeline: true, names: { mic: 'USB Mic' } })
  })

  it('restores the last choices', async () => {
    withProject()
    localStorage.setItem(RECORD_CHOICES_KEY, JSON.stringify({ screen: 'window:7:0', systemSound: true, webcam: 'cam1', mic: null, timeline: false }))
    expect(loadChoices()).toEqual({ screen: 'window:7:0', systemSound: true, webcam: 'cam1', mic: null, timeline: false })
    render(<ProjectBar />)
    recordKeys()
    const d = await screen.findByRole('dialog', { name: 'Record' })
    expect((await within(d).findByRole('radio', { name: /Notes/ }) as HTMLInputElement).checked).toBe(true)
    expect((within(d).getByRole('checkbox', { name: 'Computer sound' }) as HTMLInputElement).checked).toBe(true)
    expect((within(d).getByRole('checkbox', { name: 'Put on the timeline' }) as HTMLInputElement).checked).toBe(false)
    await waitFor(() => expect((within(d).getByRole('combobox', { name: 'Webcam' }) as HTMLSelectElement).value).toBe('cam1'))
  })

  it('a kept mic: Start waits until it is known to be there; one that is gone is named, left out, and still chosen the next time', async () => {
    withProject()
    const kept = { screen: 'primary', systemSound: false, webcam: null, mic: 'mic9', timeline: true, names: { mic: 'Studio Mic' } }
    localStorage.setItem(RECORD_CHOICES_KEY, JSON.stringify(kept))
    let list = (_: unknown) => {}
    ;(navigator.mediaDevices.enumerateDevices as ReturnType<typeof vi.fn>).mockReturnValueOnce(new Promise((r) => (list = r)))
    render(<ProjectBar />)
    recordKeys()
    const d = await screen.findByRole('dialog', { name: 'Record' })
    await within(d).findByRole('radio', { name: /Notes/ })
    const start = within(d).getByRole('button', { name: 'Start recording' }) as HTMLButtonElement
    expect(start.disabled).toBe(true)
    await act(async () => list(DEVICES))
    expect(start.disabled).toBe(false)
    expect((within(d).getByRole('combobox', { name: 'Mic' }) as HTMLSelectElement).selectedOptions[0]!.text).toBe('Studio Mic')
    expect(within(d).getByText('Not connected. OVS records without it.')).toBeTruthy()
    fireEvent.click(start)
    await waitFor(() => expect(bridge.start).toHaveBeenCalledTimes(1))
    expect(bridge.start.mock.calls[0]![0].sources).not.toHaveProperty('mic')
    await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Record' })).toBeNull())
    expect(loadChoices()).toMatchObject({ mic: 'mic9', names: { mic: 'Studio Mic' } })
  })

  it('shows the webcam live and stops the preview when the dialog closes', async () => {
    withProject()
    render(<ProjectBar />)
    recordKeys()
    const d = await screen.findByRole('dialog', { name: 'Record' })
    const cam = within(d).getByRole('combobox', { name: 'Webcam' }) as HTMLSelectElement
    await waitFor(() => expect(cam.options.length).toBe(2))
    fireEvent.change(cam, { target: { value: 'cam1' } })
    await waitFor(() => expect(getUserMedia).toHaveBeenCalledWith({ video: { deviceId: { exact: 'cam1' } } }))
    await waitFor(() => expect(stops.length).toBe(1))
    fireEvent.keyDown(d, { key: 'Escape' })
    expect(screen.queryByRole('dialog', { name: 'Record' })).toBeNull()
    expect(stops[0]).toHaveBeenCalled()
  })

  it("shows the mic level as it will be recorded: with Chromium's processing on", async () => {
    withProject()
    render(<ProjectBar />)
    recordKeys()
    const d = await screen.findByRole('dialog', { name: 'Record' })
    const mic = within(d).getByRole('combobox', { name: 'Mic' }) as HTMLSelectElement
    await waitFor(() => expect(mic.options.length).toBeGreaterThan(1))
    fireEvent.change(mic, { target: { value: mic.options[mic.options.length - 1]!.value } })
    await waitFor(() => expect(getUserMedia).toHaveBeenCalledWith({ audio: { deviceId: { exact: mic.value } } }))
  })

  it('says what went wrong when the core refuses', async () => {
    withProject()
    bridge.start.mockResolvedValueOnce(reply({ error: 'RecordingBusy', message: 'A recording is already running.' }, false, 409))
    render(<ProjectBar />)
    recordKeys()
    const d = await screen.findByRole('dialog', { name: 'Record' })
    await within(d).findByRole('radio', { name: /Notes/ })
    fireEvent.click(within(d).getByRole('button', { name: 'Start recording' }))
    expect((await within(d).findByRole('alert')).textContent).toBe('A recording is already running.')
  })

  it('a chosen webcam the recorder does not know: records with the default one, and says so', async () => {
    withProject()
    localStorage.setItem(RECORD_CHOICES_KEY, JSON.stringify({ screen: 'primary', systemSound: false, webcam: 'cam1', mic: null, timeline: true }))
    bridge.start.mockResolvedValueOnce(reply({ error: 'Invalid', message: "sources.webcam: no source 'cam1'. Call list_recording_sources for the ids." }, false, 400))
    render(<ProjectBar />)
    recordKeys()
    const d = await screen.findByRole('dialog', { name: 'Record' })
    await waitFor(() => expect((within(d).getByRole('combobox', { name: 'Webcam' }) as HTMLSelectElement).value).toBe('cam1'))
    fireEvent.click(within(d).getByRole('button', { name: 'Start recording' }))
    await waitFor(() => expect(bridge.start).toHaveBeenCalledTimes(2))
    expect(bridge.start.mock.calls[1]![0].sources.webcam).toBe('default')
    await waitFor(() => expect(useStudio.getState().toast).toBe('The chosen webcam was not found, so OVS records the default webcam.'))
    useStudio.getState().dismissToast()
  })

  it('without a project, asks to make or open one first', async () => {
    render(<ProjectBar />)
    openFile()
    fireEvent.click(within(screen.getByRole('menu')).getByRole('menuitem', { name: /Record…/ }))
    const d = await screen.findByRole('dialog', { name: 'Record' })
    expect(within(d).getByText('Make or open a project to record into.')).toBeTruthy()
    expect(within(d).queryByRole('button', { name: 'Start recording' })).toBeNull()
    fireEvent.click(within(d).getByRole('button', { name: 'New project' }))
    expect(useStudio.getState().newProjectOpen).toBe(true)
    expect(screen.queryByRole('dialog', { name: 'Record' })).toBeNull()
  })
})

describe('Record buttons', () => {
  it('the Media tab has Record, which opens the dialog', async () => {
    withProject()
    render(
      <>
        <ProjectBar />
        <MediaPanel />
      </>,
    )
    fireEvent.click(screen.getByRole('button', { name: 'Record' }))
    expect(await screen.findByRole('dialog', { name: 'Record' })).toBeTruthy()
  })

  it('the media list has one quiet row on top: Import media… and Record… side by side, the count across from them', () => {
    withProject()
    render(<MediaPanel />)
    const head = document.querySelector('.media-head') as HTMLElement
    expect([...head.querySelectorAll('button')].map((b) => b.textContent)).toEqual(['Import', 'Record'])
    expect(head.querySelector('.media-count')!.textContent).toMatch(/^\d+ items?$/)
    expect(document.querySelector('.media-tools')).toBeNull()
  })

  it('the Media tab disables Record while a recording runs', () => {
    withProject()
    useStudio.setState({ recording: view({ phase: 'recording' }) })
    render(<MediaPanel />)
    expect((screen.getByRole('button', { name: 'Record' }) as HTMLButtonElement).disabled).toBe(true)
  })

  it('the Media tab hides Record without the recorder', () => {
    withProject()
    useStudio.setState({ recorderAvailable: false })
    render(<MediaPanel />)
    expect(screen.queryByRole('button', { name: 'Record' })).toBeNull()
  })

  it('the welcome screen has Record, which asks for a project', async () => {
    render(
      <>
        <ProjectBar />
        <Home />
      </>,
    )
    fireEvent.click(screen.getByRole('button', { name: 'Record' }))
    const d = await screen.findByRole('dialog', { name: 'Record' })
    expect(within(d).getByText('Make or open a project to record into.')).toBeTruthy()
  })
})

describe('the title bar while recording', () => {
  it('shows a red Recording timer, recording or paused', () => {
    withProject()
    useStudio.setState({ recording: view({ phase: 'recording', elapsedMs: 5_000, at: Date.now() }) })
    render(<ProjectBar />)
    expect(screen.getByRole('timer').textContent).toBe('Recording 00:05')
    act(() => useStudio.setState({ recording: view({ phase: 'paused', elapsedMs: 192_000, at: Date.now() - 60_000 }) }))
    expect(screen.getByRole('timer').textContent).toBe('Recording 03:12')
    act(() => useStudio.setState({ recording: view({ phase: 'done' }) }))
    expect(screen.queryByRole('timer')).toBeNull()
  })

  it('ticks every second while recording', () => {
    vi.useFakeTimers({ toFake: ['setInterval', 'clearInterval', 'Date'] })
    try {
      withProject()
      useStudio.setState({ recording: view({ phase: 'recording', elapsedMs: 5_000, at: Date.now() }) })
      render(<ProjectBar />)
      expect(screen.getByRole('timer').textContent).toBe('Recording 00:05')
      act(() => vi.advanceTimersByTime(2_000))
      expect(screen.getByRole('timer').textContent).toBe('Recording 00:07')
    } finally {
      vi.useRealTimers()
    }
  })
})

describe("an agent's ask in the notice strip", () => {
  it('says who wants to record what, with its note, and answers through the bridge', async () => {
    useStudio.setState({ recording: view() })
    render(<RecordingAsk />)
    const strip = screen.getByRole('region', { name: 'Recording' })
    expect(strip.textContent).toContain('Claude Code wants to record: Screen: Display 1, Mic: USB Mic. The export demo')
    fireEvent.click(within(strip).getByRole('button', { name: 'Allow' }))
    await waitFor(() => expect(bridge.answer).toHaveBeenCalledWith('r1', true))
  })

  it("Don't allow answers no", async () => {
    useStudio.setState({ recording: view({ note: null }) })
    render(<RecordingAsk />)
    fireEvent.click(screen.getByRole('button', { name: 'Deny' }))
    await waitFor(() => expect(bridge.answer).toHaveBeenCalledWith('r1', false))
  })

  it('shows nothing when no one is asking', () => {
    useStudio.setState({ recording: view({ phase: 'recording' }) })
    render(<RecordingAsk />)
    expect(screen.queryByRole('region', { name: 'Recording' })).toBeNull()
  })
})

describe('Settings › Recording', () => {
  it('has Let agents record without asking, off by default, and saves it without an actor', async () => {
    render(<ProjectBar />)
    openFile()
    fireEvent.click(screen.getByRole('menuitem', { name: /Settings/ }))
    const dialog = screen.getByRole('dialog', { name: 'Settings' })
    fireEvent.click(within(dialog).getByRole('tab', { name: 'Recording' }))
    const box = (await within(dialog).findByRole('checkbox', { name: 'Let agents record without asking' })) as HTMLInputElement
    await waitFor(() => expect(calls.some((c) => c.url === '/api/settings' && c.method === 'GET')).toBe(true))
    expect(box.checked).toBe(false)
    expect(within(dialog).getByText('The recording bar always shows a recording.')).toBeTruthy()
    fireEvent.click(box)
    await waitFor(() => expect(calls.find((c) => c.method === 'PUT')?.body).toEqual({ recordWithoutAsking: true }))
    expect(box.checked).toBe(true)
  })

  it('a save that fails puts back what was there and says so', async () => {
    settings = { recordWithoutAsking: true }
    vi.stubGlobal('fetch', async (url: string, init?: { method?: string }) => {
      if (init?.method === 'PUT') return new Response(JSON.stringify({ error: 'Internal', message: 'disk' }), { status: 500 })
      return new Response(JSON.stringify(String(url) === '/api/settings' ? settings : { projects: [] }), { status: 200 })
    })
    render(<ProjectBar />)
    openFile()
    fireEvent.click(screen.getByRole('menuitem', { name: /Settings/ }))
    const dialog = screen.getByRole('dialog', { name: 'Settings' })
    fireEvent.click(within(dialog).getByRole('tab', { name: 'Recording' }))
    const box = (await within(dialog).findByRole('checkbox', { name: 'Let agents record without asking' })) as HTMLInputElement
    await waitFor(() => expect(box.checked).toBe(true))
    fireEvent.click(box)
    expect((await within(dialog).findByRole('alert')).textContent).toBe('Could not save this setting. Try again.')
    expect(box.checked).toBe(true)
  })

  it('is not there in a plain browser (no recorder)', () => {
    delete (window as any).ovsDesktop
    render(<ProjectBar />)
    openFile()
    fireEvent.click(screen.getByRole('menuitem', { name: /Settings/ }))
    expect(within(screen.getByRole('dialog', { name: 'Settings' })).queryByRole('tab', { name: 'Recording' })).toBeNull()
  })
})

describe('words', () => {
  it('every new string is in Korean', () => {
    expect(Object.keys(ko.record).sort()).toEqual(Object.keys(en.record).sort())
    expect(ko.menu.record).toBe('녹화…')
    expect(en.chat.ovsTool.start_recording).toBe('Start a recording')
    expect(ko.chat.ovsTool.start_recording).toBe('녹화 시작')
    expect(ko.record.webcamFallback).toBe('고른 웹캠을 찾지 못해서 기본 웹캠으로 녹화해요.')
    expect(ko.media.record).toBe('녹화')
    expect(ko.record.start).toBe('녹화 시작')
    expect(ko.record.onTimeline).toBe('타임라인에 넣기')
    expect(ko.record.computerSoundHint).toBe('이 컴퓨터에서 들리는 모든 소리예요.')
    expect(ko.record.titleBar('03:12')).toBe('녹화 중 03:12')
    expect(ko.recovery.recordingStopped('오후 2:30')).toBe('오후 2:30에 시작한 녹화가 끝나지 않았어요.')
    expect(ko.settings.recordWithoutAsking).toBe('에이전트가 묻지 않고 녹화하기')
    expect(ko.settings.recordWithoutAskingHint).toBe('녹화 중에는 항상 녹화 바가 보여요.')
  })
})

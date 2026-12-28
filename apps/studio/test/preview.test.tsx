import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { Preview, resetSpeedMedia } from '../src/preview/Preview'
import { framesPast, transportClock } from '../src/preview/player'
import { usePreviewPrefs } from '../src/preview/prefs'
import { useStudio } from '../src/store'
import { buildFixture } from './fixtures'
import { FakeContext } from './fakeAudio'
import { withSpeed } from '@ovs/project/timemap'
import type { Keyed } from '@ovs/project/keys'
import type { ClipItem } from '@ovs/project'

afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

describe('Preview', () => {
  const posts: { url: string; body: any }[] = []
  beforeEach(() => {
    posts.length = 0
    const fx = buildFixture()
    useStudio.setState({ project: fx.project, sequences: fx.sequences, currentSequence: fx.seqId, playhead: 150, comments: [], selection: [] })
    vi.stubGlobal('fetch', async (url: string, init?: { method?: string; body?: string }) => {
      const u = String(url)
      const ok = (v: unknown) => new Response(JSON.stringify(v), { status: 200 })
      if (u === '/api/session') return ok({ mediaToken: 'tok en' })
      if (init?.method === 'POST') {
        posts.push({ url: u, body: JSON.parse(init.body ?? '{}') })
        return ok({ comment: { id: 'cx' } })
      }
      return ok({ jobs: [], comments: [], history: { entries: [], runs: [] }, agents: [] })
    })
    HTMLMediaElement.prototype.pause = () => undefined
    HTMLMediaElement.prototype.play = async () => undefined
    resetSpeedMedia()
  })

  it('stacks two proxy/original videos and a sandboxed scene iframe with the media token', async () => {
    const { container } = render(<Preview />)
    await waitFor(() => expect(container.querySelectorAll('video')).toHaveLength(2))
    const vids = [...container.querySelectorAll('video')]
    // I2: media plays by asset id, so originals outside the project folder work too.
    expect(vids[0]!.getAttribute('src')).toBe('/media/asset/a?variant=proxy&mt=tok%20en')
    expect(vids[1]!.getAttribute('src')).toBe('/media/asset/b?variant=original&mt=tok%20en')
    const frame = container.querySelector('iframe')!
    expect(frame.getAttribute('sandbox')).toBe('allow-scripts')
    // A scene is see-through. The preview area is dark (color-scheme: dark) and the scene page is light; when the two
    // differ the browser paints the frame opaque white over the footage, so the frame takes the page's scheme.
    expect(frame.style.colorScheme).toBe('normal')
    // C2: item duration and its props at load time ride along; the server adds the project fps/size. The page opens
    // at the scene's own path with the token in it, so a folder scene's relative files load (motion graphics 2).
    expect(frame.getAttribute('src')).toBe(`/media/__ovs__/tok%20en/scenes/title.tsx?scene=1&duration=200&props=${encodeURIComponent(JSON.stringify({ title: 'Hi' }))}`)
    expect(screen.getByText('Hello')).toBeTruthy()
    // The seek runs in an effect that can land just after the videos mount.
    await waitFor(() => expect(vids[0]!.currentTime).toBeCloseTo(5, 4))
  })

  it('a paused seek lands just inside its frame, never on its first instant', async () => {
    // Chromium keeps a seek in whole microseconds, cut down, and a frame's time rounded: a seek to a frame's exact
    // start (16 / 60 s) can land a microsecond before it and show the frame before.
    const { container } = render(<Preview />)
    await waitFor(() => expect(container.querySelectorAll('video')).toHaveLength(2))
    const v = container.querySelectorAll('video')[0]!
    await waitFor(() => expect(v.currentTime).toBeGreaterThan(5))
    expect(v.currentTime - 5).toBeLessThan(1e-4)
  })

  it('Play waits for a video that is still loading, and starts from where it stands', async () => {
    // Opened and played within 0.3 s, the clock ran over a picture that was black for up to a second: each frame told the
    // video that was not there yet to go somewhere else.
    const frames: FrameRequestCallback[] = []
    vi.stubGlobal('requestAnimationFrame', (cb: FrameRequestCallback) => frames.push(cb))
    vi.stubGlobal('cancelAnimationFrame', (id: number) => void (frames[id - 1] = () => undefined))
    const run = (ms: number) => act(() => frames.splice(0).forEach((f) => f(performance.now() + ms)))
    const { container } = render(<Preview />)
    await waitFor(() => expect(container.querySelectorAll('video')).toHaveLength(2))
    const v = container.querySelectorAll('video')[0]!
    let ready = 0
    Object.defineProperties(v, { networkState: { get: () => 2 }, readyState: { get: () => ready } })
    const played = vi.fn(async () => undefined)
    v.play = played
    fireEvent.click(screen.getByRole('button', { name: 'Play' }))
    played.mockClear()
    for (let i = 1; i < 5; i++) run(100 * i)
    expect(useStudio.getState().playhead).toBe(150)
    expect(played).not.toHaveBeenCalled()
    expect(screen.getByRole('button', { name: 'Pause' })).toBeTruthy()
    ready = 4
    run(500)
    run(0)
    expect(played).toHaveBeenCalled()
    run(200)
    expect(useStudio.getState().playhead).toBeGreaterThan(150)
  })

  it('Play does not wait for ever: a video that never comes is played over', async () => {
    const frames: FrameRequestCallback[] = []
    vi.stubGlobal('requestAnimationFrame', (cb: FrameRequestCallback) => frames.push(cb))
    const run = (ms: number) => act(() => frames.splice(0).forEach((f) => f(performance.now() + ms)))
    const { container } = render(<Preview />)
    await waitFor(() => expect(container.querySelectorAll('video')).toHaveLength(2))
    Object.defineProperties(container.querySelectorAll('video')[0]!, { networkState: { get: () => 2 }, readyState: { get: () => 0 } })
    fireEvent.click(screen.getByRole('button', { name: 'Play' }))
    run(2100)
    run(100)
    run(300)
    expect(useStudio.getState().playhead).toBeGreaterThan(150)
  })

  it('the note box stands in the viewer, not in the picture, which may be narrower than it', async () => {
    // A 9:16 picture in a small viewer is some 150 px wide and cuts off what is larger.
    const { container } = render(<Preview />)
    act(() => usePreviewPrefs.getState().setTool('comment'))
    fireEvent.mouseDown(screen.getByTestId('overlay'), { button: 0, clientX: 4, clientY: 4 })
    fireEvent.mouseUp(window, { clientX: 4, clientY: 4 })
    const form = await screen.findByTestId('comment-form')
    expect(form.parentElement).toBe(container.querySelector('.preview-area'))
    fireEvent.keyDown(screen.getByTestId('comment-text'), { key: 'Escape' })
    expect(screen.queryByTestId('comment-form')).toBeNull()
  })

  it("a file written inside a folder scene reloads that scene (its index.html, main.js, style.css)", () => {
    act(() => useStudio.getState().handleEvent({ type: 'scene', src: 'scenes/news/main.js', version: 'v9' }))
    expect(useStudio.getState().sceneVersions['scenes/news']).toBe('v9')
    expect(useStudio.getState().sceneVersions['scenes/news/main.js']).toBe('v9')
  })

  it('reloads a scene when its file is written again', async () => {
    const { container } = render(<Preview />)
    await waitFor(() => expect(container.querySelector('iframe')).toBeTruthy())
    const before = container.querySelector('iframe')!.getAttribute('src')!
    expect(before).not.toContain('&v=')
    act(() => useStudio.getState().handleEvent({ type: 'scene', src: 'scenes/title.tsx', version: 'v2' }))
    const after = container.querySelector('iframe')!.getAttribute('src')!
    expect(after).toContain('&v=v2')
    // Another scene's write leaves this one alone.
    act(() => useStudio.getState().handleEvent({ type: 'scene', src: 'scenes/other.tsx', version: 'v3' }))
    expect(container.querySelector('iframe')!.getAttribute('src')).toBe(after)
  })

  it('going back in a scene that seeks only forward opens it again, then shows the frame asked for', async () => {
    const { container } = render(<Preview />)
    await waitFor(() => expect(container.querySelector('iframe')).toBeTruthy())
    const frame = container.querySelector('iframe')!
    const sent: { frame: number }[] = []
    const win = frame.contentWindow!
    win.postMessage = ((m: { type: string; frame: number }) => m.type === 'ovs:seek' && sent.push(m)) as never
    fireEvent.load(frame)
    await waitFor(() => expect(sent).toHaveLength(1))
    const first = sent[0]!.frame
    const reply = (forwardOnly: boolean) =>
      act(() => window.dispatchEvent(new MessageEvent('message', { data: { type: 'ovs:seeked', frame: first, forwardOnly }, source: win })))
    reply(true)
    const src = frame.getAttribute('src')!
    act(() => useStudio.getState().setPlayhead(140))
    await waitFor(() => expect(container.querySelector('iframe')!.getAttribute('src')).toBe(`${src}&r=1`))
    expect(sent).toHaveLength(1)
    const again = container.querySelector('iframe')!
    again.contentWindow!.postMessage = ((m: { type: string; frame: number }) => m.type === 'ovs:seek' && sent.push(m)) as never
    fireEvent.load(again)
    await waitFor(() => expect(sent).toHaveLength(2))
    expect(sent[1]!.frame).toBe(first - 10)
  })

  it('stepping back frame by frame opens the page again once, when the steps stop', async () => {
    const { container } = render(<Preview />)
    await waitFor(() => expect(container.querySelector('iframe')).toBeTruthy())
    const frame = container.querySelector('iframe')!
    const sent: { frame: number }[] = []
    const win = frame.contentWindow!
    win.postMessage = ((m: { type: string; frame: number }) => m.type === 'ovs:seek' && sent.push(m)) as never
    fireEvent.load(frame)
    await waitFor(() => expect(sent).toHaveLength(1))
    const first = sent[0]!.frame
    act(() => window.dispatchEvent(new MessageEvent('message', { data: { type: 'ovs:seeked', frame: first, forwardOnly: true }, source: win })))
    const src = frame.getAttribute('src')!
    const playhead = useStudio.getState().playhead
    for (let i = 1; i <= 5; i++) {
      act(() => useStudio.getState().setPlayhead(playhead - i))
      expect(container.querySelector('iframe')!.getAttribute('src')).toBe(src)
    }
    await waitFor(() => expect(container.querySelector('iframe')!.getAttribute('src')).toBe(`${src}&r=1`))
    const again = container.querySelector('iframe')!
    again.contentWindow!.postMessage = ((m: { type: string; frame: number }) => m.type === 'ovs:seek' && sent.push(m)) as never
    fireEvent.load(again)
    await waitFor(() => expect(sent).toHaveLength(2))
    expect(sent[1]!.frame).toBe(first - 5)
  })

  describe('a scene that cannot be drawn', () => {
    const open = async () => {
      const { container } = render(<Preview />)
      await waitFor(() => expect(container.querySelector('iframe')).toBeTruthy())
      const frame = container.querySelector('iframe')!
      const win = frame.contentWindow!
      let sent = 0
      win.postMessage = ((m: { type: string }) => m.type === 'ovs:seek' && sent++) as never
      const says = (data: object) => act(() => window.dispatchEvent(new MessageEvent('message', { data, source: win })))
      fireEvent.load(frame)
      await waitFor(() => expect(sent).toBe(1))
      return { says, sent: () => sent }
    }

    it('says so on the picture, with the reason, and the agent can be asked to mend it', async () => {
      const { says, sent } = await open()
      says({ type: 'ovs:trouble', error: 'x is not defined (app.js:3)' })
      says({ type: 'ovs:seeked', frame: 0, error: 'Error: waiting for holds: start' })
      const badge = await screen.findByText('Scene failed: Hi')
      expect(badge.title).toContain('waiting for holds: start')
      expect(badge.title).toContain('x is not defined (app.js:3)')
      fireEvent.click(screen.getByRole('button', { name: 'Fix with agent' }))
      const asked = useStudio.getState().agentDraft!
      expect(asked).toContain('scenes/title.tsx')
      expect(asked).toContain('x is not defined')
      // The next frame is drawn.
      act(() => useStudio.getState().setPlayhead(140))
      await waitFor(() => expect(sent()).toBe(2))
      says({ type: 'ovs:seeked', frame: 1, error: null })
      expect(screen.queryByText('Scene failed: Hi')).toBeNull()
    })

    it('says so after a few seconds when an error keeps it waiting, not when it only takes long', async () => {
      const { says } = await open()
      await act(() => new Promise((r) => setTimeout(r, 3200)))
      expect(screen.queryByText('Scene failed: Hi')).toBeNull()
      says({ type: 'ovs:trouble', error: 'SecurityError' })
      expect(screen.getByText('Scene failed: Hi').title).toBe('SecurityError')
    })

    it('an error that fails the export is said also when the picture came', async () => {
      const { says, sent } = await open()
      says({ type: 'ovs:trouble', error: 'a small one' })
      says({ type: 'ovs:trouble', error: 'Could not load paint.js', stops: true })
      expect(screen.getByText('Scene failed: Hi').title).toBe('Could not load paint.js')
      says({ type: 'ovs:seeked', frame: 0, error: null })
      expect(screen.getByText('Scene failed: Hi')).toBeTruthy()
      act(() => useStudio.getState().setPlayhead(140))
      await waitFor(() => expect(sent()).toBe(2))
      says({ type: 'ovs:seeked', frame: 1, error: null })
      expect(screen.getByText('Scene failed: Hi')).toBeTruthy()
    })

    it('an error that does not stop it is not shown', async () => {
      const { says } = await open()
      says({ type: 'ovs:trouble', error: 'a small one' })
      says({ type: 'ovs:seeked', frame: 0, error: null })
      expect(screen.queryByText('Scene failed: Hi')).toBeNull()
    })
  })

  it('a page that can seek back is not reloaded', async () => {
    const { container } = render(<Preview />)
    await waitFor(() => expect(container.querySelector('iframe')).toBeTruthy())
    const frame = container.querySelector('iframe')!
    const sent: { frame: number }[] = []
    const win = frame.contentWindow!
    win.postMessage = ((m: { type: string; frame: number }) => m.type === 'ovs:seek' && sent.push(m)) as never
    fireEvent.load(frame)
    await waitFor(() => expect(sent).toHaveLength(1))
    act(() => window.dispatchEvent(new MessageEvent('message', { data: { type: 'ovs:seeked', frame: sent[0]!.frame, forwardOnly: false }, source: win })))
    const src = frame.getAttribute('src')
    act(() => useStudio.getState().setPlayhead(140))
    await waitFor(() => expect(sent).toHaveLength(2))
    expect(container.querySelector('iframe')!.getAttribute('src')).toBe(src)
  })

  it('a scene just ahead is loaded hidden and shows at once when the playhead reaches it', async () => {
    useStudio.setState({ playhead: 10 })
    const { container } = render(<Preview />)
    await waitFor(() => expect(container.querySelector('iframe')).toBeTruthy())
    const frame = container.querySelector('iframe')!
    expect((frame.closest("[data-testid^=scene-]") as HTMLElement).style.visibility).toBe('hidden')
    act(() => useStudio.getState().setPlayhead(60))
    const now = container.querySelector('iframe')!
    expect(now).toBe(frame)
    expect((now.closest("[data-testid^=scene-]") as HTMLElement).style.visibility).not.toBe('hidden')
  })

  it('the transport is one group of icon buttons, named for screen readers and in the tooltip (with the key)', () => {
    render(<Preview />)
    const group = screen.getByRole('group', { name: 'Playback' })
    const buttons = [...group.querySelectorAll('button')]
    for (const b of buttons) {
      expect(b.querySelector('svg')).toBeTruthy()
      expect(b.textContent).toBe('')
      expect(b.title.startsWith(b.getAttribute('aria-label')!)).toBe(true)
    }
    const tip = (name: string) => within(group).getByRole('button', { name }).title
    expect([tip('Previous frame'), tip('Play'), tip('Next frame')]).toEqual(['Previous frame (←)', 'Play (Space)', 'Next frame (→)'])
  })

  it('arrow keys step a frame, space toggles play, K pauses', async () => {
    render(<Preview />)
    const root = screen.getByTestId('preview')
    fireEvent.keyDown(root, { key: 'ArrowRight' })
    expect(useStudio.getState().playhead).toBe(151)
    fireEvent.keyDown(root, { key: 'ArrowLeft' })
    fireEvent.keyDown(root, { key: 'ArrowLeft' })
    expect(useStudio.getState().playhead).toBe(149)
    expect(screen.getByTestId('btn-play').getAttribute('aria-label')).toBe('Play')
    fireEvent.keyDown(root, { key: ' ' })
    expect(screen.getByTestId('btn-play').getAttribute('aria-label')).toBe('Pause')
    fireEvent.keyDown(root, { key: 'k' })
    expect(screen.getByTestId('btn-play').getAttribute('aria-label')).toBe('Play')
  })

  it('Space plays from anywhere in the studio, not while typing, and only once on a focused button', () => {
    const { container } = render(
      <>
        <Preview />
        <textarea data-testid="msg" />
        <button data-testid="other">Other</button>
        <input type="range" data-testid="slider" />
      </>,
    )
    // A slider has no use for it.
    fireEvent.keyDown(screen.getByTestId('slider'), { key: ' ' })
    expect(screen.getByTestId('btn-play').getAttribute('aria-label')).toBe('Pause')
    fireEvent.keyDown(screen.getByTestId('slider'), { key: ' ' })
    expect(screen.getByTestId('btn-play').getAttribute('aria-label')).toBe('Play')
    fireEvent.keyDown(document.body, { key: ' ' })
    expect(screen.getByTestId('btn-play').getAttribute('aria-label')).toBe('Pause')
    fireEvent.keyDown(screen.getByTestId('msg'), { key: ' ' })
    expect(screen.getByTestId('btn-play').getAttribute('aria-label')).toBe('Pause')
    const ev = new KeyboardEvent('keydown', { key: ' ', bubbles: true, cancelable: true })
    act(() => {
      screen.getByTestId('other').dispatchEvent(ev)
    })
    expect(ev.defaultPrevented).toBe(true)
    expect(screen.getByTestId('btn-play').getAttribute('aria-label')).toBe('Play')
    expect(container).toBeTruthy()
  })

  it('a key with Ctrl, Alt or Command is another command’s: the preview neither plays nor steps, and passes it on', () => {
    useStudio.setState({ playhead: 50 })
    render(<Preview />)
    const preview = screen.getByTestId('preview')
    for (const mod of ['ctrlKey', 'altKey', 'metaKey'])
      for (const key of ['j', 'k', 'l', 'L', 'ArrowLeft', 'ArrowRight', ' ']) expect(fireEvent.keyDown(preview, { key, [mod]: true }), `${mod} ${key}`).toBe(true)
    expect(useStudio.getState().playhead).toBe(50)
    expect(screen.getByTestId('btn-play').getAttribute('aria-label')).toBe('Play')
    // Shift is the preview's own: ten frames.
    fireEvent.keyDown(preview, { key: 'ArrowRight', shiftKey: true })
    expect(useStudio.getState().playhead).toBe(60)
  })

  it('Play from the first frame keeps playing even when the first animation frame is stamped before the click', async () => {
    useStudio.setState({ playhead: 0 })
    const frames: FrameRequestCallback[] = []
    vi.stubGlobal('requestAnimationFrame', (cb: FrameRequestCallback) => frames.push(cb))
    vi.stubGlobal('cancelAnimationFrame', () => undefined)
    render(<Preview />)
    const t0 = performance.now()
    fireEvent.click(screen.getByTestId('btn-play'))
    // A frame timestamp is when the frame began, which can be just before the click.
    act(() => void frames.shift()!(t0 - 5))
    expect(screen.getByTestId('btn-play').getAttribute('aria-label')).toBe('Pause')
    expect(frames).toHaveLength(1)
    act(() => void frames.shift()!(performance.now() + 1000))
    expect(useStudio.getState().playhead).toBeGreaterThanOrEqual(30) // one second at 30 fps
  })

  it('Play at the end starts again from the beginning', () => {
    vi.stubGlobal('requestAnimationFrame', () => 1)
    vi.stubGlobal('cancelAnimationFrame', () => undefined)
    useStudio.setState({ playhead: 400 }) // the fixture sequence ends at frame 400
    render(<Preview />)
    fireEvent.click(screen.getByTestId('btn-play'))
    expect(useStudio.getState().playhead).toBe(0)
    expect(screen.getByTestId('btn-play').getAttribute('aria-label')).toBe('Pause')
  })

  it('the review tools sit in the viewer’s head, outside the picture, and fold to the tool in use', () => {
    localStorage.removeItem('ovs.previewTools')
    const first = render(<Preview />)
    const tools = screen.getByRole('toolbar', { name: 'Comment tools' })
    expect(screen.getByTestId('preview-stage').contains(tools)).toBe(false)
    expect(screen.getByTestId('viewer-head').contains(tools)).toBe(true)
    // Icons, named for screen readers and on hover.
    expect(screen.getByTestId('tool-pen').getAttribute('title')).toBe('Pen')
    expect(screen.getByTestId('tool-pen').querySelector('svg')).not.toBeNull()
    fireEvent.click(screen.getByTestId('tool-box'))
    expect(screen.getByTestId('overlay').className).toContain('tool-box')
    fireEvent.click(screen.getByRole('button', { name: 'Hide tools' }))
    // The others slide shut (out of reach, out of the accessibility tree), so the toolbar's width moves, never snaps.
    expect(screen.getByTestId('tool-pen').hasAttribute('inert')).toBe(true)
    expect(screen.queryByRole('button', { name: 'Pen' })).toBeNull()
    expect(screen.getByTestId('tool-box').getAttribute('aria-pressed')).toBe('true') // the tool in use stays in sight
    first.unmount()
    render(<Preview />) // remembered
    expect(screen.getByTestId('tool-pen').hasAttribute('inert')).toBe(true)
    fireEvent.click(screen.getByRole('button', { name: 'Show tools' }))
    expect(screen.getByTestId('tool-pen').hasAttribute('inert')).toBe(false)
    expect(screen.getByRole('button', { name: 'Pen' })).toBeTruthy()
    localStorage.removeItem('ovs.previewTools')
  })

  it('a volume control in the transport sets how loud the preview plays (not the clips), and mutes it', async () => {
    localStorage.removeItem('ovs.previewVolume')
    const { container } = render(<Preview />)
    await waitFor(() => expect(container.querySelectorAll('video')).toHaveLength(2))
    const vids = [...container.querySelectorAll('video')]
    const slider = screen.getByRole('slider', { name: 'Volume' }) as HTMLInputElement
    expect(slider.value).toBe('1')
    expect(vids[1]!.volume).toBeCloseTo(0.5, 2) // clipB is -6 dB
    fireEvent.change(slider, { target: { value: '0.4' } })
    await waitFor(() => expect(vids[1]!.volume).toBeCloseTo(0.2, 2))
    expect(vids[0]!.volume).toBeCloseTo(0.4, 2)
    fireEvent.click(screen.getByRole('button', { name: 'Mute' }))
    await waitFor(() => expect(vids.every((v) => v.muted)).toBe(true))
    expect(screen.getByRole('button', { name: 'Unmute' })).toBeTruthy()
    fireEvent.click(screen.getByRole('button', { name: 'Unmute' }))
    await waitFor(() => expect(vids[0]!.muted).toBe(false))
    expect(localStorage.getItem('ovs.previewVolume')).toBe('0.4')
    localStorage.removeItem('ovs.previewVolume')
  })

  it('plays a clip above 0 dB louder than its file, as the render does (Web Audio gain)', async () => {
    localStorage.removeItem('ovs.previewVolume')
    usePreviewPrefs.setState({ volume: 1, muted: false })
    vi.stubGlobal('AudioContext', FakeContext)
    vi.stubGlobal('requestAnimationFrame', () => 1)
    vi.stubGlobal('cancelAnimationFrame', () => undefined)
    const fx = buildFixture()
    const seq = fx.sequences.get(fx.seqId)!
    const clipA = seq.tracks[0]!.items[0]!
    if (clipA.type === 'clip') clipA.volumeDb = 10
    // Its strips: the track's level and pan, the master.
    Object.assign(seq.tracks[0]!, { volumeDb: -6, pan: -1 })
    Object.assign(seq, { masterDb: -4 })
    useStudio.setState({ project: fx.project, sequences: fx.sequences, currentSequence: fx.seqId })
    const { container } = render(<Preview />)
    await waitFor(() => expect(container.querySelectorAll('video')).toHaveLength(2))
    const vids = [...container.querySelectorAll('video')]
    fireEvent.keyDown(screen.getByTestId('preview'), { key: 'l' })
    const heard = (i: number) => FakeContext.made.at(-1)!.through(vids[i]!).map((v) => Math.round(v * 1e4) / 1e4 + 0)
    await waitFor(() => expect(heard(0)).toEqual([1, 1, 0, 0]))
    expect(vids[0]!.volume).toBe(1)
    expect(heard(1)).toEqual([0.3162, 0, 0, 0.3162]) // clipB: -6 dB, and the master
    fireEvent.change(screen.getByRole('slider', { name: 'Volume' }), { target: { value: '0.5' } })
    await waitFor(() => expect(heard(0)).toEqual([0.5, 0.5, 0, 0]))
    fireEvent.click(screen.getByRole('button', { name: 'Mute' }))
    await waitFor(() => expect(heard(0)).toEqual([0, 0, 0, 0]))
    fireEvent.click(screen.getByRole('button', { name: 'Unmute' }))
    localStorage.removeItem('ovs.previewVolume')
  })
  it('boxes and pen strokes have a dark edge, so they show on white pictures too', () => {
    render(<Preview />)
    const ov = screen.getByTestId('overlay')
    ov.getBoundingClientRect = () => ({ left: 0, top: 0, width: 1000, height: 500, right: 1000, bottom: 500, x: 0, y: 0, toJSON: () => ({}) })
    fireEvent.click(screen.getByTestId('tool-box'))
    fireEvent.mouseDown(ov, { clientX: 100, clientY: 50, button: 0 })
    fireEvent.mouseMove(ov, { clientX: 200, clientY: 100 })
    const shapes = [...ov.querySelectorAll('svg > *')].map((e) => e.getAttribute('class'))
    expect(shapes).toEqual(['mark-halo', 'draft-region'])
    fireEvent.mouseUp(ov, { clientX: 300, clientY: 150 })
    fireEvent.click(screen.getByText('Cancel'))
    fireEvent.click(screen.getByTestId('tool-pen'))
    fireEvent.mouseDown(ov, { clientX: 100, clientY: 50, button: 0 })
    fireEvent.mouseMove(ov, { clientX: 200, clientY: 100 })
    expect([...ov.querySelectorAll('svg > path')].map((e) => e.getAttribute('class'))).toEqual(['mark-halo', 'draft-pen'])
  })

  it('a point comment shows a pin where it was clicked; Escape closes the box; Enter adds, Shift+Enter is a new line', async () => {
    render(<Preview />)
    const ov = screen.getByTestId('overlay')
    ov.getBoundingClientRect = () => ({ left: 0, top: 0, width: 1000, height: 500, right: 1000, bottom: 500, x: 0, y: 0, toJSON: () => ({}) })
    fireEvent.click(screen.getByTestId('tool-comment'))
    fireEvent.mouseDown(ov, { clientX: 400, clientY: 100, button: 0 })
    fireEvent.mouseUp(ov, { clientX: 400, clientY: 100 })
    const pin = ov.querySelector('.draft-pin')
    expect(pin).toBeTruthy()
    expect([pin!.getAttribute('x1'), pin!.getAttribute('y1'), pin!.getAttribute('x2'), pin!.getAttribute('y2')]).toEqual(['0.4', '0.2', '0.4', '0.2'])
    fireEvent.keyDown(screen.getByTestId('comment-text'), { key: 'Escape' })
    expect(screen.queryByTestId('comment-form')).toBeNull()
    expect(ov.querySelector('.draft-pin')).toBeNull()

    fireEvent.mouseDown(ov, { clientX: 400, clientY: 100, button: 0 })
    fireEvent.mouseUp(ov, { clientX: 400, clientY: 100 })
    const box = screen.getByTestId('comment-text')
    fireEvent.change(box, { target: { value: 'brighter' } })
    expect(fireEvent.keyDown(box, { key: 'Enter', shiftKey: true })).toBe(true)
    expect(posts).toHaveLength(0)
    expect(fireEvent.keyDown(box, { key: 'Enter' })).toBe(false)
    await waitFor(() => expect(posts).toHaveLength(1))
    expect(posts[0]!.body.comment).toMatchObject({ text: 'brighter', region: { x: 0.4, y: 0.2, w: 0, h: 0 } })
  })

  it('a comment belongs to the frame it was drawn on, wherever the playhead is when it is sent', async () => {
    render(<Preview />)
    const ov = screen.getByTestId('overlay')
    ov.getBoundingClientRect = () => ({ left: 0, top: 0, width: 1000, height: 500, right: 1000, bottom: 500, x: 0, y: 0, toJSON: () => ({}) })
    fireEvent.click(screen.getByTestId('tool-box'))
    fireEvent.mouseDown(ov, { clientX: 100, clientY: 50, button: 0 })
    fireEvent.mouseUp(ov, { clientX: 300, clientY: 150 })
    act(() => useStudio.setState({ playhead: 5000 }))
    fireEvent.change(screen.getByTestId('comment-text'), { target: { value: 'here' } })
    fireEvent.click(screen.getByTestId('comment-submit'))
    await waitFor(() => expect(posts).toHaveLength(1))
    expect(posts[0]!.body.comment).toMatchObject({ at: 150, text: 'here' })
    expect(posts[0]!.body.comment.itemIds.sort()).toEqual(['cap1', 'clipA', 'scene1'])
  })

  it('a drag released outside the overlay still finishes (window mouseup)', async () => {
    render(<Preview />)
    const ov = screen.getByTestId('overlay')
    ov.getBoundingClientRect = () => ({ left: 0, top: 0, width: 1000, height: 500, right: 1000, bottom: 500, x: 0, y: 0, toJSON: () => ({}) })
    fireEvent.click(screen.getByTestId('tool-box'))
    fireEvent.mouseDown(ov, { clientX: 100, clientY: 50, button: 0 })
    fireEvent.mouseUp(document.body, { clientX: 300, clientY: 150 })
    expect(screen.getByTestId('comment-form')).toBeTruthy()
  })

  it('submitting a boxed comment posts normalized region, item ids and captureFrame', async () => {
    render(<Preview />)
    const ov = screen.getByTestId('overlay')
    ov.getBoundingClientRect = () => ({ left: 0, top: 0, width: 1000, height: 500, right: 1000, bottom: 500, x: 0, y: 0, toJSON: () => ({}) })
    fireEvent.click(screen.getByTestId('tool-box'))
    fireEvent.mouseDown(ov, { clientX: 100, clientY: 50, button: 0 })
    fireEvent.mouseMove(ov, { clientX: 200, clientY: 100 })
    fireEvent.mouseUp(ov, { clientX: 300, clientY: 150 })
    fireEvent.change(screen.getByTestId('comment-text'), { target: { value: 'make it pop' } })
    fireEvent.click(screen.getByTestId('comment-submit'))
    await waitFor(() => expect(posts).toHaveLength(1))
    const b = posts[0]!.body
    expect(posts[0]!.url).toBe('/api/comments')
    expect(b.captureFrame).toBe(true)
    expect(b.sequence).toBe(useStudio.getState().currentSequence)
    expect(b.comment).toMatchObject({ at: 150, text: 'make it pop', region: { x: 0.1, y: 0.1, w: 0.2, h: 0.2 }, drawing: null })
    expect(b.comment.itemIds.sort()).toEqual(['cap1', 'clipA', 'scene1'])
  })

  it('plays a masked clip from its masked preview, and says so while it is being made', async () => {
    const fx = buildFixture()
    const project = structuredClone(fx.project)
    project.assets.ka = { ...project.assets.a!, id: 'ka', path: 'generated/j/mask.mkv', proxy: null, hasAudio: false, role: 'mask', of: 'a', maskFromSec: 4, maskToSec: 8 }
    const seqs = structuredClone(fx.sequences)
    const clip = seqs.get(fx.seqId)!.tracks.flatMap((t) => t.items).find((i) => i.id === 'clipA') as any
    clip.mask = { asset: 'ka', invert: false, feather: 2, grow: 0 }
    useStudio.setState({ project, sequences: seqs, currentSequence: fx.seqId })
    let asks = 0
    vi.stubGlobal('fetch', async (url: string) => {
      const u = String(url)
      const ok = (v: unknown) => new Response(JSON.stringify(v), { status: 200 })
      if (u === '/api/session') return ok({ mediaToken: 'tok en' })
      if (u.startsWith('/api/vfx/preview?')) {
        expect(u).toBe('/api/vfx/preview?asset=a&mask=ka&invert=0&feather=2&grow=0')
        return ok(asks++ === 0 ? { state: 'making', job: 'j1', key: 'k', path: 'cache/masked/k.webm' } : { state: 'ready', key: 'k', path: 'cache/masked/k.webm' })
      }
      return ok({})
    })
    const { container } = render(<Preview />)
    expect(await screen.findByText('Preparing mask…')).toBeTruthy()
    await waitFor(() => expect(container.querySelector('video[src^="/media/cache/masked/k.webm"]')).toBeTruthy(), { timeout: 4000 })
    const v = container.querySelector('video[src^="/media/cache/masked/k.webm"]') as HTMLVideoElement
    expect(v.getAttribute('src')).toBe('/media/cache/masked/k.webm?mt=tok%20en')
    // The masked file starts at the mask's first second: source 5 s plays at 1 s.
    await waitFor(() => expect(v.currentTime).toBeCloseTo(1, 4))
    expect(screen.queryByText('Preparing mask…')).toBeNull()
  })

  it('a masked preview that cannot be made is not begun again every second: it says so', async () => {
    const fx = buildFixture()
    const project = structuredClone(fx.project)
    project.assets.ka = { ...project.assets.a!, id: 'ka', path: 'generated/j/mask.mkv', proxy: null, hasAudio: false, role: 'mask', of: 'a', maskFromSec: 4, maskToSec: 8 }
    const seqs = structuredClone(fx.sequences)
    const c = seqs.get(fx.seqId)!.tracks.flatMap((t) => t.items).find((i) => i.id === 'clipA') as any
    c.mask = { asset: 'ka', invert: false, feather: 4, grow: 0 }
    useStudio.setState({ project, sequences: seqs, currentSequence: fx.seqId })
    let asks = 0
    // Each job fails at once, so the core begins another at the next question.
    vi.stubGlobal('fetch', async (url: string) => {
      const u = String(url)
      return new Response(JSON.stringify(u === '/api/session' ? { mediaToken: 't' } : u.startsWith('/api/vfx/preview?') ? { state: 'making', job: `j${asks++}`, key: 'q', path: 'cache/masked/q.webm' } : {}), { status: 200 })
    })
    render(<Preview />)
    expect(await screen.findByText('Mask not shown', {}, { timeout: 4000 })).toBeTruthy()
    const then = asks
    expect(then).toBe(3)
    expect(screen.queryByText('Preparing mask…')).toBeNull()
    await new Promise((r) => setTimeout(r, 1300))
    expect(asks).toBe(then)
  })

  it('asks again for the masked preview when the core did not answer', async () => {
    const fx = buildFixture()
    const project = structuredClone(fx.project)
    project.assets.ka = { ...project.assets.a!, id: 'ka', path: 'generated/j/mask.mkv', proxy: null, hasAudio: false, role: 'mask', of: 'a', maskFromSec: 4, maskToSec: 8 }
    const seqs = structuredClone(fx.sequences)
    const c = seqs.get(fx.seqId)!.tracks.flatMap((t) => t.items).find((i) => i.id === 'clipA') as any
    c.mask = { asset: 'ka', invert: false, feather: 3, grow: 0 }
    useStudio.setState({ project, sequences: seqs, currentSequence: fx.seqId })
    let asks = 0
    vi.stubGlobal('fetch', async (url: string) => {
      const u = String(url)
      if (u.startsWith('/api/vfx/preview?') && asks++ === 0) throw new TypeError('Failed to fetch')
      return new Response(JSON.stringify(u === '/api/session' ? { mediaToken: 't' } : u.startsWith('/api/vfx/') ? { state: 'ready', key: 'z', path: 'cache/masked/z.webm' } : {}), { status: 200 })
    })
    const { container } = render(<Preview />)
    await waitFor(() => expect(container.querySelector('video[src^="/media/cache/masked/z.webm"]')).toBeTruthy(), { timeout: 4000 })
    expect(asks).toBe(2)
  })

  it('places a clip from its values at the frame: keyed move, turn, flip, crop after the flip, blend', async () => {
    const fx = buildFixture()
    const seqs = structuredClone(fx.sequences)
    const clip = seqs.get(fx.seqId)!.tracks.flatMap((t) => t.items).find((i) => i.id === 'clipB') as any
    // clipB (in 30, from frame 100): at frame 150 it shows source frame 80, halfway along x 0 → 960.
    clip.transform = { ...clip.transform, x: { keys: [{ f: 30, v: 0 }, { f: 130, v: 960 }] }, rotation: 10, cropLeft: 0.25, flipX: true, blend: 'add' }
    useStudio.setState({ project: fx.project, sequences: seqs, currentSequence: fx.seqId })
    const { container } = render(<Preview />)
    await waitFor(() => expect(container.querySelectorAll('video')).toHaveLength(2))
    const inner = container.querySelectorAll('video')[1]!.parentElement!
    const box = inner.parentElement!
    expect(inner.style.transform).toBe('scale(-1, 1)')
    expect(inner.style.clipPath).toBe('')
    expect(box.style.left).toBe('75%')
    expect(box.style.top).toBe('25%')
    // The portrait picture fitted to the frame (607.5 × 1080), scaled by the transform.
    expect(box.style.width).toBe('31.640625%')
    expect(box.style.transform).toBe('translate(-50%, -50%) scale(0.5, 0.5) rotate(10deg)')
    expect(box.style.clipPath).toBe('inset(0% 0% 0% 25%)')
    expect(box.style.mixBlendMode).toBe('plus-lighter')
    // The other clip is not blended, cropped or turned about another point.
    const a = container.querySelectorAll('video')[0]!.parentElement!.parentElement!
    expect(a.style.mixBlendMode).toBe('')
    expect(a.style.clipPath).toBe('')
    expect(a.style.transformOrigin).toBe('')
  })

  it('a turned phone video is placed and cropped as shown, once its media says which way round it is', async () => {
    // Asset b is stored with its coded size, 1920×1080 (ffprobe's width/height; the rotation is only a flag), but
    // plays autorotated as 1080×1920, as the render shows it.
    const fx = buildFixture()
    const project = structuredClone(fx.project)
    project.assets.b = { ...project.assets.b!, width: 1920, height: 1080 }
    const seqs = structuredClone(fx.sequences)
    const clip = seqs.get(fx.seqId)!.tracks.flatMap((t) => t.items).find((i) => i.id === 'clipB') as any
    clip.transform = { ...clip.transform, cropLeft: 0.0032 }
    useStudio.setState({ project, sequences: seqs, currentSequence: fx.seqId })
    const { container } = render(<Preview />)
    await waitFor(() => expect(container.querySelectorAll('video')).toHaveLength(2))
    const video = container.querySelectorAll('video')[1]!
    const box = video.parentElement!.parentElement!
    // Before the media loads: the asset's size (6.144 of 1920 columns covers 7).
    expect(box.style.width).toBe('100%')
    expect(box.style.clipPath).toBe('inset(0% 0% 0% 0.364583%)')
    Object.defineProperty(video, 'videoWidth', { value: 1080, configurable: true })
    Object.defineProperty(video, 'videoHeight', { value: 1920, configurable: true })
    fireEvent.loadedMetadata(video)
    // Portrait: fitted 607.5 × 1080; the crop is of the 1080 shown columns (3.456 covers 4).
    await waitFor(() => expect(box.style.width).toBe('31.640625%'))
    expect(box.style.clipPath).toBe('inset(0% 0% 0% 0.37037%)')
  })

  it('a silent clip plays no sound (Subject on top copy, final review)', async () => {
    const fx = buildFixture()
    const seqs = structuredClone(fx.sequences)
    const clip = seqs.get(fx.seqId)!.tracks.flatMap((t) => t.items).find((i) => i.id === 'clipA') as any
    clip.audio = false
    useStudio.setState({ project: fx.project, sequences: seqs, currentSequence: fx.seqId })
    const { container } = render(<Preview />)
    await waitFor(() => expect(container.querySelectorAll('video')).toHaveLength(2))
    await waitFor(() => expect((container.querySelectorAll('video')[0] as HTMLVideoElement).muted).toBe(true))
  })

  it('a masked image shows its masked preview (final review)', async () => {
    const fx = buildFixture()
    const project = structuredClone(fx.project)
    project.assets.img = { ...project.assets.a!, id: 'img', kind: 'image', path: 'media/logo.png', proxy: null, hasAudio: false }
    project.assets.ki = { ...project.assets.a!, id: 'ki', kind: 'image', path: 'generated/j/mask.png', proxy: null, hasAudio: false, role: 'mask', of: 'img', maskFromSec: 0, maskToSec: 0 }
    const seqs = structuredClone(fx.sequences)
    const clip = seqs.get(fx.seqId)!.tracks.flatMap((t) => t.items).find((i) => i.id === 'clipA') as any
    clip.asset = 'img'
    clip.mask = { asset: 'ki', invert: false, feather: 2, grow: 0 }
    useStudio.setState({ project, sequences: seqs, currentSequence: fx.seqId })
    vi.stubGlobal('fetch', async (url: string) => {
      const u = String(url)
      const ok = (v: unknown) => new Response(JSON.stringify(v), { status: 200 })
      if (u === '/api/session') return ok({ mediaToken: 'tok en' })
      if (u.startsWith('/api/vfx/preview?')) return ok({ state: 'ready', key: 'i', path: 'cache/masked/i.webm' })
      return ok({})
    })
    const { container } = render(<Preview />)
    await waitFor(() => expect(container.querySelector('video[src^="/media/cache/masked/i.webm"]')).toBeTruthy())
    expect(container.querySelector('img[src*="variant=original"]')).toBeNull()
  })
  describe('speed (clip speed, stage 2)', () => {
    // clipB: asset b (with sound), from timeline frame 100, source 30..330; the playhead is at 150.
    /** `answers`: by route, an answer, or one made from the request. */
    function withClipB(speed: Keyed, answers: Record<string, unknown> = {}) {
      const fx = buildFixture()
      const seqs = structuredClone(fx.sequences)
      const track = seqs.get(fx.seqId)!.tracks.find((t) => t.items.some((i) => i.id === 'clipB'))!
      const at = track.items.findIndex((i) => i.id === 'clipB')
      track.items[at] = withSpeed(track.items[at] as ClipItem, speed, null)
      useStudio.setState({ project: fx.project, sequences: seqs, currentSequence: fx.seqId, playhead: 150 })
      const asked: string[] = []
      vi.stubGlobal('fetch', async (url: string) => {
        const u = String(url)
        const ok = (v: unknown) => new Response(JSON.stringify(v), { status: 200 })
        if (u === '/api/session') return ok({ mediaToken: 'tok en' })
        const route = u.split('?')[0]!
        if (route.startsWith('/api/speed/')) {
          asked.push(u)
          const a = answers[route]
          return ok(typeof a === 'function' ? a(u) : (a ?? { state: 'making', job: 'j', path: 'cache/x' }))
        }
        return ok({ jobs: [], comments: [], history: { entries: [], runs: [] }, agents: [] })
      })
      return asked
    }
    /** Records which media elements were told to play. */
    function playSpy(): Set<HTMLMediaElement> {
      const played = new Set<HTMLMediaElement>()
      HTMLMediaElement.prototype.play = async function (this: HTMLMediaElement) {
        played.add(this)
      }
      return played
    }
    const videoB = (c: HTMLElement) => [...c.querySelectorAll('video')].find((v) => /\/media\/(asset\/b|cache\/reversed)/.test(v.getAttribute('src') ?? '')) as HTMLVideoElement | undefined

    it('a reversed clip without its proxy seeks frame by frame', async () => {
      const asked = withClipB(-1)
      const played = playSpy()
      const frames: FrameRequestCallback[] = []
      vi.stubGlobal('requestAnimationFrame', (cb: FrameRequestCallback) => frames.push(cb))
      vi.stubGlobal('cancelAnimationFrame', () => undefined)
      const { container } = render(<Preview />)
      await waitFor(() => expect(videoB(container)).toBeTruthy())
      const v = videoB(container)!
      // Not made yet: the original, at the frame under the playhead (50 frames in: source 330 - 1 - 50).
      expect(v.getAttribute('src')).toBe('/media/asset/b?variant=original&mt=tok%20en')
      await waitFor(() => expect(v.currentTime).toBeCloseTo(279 / 30, 4))
      expect(asked[0]).toBe('/api/speed/reversed?asset=b&in=30&out=330')
      fireEvent.click(screen.getByTestId('btn-play'))
      const t0 = performance.now()
      for (let k = 1; k <= 6; k++) {
        act(() => void frames.shift()!(t0 + 34 * k))
        expect(useStudio.getState().playhead).toBe(150 + k)
        expect(v.currentTime).toBeCloseTo((279 - k) / 30, 4)
      }
      expect(played.has(v)).toBe(false)
    })

    it('a reversed clip whose proxy cannot be made shows the frame under the playhead, asked once', async () => {
      const asked = withClipB(-1, { '/api/speed/reversed': { state: 'unavailable', message: 'no encoder' } })
      const played = playSpy()
      vi.stubGlobal('requestAnimationFrame', () => 1)
      vi.stubGlobal('cancelAnimationFrame', () => undefined)
      const { container } = render(<Preview />)
      await waitFor(() => expect(videoB(container)?.currentTime).toBeCloseTo(279 / 30, 4))
      fireEvent.click(screen.getByTestId('btn-play'))
      await new Promise((r) => setTimeout(r, 1200))
      expect(played.has(videoB(container)!)).toBe(false)
      expect(asked.filter((u) => u.startsWith('/api/speed/reversed'))).toHaveLength(1)
    })

    it('a reversed clip says so while its reversed proxy is being made, and not when it cannot be or is ready', async () => {
      vi.stubGlobal('requestAnimationFrame', () => 1)
      vi.stubGlobal('cancelAnimationFrame', () => undefined)
      withClipB(-1)
      render(<Preview />)
      expect(await screen.findByText('Preparing reverse…')).toBeTruthy()
      cleanup()
      resetSpeedMedia()
      withClipB(-1, { '/api/speed/reversed': { state: 'unavailable', message: 'no encoder' } })
      const { container } = render(<Preview />)
      await waitFor(() => expect(videoB(container)?.currentTime).toBeCloseTo(279 / 30, 4))
      // It says so until the core has answered.
      await waitFor(() => expect(screen.queryByText('Preparing reverse…')).toBeNull())
      cleanup()
      resetSpeedMedia()
      withClipB(-1, { '/api/speed/reversed': { state: 'ready', path: 'cache/reversed/r.mp4' } })
      const ready = render(<Preview />)
      await waitFor(() => expect(videoB(ready.container)?.getAttribute('src')).toContain('cache/reversed/r.mp4'))
      expect(screen.queryByText('Preparing reverse…')).toBeNull()
    })

    it('a reversed clip plays its reversed proxy once it is made, counted in that file', async () => {
      withClipB(-1, { '/api/speed/reversed': { state: 'ready', path: 'cache/reversed/r 1.mp4' } })
      const played = playSpy()
      vi.stubGlobal('requestAnimationFrame', () => 1)
      vi.stubGlobal('cancelAnimationFrame', () => undefined)
      const { container } = render(<Preview />)
      await waitFor(() => expect(videoB(container)?.getAttribute('src')).toBe('/media/cache/reversed/r%201.mp4?mt=tok%20en'))
      const v = videoB(container)!
      // Source 279 is the reversed file's frame 330 - 1 - 279 = 50.
      await waitFor(() => expect(v.currentTime).toBeCloseTo(50 / 30, 4))
      // It plays forward at the clip's rate, with no sound of its own (the WAV carries it).
      fireEvent.click(screen.getByTestId('btn-play'))
      await waitFor(() => expect(played.has(v)).toBe(true))
      expect(v.playbackRate).toBe(1)
      expect(v.muted).toBe(true)
    })

    it('playbackRate is the clip rate times the transport rate up to 16; above, the picture steps without sound', async () => {
      withClipB(4)
      const frames: FrameRequestCallback[] = []
      vi.stubGlobal('requestAnimationFrame', (cb: FrameRequestCallback) => frames.push(cb))
      vi.stubGlobal('cancelAnimationFrame', () => undefined)
      const { container } = render(<Preview />)
      await waitFor(() => expect(videoB(container)).toBeTruthy())
      const v = videoB(container)!
      const root = screen.getByTestId('preview')
      fireEvent.keyDown(root, { key: 'l' })
      await waitFor(() => expect(v.playbackRate).toBe(4))
      fireEvent.keyDown(root, { key: 'l' })
      await waitFor(() => expect(v.playbackRate).toBe(8))
      fireEvent.keyDown(root, { key: 'l' })
      await waitFor(() => expect(v.playbackRate).toBe(16))
      expect(v.muted).toBe(false)
      fireEvent.keyDown(root, { key: 'l' }) // 8x of a 4x clip: 32x
      // Chromium plays no faster than 16x: the picture is stepped to the frame under the playhead, paused, muted.
      await waitFor(() => expect(v.muted).toBe(true))
      // (jsdom's element never runs, so it is not told to pause; it is never told to play while it steps.)
      const played = playSpy()
      // The 8x clock's tick (the ones before were the slower rates').
      const tick = frames.pop()!
      frames.length = 0
      const t0 = performance.now()
      act(() => void tick(t0))
      act(() => void frames.shift()!(t0 + 50))
      // 50 ms at 8x is 12 timeline frames: 48 source frames at 4x. The video shows the frame under the playhead.
      const ph = useStudio.getState().playhead
      expect(ph).toBeGreaterThan(150)
      await waitFor(() => expect(v.currentTime).toBeCloseTo((30 + (ph - 100) * 4) / 30, 3))
      expect(played.has(v)).toBe(false)
      // The clip without speed plays at the transport rate, with its sound.
      const a = container.querySelector('video[src^="/media/asset/a"]') as HTMLVideoElement
      expect(a.playbackRate).toBe(8)
      expect(a.muted).toBe(false)
      // Back at 16x or less it plays with its sound again.
      fireEvent.keyDown(root, { key: 'k' })
      fireEvent.keyDown(root, { key: 'l' })
      await waitFor(() => expect(v.muted).toBe(false))
    })

    it('preservesPitch stays on', async () => {
      withClipB(0.5)
      vi.stubGlobal('requestAnimationFrame', () => 1)
      vi.stubGlobal('cancelAnimationFrame', () => undefined)
      const { container } = render(<Preview />)
      await waitFor(() => expect(videoB(container)).toBeTruthy())
      const v = videoB(container)!
      fireEvent.click(screen.getByTestId('btn-play'))
      await waitFor(() => expect(v.playbackRate).toBe(0.5))
      expect((v as HTMLVideoElement & { preservesPitch: boolean }).preservesPitch).toBe(true)
      // Its own sound plays: no WAV.
      expect(v.muted).toBe(false)
      expect(container.querySelector('audio')).toBeNull()
    })

    it('a ramp plays its sound from the speed WAV, timed to the timeline, and its video muted', async () => {
      const asked = withClipB({ keys: [{ f: 0, v: 0.5 }, { f: 60, v: 2 }] }, { '/api/speed/sound': { state: 'ready', path: 'cache/speed/w.wav' } })
      const { container } = render(<Preview />)
      await waitFor(() => expect(container.querySelector('audio')).toBeTruthy())
      const a = container.querySelector('audio')!
      expect(a.getAttribute('src')).toBe('/media/cache/speed/w.wav?mt=tok%20en')
      await waitFor(() => expect(a.currentTime).toBeCloseTo(50 / 30, 4))
      expect(asked.some((u) => u.startsWith(`/api/speed/sound?sequence=${encodeURIComponent(useStudio.getState().currentSequence!)}&item=clipB&speed=`))).toBe(true)
      await waitFor(() => expect(videoB(container)!.muted).toBe(true))
    })
    /** A clip with a tone on clipB, without speed. */
    const tone = () =>
      act(() => {
        const seqs = structuredClone(useStudio.getState().sequences)
        const c = seqs.get(useStudio.getState().currentSequence!)!.tracks.flatMap((t) => t.items).find((i) => i.id === 'clipB') as ClipItem
        delete c.speed
        delete c.speedFrom
        delete c.duration
        c.sound = { pan: 0.5, low: 3, denoise: 1 }
        useStudio.setState({ sequences: seqs })
      })
    it('a clip with a tone is heard from its video until its sound is made, then from that, and the video is muted', async () => {
      let ready = false
      const asked = withClipB(1, { '/api/speed/sound': () => (ready ? { state: 'ready', path: 'cache/speed/t.wav' } : { state: 'making', job: 'j1', path: 'cache/speed/t.wav' }) })
      tone()
      const { container } = render(<Preview />)
      await waitFor(() => expect(asked.some((u) => u.startsWith('/api/speed/sound'))).toBe(true))
      const q = new URL(asked.find((u) => u.startsWith('/api/speed/sound'))!, 'http://s').searchParams
      expect([q.get('speed'), q.get('tone'), q.get('from')]).toEqual(['null', '{"low":3,"denoise":1}', null])
      expect(container.querySelector('audio')).toBeNull()
      expect(videoB(container)!.muted).toBe(false)
      ready = true
      await waitFor(() => expect(container.querySelector('audio')?.getAttribute('src')).toBe('/media/cache/speed/t.wav?mt=tok%20en'), { timeout: 3000 })
      await waitFor(() => expect(container.querySelector('audio')!.currentTime).toBeCloseTo(50 / 30, 4))
      expect(videoB(container)!.muted).toBe(true)
    })

    it('a clip whose tone cannot be made is heard without it', async () => {
      const asked = withClipB(1, { '/api/speed/sound': { state: 'unavailable', message: 'no' } })
      tone()
      const { container } = render(<Preview />)
      await waitFor(() => expect(asked.some((u) => u.startsWith('/api/speed/sound'))).toBe(true))
      expect(container.querySelector('audio')).toBeNull()
      expect(videoB(container)!.muted).toBe(false)
    })
    // Not inside act(): timers set from a fetch's answer did not run inside it.
    const sleep = (ms: number) => new Promise<void>((r) => setTimeout(r, ms))
    const noClock = () => {
      vi.stubGlobal('requestAnimationFrame', () => 1)
      vi.stubGlobal('cancelAnimationFrame', () => undefined)
    }
    /** Puts a new speed on clipB in the store, as an edit does. */
    const editClipB = (speed: Keyed) =>
      act(() => {
        const seqs = structuredClone(useStudio.getState().sequences)
        const track = seqs.get(useStudio.getState().currentSequence!)!.tracks.find((t) => t.items.some((i) => i.id === 'clipB'))!
        const at = track.items.findIndex((i) => i.id === 'clipB')
        track.items[at] = withSpeed(track.items[at] as ClipItem, speed, null)
        useStudio.setState({ sequences: seqs })
      })

    it('asking stops when the clip leaves the screen', async () => {
      const asked = withClipB(-1)
      const { unmount } = render(<Preview />)
      await waitFor(() => expect(asked.length).toBeGreaterThanOrEqual(2), { timeout: 2500 })
      unmount()
      const n = asked.length
      await sleep(1300)
      expect(asked).toHaveLength(n)
    })

    it('an edit stops asking for the old map and asks for the new one', async () => {
      const ramp = { keys: [{ f: 0, v: 0.5 }, { f: 60, v: 2 }] }
      const asked = withClipB(ramp)
      render(<Preview />)
      await waitFor(() => expect(asked.some((u) => u.startsWith('/api/speed/sound'))).toBe(true))
      const old = asked.find((u) => u.startsWith('/api/speed/sound'))!
      editClipB({ keys: [{ f: 0, v: 0.5 }, { f: 60, v: 3 }] })
      const n = asked.filter((u) => u === old).length
      await sleep(1300)
      expect(asked.filter((u) => u === old)).toHaveLength(n)
      expect(asked.some((u) => u.startsWith('/api/speed/sound') && u !== old)).toBe(true)
    })

    it('a job put in place of the one being made means it failed: unavailable, asking stops', async () => {
      let n = 0
      const asked = withClipB(-1, { '/api/speed/reversed': () => ({ state: 'making', job: `j${++n}`, path: 'cache/reversed/r.mp4' }) })
      const { container } = render(<Preview />)
      await sleep(2600)
      expect(asked.filter((u) => u.startsWith('/api/speed/reversed'))).toHaveLength(2)
      expect(videoB(container)!.getAttribute('src')).toBe('/media/asset/b?variant=original&mt=tok%20en')
    })

    it('a speed file that no longer loads (pruned since) is asked for again', async () => {
      const asked = withClipB({ keys: [{ f: 0, v: 0.5 }, { f: 60, v: 2 }] }, { '/api/speed/sound': { state: 'ready', path: 'cache/speed/w.wav' } })
      const { container } = render(<Preview />)
      await waitFor(() => expect(container.querySelector('audio')).toBeTruthy())
      const sounds = () => asked.filter((u) => u.startsWith('/api/speed/sound')).length
      expect(sounds()).toBe(1)
      fireEvent.error(container.querySelector('audio')!)
      await waitFor(() => expect(sounds()).toBe(2))
      await waitFor(() => expect(container.querySelector('audio')).toBeTruthy())
    })

    it('a linked copy of a reversed clip follows it in source time, each through its own reversed proxy', async () => {
      withClipB(-1, { '/api/speed/reversed': (u: string) => {
        const q = new URL(u, 'http://s').searchParams
        return { state: 'ready', path: `cache/reversed/${q.get('in')}-${q.get('out')}.mp4` }
      } })
      // The copy starts 10 frames later with its original's map: it shows the same source frame on every frame.
      act(() => {
        const seqs = structuredClone(useStudio.getState().sequences)
        const T = { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 }
        const copy = { id: 'copyB', type: 'clip', start: 110, version: 1, asset: 'b', in: 30, out: 320, volumeDb: 0, transform: T, speed: -1, speedFrom: 330, speedCut: 10, duration: 290, linkedTo: 'clipB', audio: false }
        seqs.get(useStudio.getState().currentSequence!)!.tracks.push({ id: 't5', kind: 'video', name: 't5', muted: false, items: [copy] } as never)
        useStudio.setState({ sequences: seqs })
      })
      noClock()
      const { container } = render(<Preview />)
      const vid = (name: string) => container.querySelector(`video[src^="/media/cache/reversed/${name}.mp4"]`) as HTMLVideoElement | null
      await waitFor(() => expect(vid('30-330') && vid('30-320')).toBeTruthy())
      const orig = vid('30-330')!
      const copy = vid('30-320')!
      // Source 279 is frame 50 of the original's reversed file and frame 40 of the copy's.
      await waitFor(() => expect(orig.currentTime).toBeCloseTo(50 / 30, 4))
      await waitFor(() => expect(copy.currentTime).toBeCloseTo(40 / 30, 4))
      fireEvent.click(screen.getByTestId('btn-play'))
      orig.currentTime = 52 / 30 // the original runs two frames ahead: source 277
      fireEvent.keyDown(screen.getByTestId('preview'), { key: 'l' })
      await waitFor(() => expect(copy.currentTime).toBeCloseTo(42 / 30, 4))
    })

    it('a muted video whose sound is its WAV is kept within a frame of the playhead in timeline time', async () => {
      withClipB(-0.5, { '/api/speed/reversed': { state: 'ready', path: 'cache/reversed/h.mp4' } })
      noClock()
      const { container } = render(<Preview />)
      await waitFor(() => expect(videoB(container)?.getAttribute('src')).toBe('/media/cache/reversed/h.mp4?mt=tok%20en'))
      const v = videoB(container)!
      // 50 frames in at half speed: source 330 - 25 - 1 = 304, frame 25 of the reversed file.
      await waitFor(() => expect(v.currentTime).toBeCloseTo(25 / 30, 4))
      fireEvent.click(screen.getByTestId('btn-play'))
      // 0.1 s of a half-speed clip is 0.2 s of timeline: re-seeked.
      v.currentTime = 25 / 30 + 0.1
      fireEvent.keyDown(screen.getByTestId('preview'), { key: 'l' })
      await waitFor(() => expect(v.currentTime).toBeCloseTo(25 / 30, 4))
    })

    it('a slowed clip playing its own sound is not re-seeked for a lag under 0.15 s of its media: it is nudged', async () => {
      withClipB(0.5)
      noClock()
      const { container } = render(<Preview />)
      await waitFor(() => expect(videoB(container)?.currentTime).toBeCloseTo(55 / 30, 4))
      const v = videoB(container)!
      fireEvent.click(screen.getByTestId('btn-play'))
      await waitFor(() => expect(v.playbackRate).toBe(0.5))
      // 0.1 s of its media ahead (0.2 s of timeline): no seek (a click), it plays 10 % slower until it is back.
      v.currentTime = 55 / 30 + 0.1
      fireEvent.keyDown(screen.getByTestId('preview'), { key: 'l' })
      await sleep(30)
      expect(v.currentTime).toBeCloseTo(55 / 30 + 0.1, 4)
      await waitFor(() => expect(v.playbackRate).toBeCloseTo(2 * 0.5 * 0.9, 9))
      // Back in step: its own rate again.
      v.currentTime = 55 / 30
      fireEvent.keyDown(screen.getByTestId('preview'), { key: 'k' })
      fireEvent.keyDown(screen.getByTestId('preview'), { key: 'l' })
      await waitFor(() => expect(v.playbackRate).toBe(0.5))
    })

    it('the playback tick tells the media clock the fraction of a frame the playhead drops', async () => {
      withClipB(0.5)
      const frames: FrameRequestCallback[] = []
      vi.stubGlobal('requestAnimationFrame', (cb: FrameRequestCallback) => frames.push(cb))
      vi.stubGlobal('cancelAnimationFrame', () => undefined)
      render(<Preview />)
      fireEvent.click(screen.getByTestId('btn-play'))
      const t0 = performance.now()
      act(() => void frames.shift()!(t0 + 1000))
      act(() => void frames.shift()!(t0 + 1050))
      const ph = useStudio.getState().playhead
      expect(transportClock.pos).toBeGreaterThan(ph)
      expect(framesPast(ph)).toBeCloseTo(transportClock.pos - ph, 9)
      // A playhead moved by hand puts the clock on it.
      fireEvent.click(screen.getByTestId('btn-play'))
      act(() => useStudio.getState().setPlayhead(120))
      await waitFor(() => expect(transportClock.pos).toBe(120))
    })
  })
})

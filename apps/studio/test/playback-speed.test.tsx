// The speed beside Play (preview/Preview.tsx): how fast the preview plays while one edits. The video itself stays as it is.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { Preview } from '../src/preview/Preview'
import { endPart, playPart, usePart } from '../src/preview/part'
import { usePreviewPrefs } from '../src/preview/prefs'
import { useStudio } from '../src/store'
import { buildFixture } from './fixtures'

beforeEach(() => {
  localStorage.clear()
  HTMLMediaElement.prototype.pause = () => undefined
  HTMLMediaElement.prototype.play = async () => undefined
  vi.stubGlobal('ResizeObserver', class { observe() {} unobserve() {} disconnect() {} })
  vi.stubGlobal('requestAnimationFrame', () => 1)
  vi.stubGlobal('cancelAnimationFrame', () => undefined)
  vi.stubGlobal('fetch', vi.fn(async (u: string) => new Response(JSON.stringify(String(u) === '/api/session' ? { mediaToken: 'tok' } : {}), { status: 200 })))
  const fx = buildFixture()
  usePreviewPrefs.setState({ speed: 1 })
  useStudio.setState({ project: fx.project, sequences: fx.sequences, currentSequence: fx.seqId, selection: [], playhead: 150, lang: 'en' })
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
  useStudio.setState({ project: null, sequences: new Map(), currentSequence: null, lang: 'en' })
})

const speed = () => screen.getByLabelText<HTMLSelectElement>('Playback speed')
const says = () => speed().selectedOptions[0]!.textContent
const clip = (c: HTMLElement) => c.querySelector('video')!

describe('the speed beside Play', () => {
  it('has four speeds, and Play goes at the one chosen', async () => {
    const { container } = render(<Preview />)
    expect(within(speed()).getAllByRole('option').map((o) => o.textContent)).toEqual(['1×', '1.25×', '1.5×', '2×'])
    expect(speed().classList.contains('on')).toBe(false)
    await waitFor(() => expect(clip(container)).toBeTruthy())
    fireEvent.change(speed(), { target: { value: '1.5' } })
    // Nothing plays yet, and it is seen that Play will not be the usual one.
    expect(screen.getByTestId('btn-play').getAttribute('aria-label')).toBe('Play')
    expect(speed().classList.contains('on')).toBe(true)
    fireEvent.click(screen.getByTestId('btn-play'))
    await waitFor(() => expect(clip(container).playbackRate).toBe(1.5))
    expect(clip(container).preservesPitch).toBe(true)
    // While it plays, another one counts at once.
    fireEvent.change(speed(), { target: { value: '1.25' } })
    await waitFor(() => expect(clip(container).playbackRate).toBe(1.25))
    expect(useStudio.getState().playing).toBe(true)
  })

  it('J, K and L go as before, and the speed they play at is said', () => {
    render(<Preview />)
    usePreviewPrefs.setState({ speed: 1.5 })
    const key = (k: string) => fireEvent.keyDown(screen.getByTestId('preview'), { key: k })
    key('l')
    expect(says()).toBe('1×')
    key('l')
    expect(says()).toBe('2×')
    key('l')
    expect(says()).toBe('4×')
    key('j')
    expect(says()).toBe('-1×')
    // Stopped, it says again what Play does.
    key('k')
    expect(says()).toBe('1.5×')
    expect(within(speed()).getAllByRole('option')).toHaveLength(4)
  })

  it('writes the numbers as the language does', () => {
    render(<Preview />)
    act(() => useStudio.setState({ lang: 'de' }))
    expect([...document.querySelectorAll('.transport-speed option')].map((o) => o.textContent)).toEqual(['1×', '1,25×', '1,5×', '2×'])
  })

  it('picked with the mouse it gives the focus back, so Space plays', () => {
    render(<Preview />)
    speed().focus()
    fireEvent.pointerDown(speed())
    fireEvent.change(speed(), { target: { value: '2' } })
    expect(document.activeElement).not.toBe(speed())
    // By keyboard one stays on it, to go on to the next.
    speed().focus()
    fireEvent.keyDown(speed(), { key: 'ArrowUp' })
    fireEvent.change(speed(), { target: { value: '1.5' } })
    expect(document.activeElement).toBe(speed())
  })
})

describe('a part played on its own (part.ts)', () => {
  let tick: (now: number) => void
  beforeEach(() => {
    vi.stubGlobal('requestAnimationFrame', (f: (now: number) => void) => ((tick = f), 1))
    vi.stubGlobal('cancelAnimationFrame', () => (tick = () => undefined))
    useStudio.setState({ range: { in: 0, out: 20 }, loop: true, playhead: 150 } as never)
  })
  afterEach(() => useStudio.setState({ range: null, loop: false } as never))
  /** The window's frames, until `sec` seconds have gone by. */
  const run = (sec: number) => {
    const from = performance.now()
    for (let t = 0.05; t <= sec; t += 0.05) act(() => tick(from + t * 1000))
  }

  it('goes from its start to its end and stops there, whatever loops', () => {
    render(<Preview />)
    act(() => playPart({ id: 'a', from: 60, to: 90 }))
    expect(useStudio.getState()).toMatchObject({ playhead: 60, playing: true })
    run(0.5)
    expect(useStudio.getState().playhead).toBeGreaterThan(70)
    run(1.2)
    expect(useStudio.getState()).toMatchObject({ playhead: 89, playing: false })
    expect(usePart.getState().part).toBeNull()
  })

  it('another one takes its place, and taken away it stops', () => {
    render(<Preview />)
    act(() => playPart({ id: 'a', from: 60, to: 90 }))
    act(() => playPart({ id: 'b', from: 200, to: 230 }))
    expect(useStudio.getState()).toMatchObject({ playhead: 200, playing: true })
    act(() => endPart())
    expect(useStudio.getState().playing).toBe(false)
  })

  it('pressing Play pauses it, and it is over', () => {
    render(<Preview />)
    act(() => playPart({ id: 'a', from: 60, to: 90 }))
    fireEvent.click(screen.getByTestId('btn-play'))
    expect(useStudio.getState().playing).toBe(false)
    expect(usePart.getState().part).toBeNull()
  })

  it('the playhead put elsewhere: the timeline plays on from there', () => {
    render(<Preview />)
    act(() => playPart({ id: 'a', from: 60, to: 90 }))
    act(() => useStudio.getState().setPlayhead(150))
    run(0.3)
    expect(usePart.getState().part).toBeNull()
    expect(useStudio.getState().playing).toBe(true)
    expect(useStudio.getState().playhead).toBeGreaterThan(150)
  })
})

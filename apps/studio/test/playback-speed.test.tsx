// The speed beside Play (preview/Preview.tsx): how fast the preview plays while one edits. The video itself stays as it is.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { Preview } from '../src/preview/Preview'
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

// Render options (Open-VFX-Studio-dev specs/2026-12-12-render-dialog-design.md): size, quality and where, then Render.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { partFile, RenderDialog, sizeIn } from '../src/panels/RenderDialog'
import { useStudio } from '../src/store'

type Call = { method: string; url: string; body: unknown }
let calls: Call[] = []

beforeEach(() => {
  localStorage.clear()
  calls = []
  vi.stubGlobal('fetch', async (url: string, init?: RequestInit) => {
    calls.push({ method: init?.method ?? 'GET', url: String(url), body: init?.body ? JSON.parse(String(init.body)) : undefined })
    return new Response(JSON.stringify({ id: 'j1', kind: 'render', state: 'queued' }), { status: 200 })
  })
  useStudio.setState({
    lang: 'en',
    dir: 'C:/Videos/My Intro',
    project: { name: 'My Intro', width: 1920, height: 1080, fps: 30 } as never,
  })
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

describe('RenderDialog', () => {
  it('offers sizes in the project shape, three qualities and a path; renders with what was chosen', async () => {
    const onClose = vi.fn()
    render(<RenderDialog onClose={onClose} />)
    const sizes = screen.getAllByRole('radio', { name: /×/ }).map((r) => r.closest('label')!.textContent)
    expect(sizes).toEqual(['720p · 1280×720', 'Project · 1920×1080', '1440p · 2560×1440', '4K · 3840×2160'])
    expect((screen.getByRole('radio', { name: /Project/ }) as HTMLInputElement).checked).toBe(true)
    expect((screen.getByRole('radio', { name: 'Standard' }) as HTMLInputElement).checked).toBe(true)
    expect((screen.getByLabelText('Save to') as HTMLInputElement).value).toBe('C:/Videos/My Intro/My Intro.mp4')

    fireEvent.click(screen.getByRole('radio', { name: /1440p/ }))
    fireEvent.click(screen.getByRole('radio', { name: /High/ }))
    fireEvent.click(screen.getByRole('button', { name: 'Export' }))
    await waitFor(() => expect(calls.find((c) => c.url === '/api/render')?.body).toEqual({ outFile: 'C:/Videos/My Intro/My Intro.mp4', size: 1440, quality: 'high' }))
    await waitFor(() => expect(onClose).toHaveBeenCalled())
    expect(useStudio.getState().tab).toBe('jobs')

    // The last choice is kept for next time.
    cleanup()
    render(<RenderDialog onClose={() => {}} />)
    expect((screen.getByRole('radio', { name: /1440p/ }) as HTMLInputElement).checked).toBe(true)
    expect((screen.getByRole('radio', { name: /High/ }) as HTMLInputElement).checked).toBe(true)
  })

  it('says the sizes the core makes: the project its own, an odd side one pixel more', () => {
    expect(sizeIn(720, 1280, 720)).toEqual([1280, 720])
    expect(sizeIn(480, 853, 480)).toEqual([854, 480])
    expect(sizeIn(1081, 1081, 1920)).toEqual([1082, 1920])
    // 720 / 768 of 1366 is 1280.6.
    expect(sizeIn(720, 1366, 768)).toEqual([1282, 720])
  })

  it('a vertical project gets vertical sizes; the project size sends its own short side', async () => {
    useStudio.setState({ project: { name: 'Short', width: 1080, height: 1920, fps: 30 } as never })
    render(<RenderDialog onClose={() => {}} />)
    const sizes = screen.getAllByRole('radio', { name: /×/ }).map((r) => r.closest('label')!.textContent)
    expect(sizes).toEqual(['720p · 720×1280', 'Project · 1080×1920', '1440p · 1440×2560', '4K · 2160×3840'])
    fireEvent.click(screen.getByRole('button', { name: 'Export' }))
    await waitFor(() => expect(calls.find((c) => c.url === '/api/render')?.body).toEqual({ outFile: 'C:/Videos/My Intro/Short.mp4', size: 1080, quality: 'standard' }))
  })

  it('says which tracks are heard while one is solo, from the video that is rendered', () => {
    const track = (id: string, name: string, on: object = {}) => ({ id, name, kind: 'audio', muted: false, items: [], ...on })
    const main = (...tracks: object[]) => useStudio.setState({ project: { name: 'My Intro', width: 1920, height: 1080, fps: 30, mainSequence: 's1' } as never, currentSequence: 's1', sequences: new Map([['s1', { id: 's1', tracks }]]) as never })
    main(track('a', 'Voice'), track('b', 'Music'))
    render(<RenderDialog onClose={() => {}} />)
    expect(screen.queryByText(/solo/i)).toBeNull()
    act(() => main(track('a', 'Voice', { solo: true }), track('b', 'Music')))
    expect(screen.getByText('Solo is on: only the sound of A1 Voice will be in the video.')).toBeTruthy()
    act(() => main(track('a', 'Voice', { solo: true }), track('b', 'Music', { solo: true })))
    expect(screen.getByText('Solo is on: only the sound of A1 Voice, A2 Music will be in the video.')).toBeTruthy()
    act(() => main(track('a', 'Voice', { solo: true, muted: true }), track('b', 'Music')))
    expect(screen.getByText('Solo is on, and that track is muted: the video will have no sound.')).toBeTruthy()
  })

  it('copies the chapters of what is rendered, and says what YouTube would not take', () => {
    const items = [{ id: 'c', type: 'clip', start: 0, version: 1, asset: 'a', in: 0, out: 1500, volumeDb: 0 }]
    const chapter = (id: string, at: number, label: string) => ({ id, at, label, kind: 'chapter' })
    const main = (markers: object[]) =>
      useStudio.setState({ project: { name: 'My Intro', width: 1920, height: 1080, fps: 30, mainSequence: 's1' } as never, sequences: new Map([['s1', { id: 's1', tracks: [{ id: 'v', name: 'V', kind: 'video', muted: false, items }], markers }]]) as never })
    main([])
    render(<RenderDialog onClose={() => {}} />)
    const copy = () => screen.queryByRole('button', { name: 'Copy chapters' })
    expect(copy()).toBeNull()
    act(() => main([chapter('a', 0, 'A'), chapter('b', 300, 'B'), chapter('c', 1250, 'C')]))
    expect(copy()).toBeTruthy()
    expect(screen.getByText('The chapter at 00:41 is under 10 seconds, too short for YouTube.')).toBeTruthy()
    act(() => main([chapter('a', 0, 'A'), chapter('b', 300, 'B'), chapter('c', 1200, 'C')]))
    expect(copy()).toBeTruthy()
    expect(screen.queryByText(/for YouTube|YouTube needs/)).toBeNull()
    // A sound file has none.
    fireEvent.click(screen.getByRole('radio', { name: /WAV/ }))
    expect(copy()).toBeNull()
  })

  it('offers the selected range when one is on the timeline; the suggested name then says it is a part', async () => {
    const items = [{ id: 'c', type: 'clip', start: 0, in: 0, out: 300 }]
    const at = (range: object | null, over: object = {}) =>
      useStudio.setState({
        project: { name: 'My Intro', width: 1920, height: 1080, fps: 30, mainSequence: 's1' } as never,
        sequences: new Map([['s1', { id: 's1', tracks: [{ id: 'v', name: 'V1', kind: 'video', muted: false, items }] }]]) as never,
        currentSequence: 's1',
        range,
        ...over,
      } as never)
    const pills = () => screen.queryAllByRole('radio').map((r) => r.closest('label')!.textContent).slice(0, 2)
    const path = () => (screen.getByLabelText('Save to') as HTMLInputElement).value
    const sent = () => calls.filter((c) => c.url === '/api/render').at(-1)?.body

    at(null)
    render(<RenderDialog onClose={() => {}} />)
    expect(screen.queryByText('Whole video')).toBeNull()
    // One that covers the video, lies after it, or is on another sequence is no choice.
    act(() => at({ in: 0, out: 400 }))
    expect(screen.queryByText('Whole video')).toBeNull()
    act(() => at({ in: 300, out: 400 }))
    expect(screen.queryByText('Whole video')).toBeNull()
    act(() => at({ in: 45, out: 400 }, { currentSequence: 's2' }))
    expect(screen.queryByText('Whole video')).toBeNull()

    act(() => at({ in: 45, out: 400 }))
    expect(pills()).toEqual(['Whole video', 'Selected range · 00:00:01:15–00:00:10:00'])
    expect((screen.getByRole('radio', { name: 'Whole video' }) as HTMLInputElement).checked).toBe(true)
    expect(path()).toBe('C:/Videos/My Intro/My Intro.mp4')
    fireEvent.click(screen.getByRole('button', { name: 'Export' }))
    await waitFor(() => expect(sent()).toEqual({ outFile: 'C:/Videos/My Intro/My Intro.mp4', size: 1080, quality: 'standard' }))

    cleanup()
    render(<RenderDialog onClose={() => {}} />)
    fireEvent.click(screen.getByRole('radio', { name: /Selected range/ }))
    expect(path()).toBe('C:/Videos/My Intro/My Intro-part-1.5s-10s.mp4')
    fireEvent.click(screen.getByRole('radio', { name: 'Whole video' }))
    expect(path()).toBe('C:/Videos/My Intro/My Intro.mp4')
    fireEvent.click(screen.getByRole('radio', { name: /Selected range/ }))
    // A name the user gave stays.
    fireEvent.change(screen.getByLabelText('Save to'), { target: { value: 'C:/out/teaser.mp4' } })
    fireEvent.click(screen.getByRole('button', { name: 'Export' }))
    await waitFor(() => expect(sent()).toEqual({ outFile: 'C:/out/teaser.mp4', size: 1080, quality: 'standard', range: { in: 45, out: 300 } }))
    at(null)
  })

  it('a chosen range that goes away while it is open does not become the whole video', async () => {
    const at = (out: number, range: object | null) =>
      useStudio.setState({
        project: { name: 'My Intro', width: 1920, height: 1080, fps: 30, mainSequence: 's1' } as never,
        sequences: new Map([['s1', { id: 's1', tracks: [{ id: 'v', name: 'V1', kind: 'video', muted: false, items: [{ id: 'c', type: 'clip', start: 0, in: 0, out }] }] }]]) as never,
        currentSequence: 's1',
        range,
      } as never)
    const go = () => screen.getByRole('button', { name: 'Export' }) as HTMLButtonElement
    at(300, { in: 200, out: 260 })
    render(<RenderDialog onClose={() => {}} />)
    fireEvent.click(screen.getByRole('radio', { name: /Selected range/ }))
    // An agent makes the video end before the range.
    act(() => at(180, { in: 200, out: 260 }))
    expect((screen.getByRole('radio', { name: 'Selected range' }) as HTMLInputElement).checked).toBe(true)
    expect(screen.getByRole('alert').textContent).toMatch(/no longer in the video/)
    expect(go().disabled).toBe(true)
    fireEvent.submit(go().closest('form')!)
    expect(calls.filter((c) => c.url === '/api/render')).toEqual([])
    // Back again: as before.
    act(() => at(300, { in: 200, out: 260 }))
    expect(screen.queryByRole('alert')).toBeNull()
    expect(go().disabled).toBe(false)
    // The range taken off: the person says it is the whole video now.
    act(() => at(300, null))
    expect(go().disabled).toBe(true)
    fireEvent.click(screen.getByRole('radio', { name: 'Whole video' }))
    expect(screen.queryByRole('alert')).toBeNull()
    fireEvent.click(go())
    await waitFor(() => expect(calls.find((c) => c.url === '/api/render')?.body).toEqual({ outFile: 'C:/Videos/My Intro/My Intro.mp4', size: 1080, quality: 'standard' }))
  })

  it('a chosen range that comes to hold the whole video renders it', () => {
    const at = (out: number) =>
      useStudio.setState({
        project: { name: 'My Intro', width: 1920, height: 1080, fps: 30, mainSequence: 's1' } as never,
        sequences: new Map([['s1', { id: 's1', tracks: [{ id: 'v', name: 'V1', kind: 'video', muted: false, items: [{ id: 'c', type: 'clip', start: 0, in: 0, out }] }] }]]) as never,
        currentSequence: 's1',
        range: { in: 0, out: 200 },
      } as never)
    at(300)
    render(<RenderDialog onClose={() => {}} />)
    fireEvent.click(screen.getByRole('radio', { name: /Selected range/ }))
    act(() => at(150))
    expect(screen.queryByRole('alert')).toBeNull()
    expect((screen.getByRole('button', { name: 'Export' }) as HTMLButtonElement).disabled).toBe(false)
  })

  it('names a part as the core does', () => {
    expect(partFile('C:/v/a.b.mp4', 0, 45, 30)).toBe('C:/v/a.b-part-0s-1.5s.mp4')
    expect(partFile('final.mp4', 1801, 2400, 30)).toBe('final-part-1m00.03s-1m20s.mp4')
    expect(partFile('C:\\v.1\\내 영상', 0, 108_300, 30)).toBe('C:\\v.1\\내 영상-part-0s-1h00m10s')
  })

  it('without a path there is nothing to render; Cancel and Esc close it', () => {
    const onClose = vi.fn()
    render(<RenderDialog onClose={onClose} />)
    fireEvent.change(screen.getByLabelText('Save to'), { target: { value: '  ' } })
    expect((screen.getByRole('button', { name: 'Export' }) as HTMLButtonElement).disabled).toBe(true)
    fireEvent.click(screen.getByRole('button', { name: 'Cancel' }))
    fireEvent.keyDown(screen.getByRole('dialog'), { key: 'Escape' })
    expect(onClose).toHaveBeenCalledTimes(2)
  })
})

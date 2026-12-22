// Render options (Open-VFX-Studio-dev specs/2026-12-12-render-dialog-design.md): size, quality and where, then Render.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { RenderDialog } from '../src/panels/RenderDialog'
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
    fireEvent.click(screen.getByRole('button', { name: 'Render' }))
    await waitFor(() => expect(calls.find((c) => c.url === '/api/render')?.body).toEqual({ outFile: 'C:/Videos/My Intro/My Intro.mp4', size: 1440, quality: 'high' }))
    await waitFor(() => expect(onClose).toHaveBeenCalled())
    expect(useStudio.getState().tab).toBe('jobs')

    // The last choice is kept for next time.
    cleanup()
    render(<RenderDialog onClose={() => {}} />)
    expect((screen.getByRole('radio', { name: /1440p/ }) as HTMLInputElement).checked).toBe(true)
    expect((screen.getByRole('radio', { name: /High/ }) as HTMLInputElement).checked).toBe(true)
  })

  it('a vertical project gets vertical sizes; the project size sends no size', async () => {
    useStudio.setState({ project: { name: 'Short', width: 1080, height: 1920, fps: 30 } as never })
    render(<RenderDialog onClose={() => {}} />)
    const sizes = screen.getAllByRole('radio', { name: /×/ }).map((r) => r.closest('label')!.textContent)
    expect(sizes).toEqual(['720p · 720×1280', 'Project · 1080×1920', '1440p · 1440×2560', '4K · 2160×3840'])
    fireEvent.click(screen.getByRole('button', { name: 'Render' }))
    await waitFor(() => expect(calls.find((c) => c.url === '/api/render')?.body).toEqual({ outFile: 'C:/Videos/My Intro/Short.mp4', quality: 'standard' }))
  })

  it('says which tracks are heard while one is solo, from the video that is rendered', () => {
    const track = (id: string, name: string, on: object = {}) => ({ id, name, kind: 'audio', muted: false, items: [], ...on })
    const main = (...tracks: object[]) => useStudio.setState({ project: { name: 'My Intro', width: 1920, height: 1080, fps: 30, mainSequence: 's1' } as never, sequences: new Map([['s1', { id: 's1', tracks }]]) as never })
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

  it('without a path there is nothing to render; Cancel and Esc close it', () => {
    const onClose = vi.fn()
    render(<RenderDialog onClose={onClose} />)
    fireEvent.change(screen.getByLabelText('Save to'), { target: { value: '  ' } })
    expect((screen.getByRole('button', { name: 'Render' }) as HTMLButtonElement).disabled).toBe(true)
    fireEvent.click(screen.getByRole('button', { name: 'Cancel' }))
    fireEvent.keyDown(screen.getByRole('dialog'), { key: 'Escape' })
    expect(onClose).toHaveBeenCalledTimes(2)
  })
})

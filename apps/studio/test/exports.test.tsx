// Exports (pro editor stage 6): the formats and places of the render dialog, what is said of the file's size.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { RenderDialog } from '../src/panels/RenderDialog'
import { barsIn, roughBytes, sizeOf, withExt } from '../src/panels/exportFormats'
import { useStudio } from '../src/store'

let calls: { url: string; body: unknown }[] = []
const ALL = ['h264', 'h265', 'prores', 'gif', 'wav', 'm4a']
/** What the core says this PC can make. */
let made: string[] = ALL
const items = [{ id: 'c', type: 'clip', start: 0, in: 0, out: 300 }]

beforeEach(() => {
  localStorage.clear()
  calls = []
  made = ALL
  vi.stubGlobal('fetch', async (url: string, init?: RequestInit) => {
    calls.push({ url: String(url), body: init?.body ? JSON.parse(String(init.body)) : undefined })
    return new Response(String(url).endsWith('/api/render/formats') ? JSON.stringify({ formats: made }) : '{}', { status: 200 })
  })
  useStudio.setState({
    lang: 'en',
    dir: 'C:/v',
    jobs: [],
    range: null,
    currentSequence: 's1',
    project: { name: 'Film', width: 1920, height: 1080, fps: 30, mainSequence: 's1' } as never,
    sequences: new Map([['s1', { id: 's1', tracks: [{ id: 'v', name: 'V1', kind: 'video', muted: false, items }] }]]) as never,
  })
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
  useStudio.setState({ jobs: [] })
})

const pick = (name: string | RegExp) => fireEvent.click(screen.getByRole('radio', { name }))
const path = () => (screen.getByLabelText('Save to') as HTMLInputElement).value
const sent = () => calls.filter((c) => c.url === '/api/render').at(-1)?.body
const go = async () => {
  const before = calls.length
  fireEvent.click(screen.getByRole('button', { name: 'Export' }))
  await waitFor(() => expect(calls.length).toBeGreaterThan(before))
  return sent()
}

describe('the export dialog', () => {
  it('sends a format only when it is not the plain MP4, and names the file for it', async () => {
    render(<RenderDialog onClose={() => {}} />)
    pick('MOV (ProRes)')
    expect(path()).toBe('C:/v/Film.mov')
    fireEvent.click(screen.getByRole('checkbox', { name: 'Transparent background' }))
    expect(await go()).toEqual({ outFile: 'C:/v/Film.mov', size: 1080, quality: 'standard', format: 'prores', alpha: true })
    // H.265 has no transparency: the box goes, and is not sent.
    await screen.findByRole('radio', { name: 'MP4 (H.265)' })
    pick('MP4 (H.265)')
    expect(screen.queryByRole('checkbox')).toBeNull()
    expect(await go()).toEqual({ outFile: 'C:/v/Film.mp4', size: 1080, quality: 'standard', format: 'h265' })
    pick('MP4')
    expect(await go()).toEqual({ outFile: 'C:/v/Film.mp4', size: 1080, quality: 'standard' })
  })

  it('offers H.265 only where the graphics card can make it', async () => {
    made = ALL.filter((f) => f !== 'h265')
    render(<RenderDialog onClose={() => {}} />)
    await waitFor(() => expect(calls.some((c) => c.url.endsWith('/api/render/formats'))).toBe(true))
    await act(async () => {})
    const names = within(screen.getByRole('radiogroup', { name: 'Format' })).getAllByRole('radio').map((x) => (x as HTMLInputElement).value)
    expect(names).toEqual(['h264', 'prores', 'gif', 'wav', 'm4a'])
  })

  it('says at once that the picture is too small for H.265, and stays open', async () => {
    const onClose = vi.fn()
    render(<RenderDialog onClose={onClose} />)
    fireEvent.click(await screen.findByRole('radio', { name: 'MP4 (H.265)' }))
    const error = { code: 'H265TooSmall', message: "64x36 is too small for H.265 on this PC's graphics card; export as h264 instead" }
    vi.stubGlobal('fetch', async () => new Response(JSON.stringify({ error }), { status: 409 }))
    const showToast = vi.fn()
    useStudio.setState({ showToast })
    fireEvent.click(screen.getByRole('button', { name: 'Export' }))
    await waitFor(() => expect(showToast).toHaveBeenCalledWith('The picture is too small for H.265. Export as plain MP4 (H.264) instead.'))
    expect(onClose).not.toHaveBeenCalled()
  })

  it('a name the user gave keeps its name and gets the ending', () => {
    render(<RenderDialog onClose={() => {}} />)
    fireEvent.change(screen.getByLabelText('Save to'), { target: { value: 'D:/a/cut v1.2.mp4' } })
    pick('GIF')
    expect(path()).toBe('D:/a/cut v1.2.gif')
  })

  it('a GIF starts small, the video size stays what it was', async () => {
    render(<RenderDialog onClose={() => {}} />)
    pick('GIF')
    expect(screen.getAllByRole('radio', { name: /×/ }).map((r) => r.closest('label')!.textContent)).toEqual(['360p · 640×360', '480p · 854×480', '720p · 1280×720', 'Project · 1920×1080'])
    expect(await go()).toMatchObject({ size: 480, format: 'gif' })
    pick('MP4')
    expect(await go()).toMatchObject({ size: 1080 })
  })

  it('sound only asks for no size; its file size is said', async () => {
    render(<RenderDialog onClose={() => {}} />)
    pick('WAV sound')
    expect(screen.queryByText('Size')).toBeNull()
    expect(screen.queryByText('Quality')).toBeNull()
    expect(screen.queryByText('For')).toBeNull()
    // 10 s.
    expect(screen.getByText('About 2.9 MB.')).toBeTruthy()
    expect(await go()).toEqual({ outFile: 'C:/v/Film.wav', format: 'wav' })
  })

  it('a place has its own size, and says when the project does not fill it', async () => {
    render(<RenderDialog onClose={() => {}} />)
    pick('YouTube')
    expect(screen.getByText('1920×1080, 16:9.')).toBeTruthy()
    pick('Shorts · Reels · TikTok')
    expect(screen.getByText("1080×1920, 9:16. Bars above and below. To avoid them, set the project's size to 9:16.")).toBeTruthy()
    expect(await go()).toEqual({ outFile: 'C:/v/Film-shorts.mp4', preset: 'shorts', quality: 'standard' })
  })

  it('follows a project whose size changes while it is open', async () => {
    render(<RenderDialog onClose={() => {}} />)
    expect(screen.getByRole('radio', { name: 'Project · 1920×1080' })).toBeTruthy()
    act(() => useStudio.setState((s) => ({ project: { ...s.project!, width: 720, height: 1280 } })))
    expect((screen.getByRole('radio', { name: 'Project · 720×1280' }) as HTMLInputElement).checked).toBe(true)
    expect(await go()).toMatchObject({ size: 720 })
  })

  it('lines up one after the other without closing', async () => {
    const onClose = vi.fn()
    render(<RenderDialog onClose={onClose} />)
    fireEvent.click(screen.getByRole('button', { name: 'Add to queue' }))
    await waitFor(() => expect(sent()).toBeTruthy())
    expect(onClose).not.toHaveBeenCalled()
  })
})

describe('what is said beforehand', () => {
  const at = { quality: 'standard', alpha: false, width: 1920, height: 1080, fps: 30, seconds: 60 } as const
  it('a size only where it is known', () => {
    expect(sizeOf({ ...at, format: 'h264' })).toBeNull()
    expect(sizeOf({ ...at, format: 'gif' })).toBeNull()
    expect(sizeOf({ ...at, format: 'prores', alpha: true })).toBeNull()
    expect(sizeOf({ ...at, format: 'm4a' })).toEqual({ bytes: 1_440_000, most: false })
    const p = sizeOf({ ...at, format: 'prores' })!
    expect(p.most).toBe(true)
    expect(roughBytes(p.bytes)).toBe('1.2\u00a0GB')
    expect(sizeOf({ ...at, format: 'wav', seconds: 0 })).toBeNull()
  })
  it('bars, sizes in words, endings', () => {
    expect([barsIn('project', 1, 9), barsIn('youtube', 1280, 720), barsIn('youtube', 1080, 1920), barsIn('instagram', 1920, 1080)]).toEqual([null, null, 'sides', 'top'])
    expect([roughBytes(400), roughBytes(34_400_000), roughBytes(120_000_000)]).toEqual(['1\u00a0KB', '34\u00a0MB', '120\u00a0MB'])
    expect(withExt('C:/a.b/film', 'gif')).toBe('C:/a.b/film')
  })
})

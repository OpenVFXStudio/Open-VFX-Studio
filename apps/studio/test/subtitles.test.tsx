// @vitest-environment jsdom
// Subtitle files in the studio: dropped or picked ones become captions, one whose letters are a guess is shown first, and
// captions are saved as a file. The core is asked for all of it; what it does is tested there.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { createProject } from '@ovs/project'
import { perform } from '../src/actions'
import { importDropped } from '../src/dropFiles'
import { RenderDialog } from '../src/panels/RenderDialog'
import { useStudio } from '../src/store'
import { ReadAsDialog } from '../src/subtitles/ReadAsDialog'
import { useAsked } from '../src/subtitles/files'
import { CaptionsPanel } from '../src/words/CaptionsPanel'

const first = useStudio.getState()
let posts: { url: string; body: Record<string, unknown> }[] = []
let seq = ''
/** What the core sees in a file, by how it is read. */
const LINES: Record<string, string> = { korean: '안녕하세요', western: '¾È³ç' }
let picked: unknown[] = []

function open(captions = 0) {
  const p = createProject('Film: 1')
  seq = p.sequence.id
  const items = Array.from({ length: captions }, (_, i) => ({ id: `i${i}`, type: 'caption', start: i * 30, duration: 30, version: 1, text: `Line ${i}`, style: 'default' }))
  const tracks = [...p.sequence.tracks.filter((t) => t.kind !== 'caption'), { id: 'k', kind: 'caption', name: 'K', muted: false, items }]
  useStudio.setState({ ...first, lang: 'en', dir: 'C:\\v', tab: 'media', project: p.project, sequences: new Map([[seq, { ...p.sequence, tracks }]]), currentSequence: seq } as never)
}

beforeEach(() => {
  posts = []
  picked = []
  open()
  vi.stubGlobal('ovsDesktop', {
    shell: 'electron',
    pick: async (req: { kind: string }) => {
      picked.push(req)
      return req.kind === 'subtitlesTo' ? ['C:\\out\\words.vtt'] : ['C:\\in\\a.srt']
    },
  })
  vi.stubGlobal('fetch', async (url: string, init?: RequestInit) => {
    const ok = (v: unknown) => new Response(JSON.stringify(v), { status: 200 })
    if (init?.method !== 'POST') return ok({ formats: ['h264'] })
    const body = JSON.parse(String(init.body))
    posts.push({ url: String(url), body })
    if (url === '/api/subtitles/read') {
      const old = String(body.path).includes('old')
      const encoding = body.encoding ?? (old ? 'korean' : 'utf-8')
      return ok({ name: 'old.srt', encoding, sure: !old, lines: 2, first: [LINES[encoding] ?? 'Hello'] })
    }
    if (url === '/api/subtitles/export') return ok({ path: body.path, lines: 2 })
    return ok({ assets: [], tracks: ['k'], lines: 2 })
  })
})
afterEach(() => {
  cleanup()
  useAsked.setState({ asked: null })
  vi.unstubAllGlobals()
  useStudio.setState(first, true)
})
const imports = () => posts.filter((p) => p.url === '/api/subtitles/import').map((p) => p.body)

describe('subtitle files coming in', () => {
  it('become captions where they are dropped, and the media beside them stays media', async () => {
    await importDropped(['C:/a.SRT', 'C:/b.mp4'], { at: 45 })
    expect(imports()).toEqual([{ path: 'C:/a.SRT', at: 45, sequence: seq, actor: expect.anything() }])
    expect(posts.find((p) => p.url === '/api/import')?.body.paths).toEqual(['C:/b.mp4'])
  })

  it('open the Captions panel when they came alone, also from Import media', async () => {
    expect(await perform('import', ['C:/a.vtt'])).toBe(true)
    expect(imports()).toHaveLength(1)
    expect(posts.some((p) => p.url === '/api/import')).toBe(false)
    expect(useStudio.getState().tab).toBe('captions')
  })

  it('ask first when the letters are a guess: another way shows the lines anew, and Add takes it', async () => {
    render(<ReadAsDialog />)
    const done = importDropped(['C:/old.srt'])
    expect(await screen.findByText('안녕하세요')).toBeTruthy()
    expect(imports()).toEqual([])
    fireEvent.change(screen.getByLabelText('Read as'), { target: { value: 'western' } })
    expect(await screen.findByText('¾È³ç')).toBeTruthy()
    fireEvent.click(screen.getByRole('button', { name: 'Add' }))
    await done
    expect(imports()).toMatchObject([{ path: 'C:/old.srt', at: 0, encoding: 'western' }])
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull())
  })

  it('add nothing when the question is cancelled', async () => {
    render(<ReadAsDialog />)
    const done = importDropped(['C:/old.srt'])
    await screen.findByText('안녕하세요')
    fireEvent.click(screen.getByRole('button', { name: 'Cancel' }))
    await done
    expect(imports()).toEqual([])
    expect(useStudio.getState().tab).toBe('media')
  })

  it('are chosen from the empty Captions panel', async () => {
    render(<CaptionsPanel />)
    fireEvent.click(screen.getByRole('button', { name: 'Import file' }))
    await waitFor(() => expect(imports()).toMatchObject([{ path: 'C:\\in\\a.srt', at: 0 }]))
  })
})

describe('subtitle files going out', () => {
  it('are saved from the menu of the Captions panel, over the file the person said yes to', async () => {
    open(2)
    render(<CaptionsPanel />)
    fireEvent.click(screen.getByRole('button', { name: 'More' }))
    fireEvent.click(await screen.findByRole('menuitem', { name: 'Save as subtitles…' }))
    await waitFor(() => expect(posts).toHaveLength(1))
    expect(picked).toEqual([{ kind: 'subtitlesTo', defaultPath: 'C:\\v\\Film- 1.srt', lang: 'en' }])
    expect(posts[0]).toMatchObject({ url: '/api/subtitles/export', body: { path: 'C:\\out\\words.vtt', replace: true, sequence: seq } })
    expect(posts[0]!.body).not.toHaveProperty('tracks')
  })

  it('are a tick in the export window, only where there are captions', async () => {
    const { unmount } = render(<RenderDialog onClose={() => {}} />)
    expect(screen.queryByRole('checkbox')).toBeNull()
    unmount()
    open(2)
    render(<RenderDialog onClose={() => {}} />)
    fireEvent.click(screen.getByRole('button', { name: 'Export' }))
    await waitFor(() => expect(posts).toHaveLength(1))
    expect(posts[0]!.body).not.toHaveProperty('subtitles')
    fireEvent.click(screen.getByRole('checkbox', { name: 'Subtitle file (.srt)' }))
    fireEvent.click(screen.getByRole('button', { name: 'Export' }))
    await waitFor(() => expect(posts).toHaveLength(2))
    expect(posts[1]).toMatchObject({ url: '/api/render', body: { subtitles: true } })
  })
})

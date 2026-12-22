// Finding media in the library (workspace/find.ts, panels/MediaPanel.tsx): words, kinds, tiles, and the two ways onto the
// timeline.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import type { Asset, Op } from '@ovs/project'
import { MediaPanel, tileCover } from '../src/panels/MediaPanel'
import { findMedia, useMediaFind } from '../src/workspace/find'
import { useStudio } from '../src/store'
import { buildFixture } from './fixtures'

const asset = (id: string, path: string, more: Partial<Asset> = {}): Asset => ({ id, path, kind: 'video', durationFrames: 90, srcFps: 30, width: 1920, height: 1080, hasAudio: true, vfr: false, proxy: null, meta: {}, ...more })
const MADE = asset('p', 'generated/x/image.png', { kind: 'image', durationFrames: 0, meta: { recipe: { inputs: { prompt: 'A red kite over the sea' } } } })
const LIST = [asset('v', 'media/Beach day.mp4'), asset('s', 'media/wind.wav', { kind: 'audio' }), MADE, asset('k', 'media/바다 소리.wav', { kind: 'audio' })]
const ids = (list: readonly Asset[]) => list.map((a) => a.id)

describe('finding media', () => {
  it('every word has to be somewhere: in the name, or the words it was made with', () => {
    expect(ids(findMedia(LIST, 'beach', 'all'))).toEqual(['v'])
    expect(ids(findMedia(LIST, 'DAY  beach', 'all'))).toEqual(['v'])
    expect(ids(findMedia(LIST, 'kite', 'all'))).toEqual(['p'])
    expect(ids(findMedia(LIST, 'beach kite', 'all'))).toEqual([])
    expect(ids(findMedia(LIST, '', 'all'))).toEqual(['v', 's', 'p', 'k'])
  })
  it('a Korean name is found however its letters are stored', () => {
    expect(ids(findMedia([asset('k', 'media/바다.mp4'.normalize('NFD'))], '바다', 'all'))).toEqual(['k'])
  })
  it('by kind, and what a model made', () => {
    expect(ids(findMedia(LIST, '', 'video'))).toEqual(['v'])
    expect(ids(findMedia(LIST, '', 'audio'))).toEqual(['s', 'k'])
    expect(ids(findMedia(LIST, '', 'image'))).toEqual(['p'])
    expect(ids(findMedia(LIST, '', 'made'))).toEqual(['p'])
  })
  it('a tile’s picture covers its box at any width: its sizes are parts of the box', () => {
    // 160 x 90 in a 16:9 box: the sheet is as many boxes wide as it has columns.
    expect(tileCover({ url: '', w: 160, h: 90, cols: 10 })).toEqual({ backgroundSize: '1000cqw auto', backgroundPosition: '0cqw 0cqw' })
    // An upright one fills the width and is cut above and below alike.
    expect(tileCover({ url: '', w: 90, h: 160, cols: 10 }).backgroundPosition).toBe('0cqw -60.76cqw')
  })
})

describe('the media section', () => {
  let ops: Op[][]
  beforeEach(() => {
    ops = []
    const f = buildFixture()
    useMediaFind.setState({ text: '', kind: 'all' })
    useStudio.setState({ project: { ...f.project, assets: Object.fromEntries(LIST.map((a) => [a.id, a])) }, sequences: f.sequences, currentSequence: f.seqId, playhead: 5000, applyLocal: async (o: Op[]) => void ops.push(o) } as never)
    vi.stubGlobal('fetch', async () => new Response('{"mediaToken":"t"}', { status: 200 }))
  })
  afterEach(() => {
    cleanup()
    vi.unstubAllGlobals()
  })
  const shown = () => screen.queryAllByTestId('media-item').map((e) => e.dataset.asset)

  it('the search and the kinds narrow the tiles; nothing found says so and offers everything again', () => {
    render(<MediaPanel />)
    expect(shown()).toEqual(['v', 's', 'p', 'k'])
    fireEvent.click(screen.getByRole('radio', { name: 'Audio' }))
    expect(shown()).toEqual(['s', 'k'])
    fireEvent.change(screen.getByRole('searchbox', { name: 'Search media' }), { target: { value: 'kite' } })
    expect(shown()).toEqual([])
    fireEvent.click(screen.getByRole('button', { name: 'Show all' }))
    expect(shown()).toEqual(['v', 's', 'p', 'k'])
  })

  it('Escape in the search clears it', () => {
    render(<MediaPanel />)
    const box = screen.getByRole('searchbox', { name: 'Search media' }) as HTMLInputElement
    fireEvent.change(box, { target: { value: 'wind' } })
    fireEvent.keyDown(box, { key: 'Escape' })
    expect(box.value).toBe('')
  })

  it('a double click adds at the playhead, the button at the end', () => {
    render(<MediaPanel />)
    fireEvent.doubleClick(screen.getAllByTestId('media-item')[0]!)
    expect((ops[0]!.at(-1) as { item: { start: number } }).item.start).toBe(5000)
    fireEvent.click(screen.getAllByRole('button', { name: 'Add to timeline' })[0]!)
    expect((ops[1]!.at(-1) as { item: { start: number } }).item.start).toBeLessThan(5000)
  })

  it('a video plays in its tile while the pointer is on it, silent', async () => {
    HTMLMediaElement.prototype.play = async () => undefined
    const { container } = render(<MediaPanel />)
    fireEvent.pointerEnter(screen.getAllByTestId('media-item')[0]!)
    await waitFor(() => expect(container.querySelector('video')).toBeTruthy())
    expect(container.querySelector('video')!.muted).toBe(true)
    act(() => void fireEvent.pointerLeave(screen.getAllByTestId('media-item')[0]!))
    expect(container.querySelector('video')).toBeNull()
  })
})

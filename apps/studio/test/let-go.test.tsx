// Every <video> and <audio> that leaves the page gives its file back (ui/letGo.ts): one that keeps it keeps its buffers
// and a decoder, on the graphics card too.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { HoverVideo } from '../src/panels/MediaPanel'
import { Preview, resetSpeedMedia } from '../src/preview/Preview'
import { useStudio } from '../src/store'
import { SoundLibrary } from '../src/workspace/SoundLibrary'
import { buildFixture } from './fixtures'

let loaded: HTMLMediaElement[] = []
/** Whether the element was told that it has no file any more. */
const freed = (el: HTMLMediaElement) => !el.hasAttribute('src') && loaded.includes(el)

beforeEach(() => {
  loaded = []
  vi.spyOn(HTMLMediaElement.prototype, 'load').mockImplementation(function (this: HTMLMediaElement) {
    loaded.push(this)
  })
  vi.spyOn(HTMLMediaElement.prototype, 'play').mockImplementation(async () => undefined)
  vi.spyOn(HTMLMediaElement.prototype, 'pause').mockImplementation(() => undefined)
  vi.stubGlobal('fetch', async (url: string) => new Response(JSON.stringify(String(url) === '/api/session' ? { mediaToken: 't' } : { jobs: [], comments: [] }), { status: 200 }))
  const fx = buildFixture()
  const wind = { ...fx.project.assets.a!, id: 'w', path: 'media/wind.wav', kind: 'audio', durationFrames: 90 }
  const sequences = new Map(fx.sequences)
  const seq = sequences.get(fx.seqId)!
  const sound = { id: 'a1', kind: 'audio', name: 'a1', muted: false, items: [{ id: 'wind', type: 'clip', start: 0, version: 1, asset: 'w', in: 0, out: 90, volumeDb: 0, transform: { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 } }] }
  sequences.set(fx.seqId, { ...seq, tracks: [...seq.tracks, sound] } as never)
  resetSpeedMedia()
  useStudio.setState({ dir: 'C:/p', project: { ...fx.project, assets: { ...fx.project.assets, w: wind } }, sequences, currentSequence: fx.seqId, playhead: 0, comments: [], selection: [], controlEdit: null, lang: 'en' } as never)
})
afterEach(() => {
  cleanup()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

describe('a video or a sound that leaves the page', () => {
  it('in the preview: when the playhead leaves its clip, and when the preview goes', async () => {
    const { container, unmount } = render(<Preview />)
    await waitFor(() => expect(container.querySelectorAll('video, audio')).toHaveLength(2))
    const [video, audio] = [container.querySelector('video')!, container.querySelector('audio')!]
    act(() => useStudio.getState().setPlayhead(200))
    // clipA plays on in its own element; the wind has ended.
    expect(container.contains(video)).toBe(true)
    expect([freed(video), freed(audio)]).toEqual([false, true])
    const both = [...container.querySelectorAll('video')]
    unmount()
    expect(both).toHaveLength(2)
    expect(both.map(freed)).toEqual([true, true])
  })

  it('under the pointer in Media', async () => {
    vi.useFakeTimers()
    try {
      const { container, unmount } = render(<HoverVideo asset={useStudio.getState().project!.assets.a!} />)
      await act(async () => void (await vi.advanceTimersByTimeAsync(500)))
      const video = container.querySelector('video')!
      unmount()
      expect(freed(video)).toBe(true)
    } finally {
      vi.useRealTimers()
    }
  })

  it('listened to in the sound library', async () => {
    const played: HTMLAudioElement[] = []
    const Real = Audio
    vi.stubGlobal('Audio', function (src: string) {
      const el = new Real(src)
      played.push(el)
      return el
    })
    render(<SoundLibrary />)
    fireEvent.click(screen.getByRole('button', { name: /^(Listen|Play|Hear)/ }))
    await waitFor(() => expect(played).toHaveLength(1))
    act(() => useStudio.setState({ playing: true }))
    expect(freed(played[0]!)).toBe(true)
    act(() => useStudio.setState({ playing: false }))
  })
})

// The beats of a music clip (sound/beats.ts, BeatSection): where they fall, what catches on them, and the switch.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import type { ClipItem, Op, Sequence } from '@ovs/project'
import { api } from '../src/api'
import { beatFrames, findBeats, markedBeats, useBeats, withBeats } from '../src/sound/beats'
import { BeatSection } from '../src/sound/SoundSections'
import { useStudio } from '../src/store'
import { buildFixture } from './fixtures'

const clip = (over: Partial<ClipItem> = {}): ClipItem => ({ id: 'c', type: 'clip', start: 100, version: 2, asset: 'm', in: 60, out: 120, volumeDb: 0, transform: { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 }, ...over })
const song = { bpm: 120, beats: Array.from({ length: 24 }, (_, i) => 0.25 + i / 2) }
let seq: Sequence
let sent: Op[][]
const show = (c: ClipItem) => {
  seq = { ...seq, tracks: [{ id: 'A', kind: 'audio', name: 'A', muted: false, items: [c] }] }
  useStudio.setState({ sequences: new Map([[seq.id, seq]]) })
}
beforeEach(() => {
  const fx = buildFixture()
  const a = Object.values(fx.project.assets)[0]!
  seq = fx.sequences.get(fx.seqId)!
  sent = []
  useStudio.setState({ project: { ...fx.project, fps: 30, assets: { m: { ...a, id: 'm', kind: 'audio', hasAudio: true } } }, currentSequence: seq.id, selection: ['c'], applyLocal: vi.fn(async (ops: Op[]) => void sent.push(ops)) })
  show(clip())
  useBeats.setState({ found: {} })
})
afterEach(() => {
  cleanup()
  vi.restoreAllMocks()
})

describe('beats', () => {
  it('fall where the clip plays them: trimmed, sped up and reversed', () => {
    expect(beatFrames(clip(), song.beats, 30)).toEqual([108, 123, 138, 153])
    expect(beatFrames(clip({ speed: 2, speedFrom: 60, duration: 30 }), song.beats, 30)).toEqual([204, 212, 219, 227].map((f) => f - 100))
    const back = beatFrames(clip({ speed: -1, speedFrom: 119, duration: 60 }), song.beats, 30)
    expect(back).toHaveLength(4)
    expect(back.every((f) => f >= 100 && f < 160)).toBe(true)
  })

  it('are caught by other clips once they are found, and only of marked ones', async () => {
    vi.spyOn(api, 'get').mockResolvedValue(song as never)
    findBeats('m')
    findBeats('m')
    await waitFor(() => expect(Object.values(useBeats.getState().found)).toEqual([song]))
    expect(api.get).toHaveBeenCalledTimes(1)
    expect(withBeats(seq, [0, 100, 160])).toEqual([0, 100, 160])
    const c = clip({ beats: true })
    show(c)
    expect(withBeats(seq, [0, 100, 160])).toEqual([0, 100, 108, 123, 138, 153, 160])
    expect(withBeats(seq, [0], new Set(['c']))).toEqual([0])
    expect(markedBeats(c)).toBe(markedBeats(c))
  })

  it('are switched on for a clip, which says what was found', () => {
    const { rerender } = render(<BeatSection />)
    const on = () => screen.getByRole('switch', { name: 'Mark the beats' })
    fireEvent.click(on())
    expect(sent).toEqual([[{ op: 'setItem', sequence: seq.id, item: 'c', patch: { beats: true }, expect: 2 }]])
    show(clip({ beats: true }))
    rerender(<BeatSection />)
    expect(screen.getByRole('status').textContent).toBe('Finding the beats…')
    const file = 'm\n' + useStudio.getState().project!.assets.m!.path
    useBeats.setState({ found: { [file]: song } })
    rerender(<BeatSection />)
    expect(screen.getByRole('status').textContent).toBe('120 beats a minute, 4 on this clip.')
    useBeats.setState({ found: { [file]: { bpm: 0, beats: [] } } })
    rerender(<BeatSection />)
    expect(screen.getByRole('status').textContent).toBe('No steady beat was found in this sound.')
    fireEvent.click(on())
    expect(sent.at(-1)).toEqual([{ op: 'setItem', sequence: seq.id, item: 'c', patch: { beats: false }, expect: 2 }])
  })
})

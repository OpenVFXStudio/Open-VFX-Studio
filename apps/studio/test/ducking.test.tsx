// Ducking in the studio (sound/ducking.ts): the line the core works out, in the preview's volume and on the clip.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, renderHook } from '@testing-library/react'
import type { ClipItem, DuckPoints, Sequence } from '@ovs/project'
import { api } from '../src/api'
import { layersAt } from '../src/preview/player'
import { useDucking, useFollowDucking } from '../src/sound/ducking'
import { useStudio } from '../src/store'
import { buildFixture } from './fixtures'

const line: DuckPoints = [[10, 0], [20, -12], [30, -12], [40, 0]]
const clip = (id: string, asset: string): ClipItem => ({ id, type: 'clip', start: 0, version: 1, asset, in: 0, out: 60, volumeDb: -6, transform: { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 } })
let seq: Sequence
const put = (duck: boolean) => act(() => useStudio.setState({ sequences: new Map([[seq.id, { ...seq, tracks: seq.tracks.map((t) => (duck && t.id !== 'N' ? { ...t, duck: { by: 12, fade: 0.3 } } : t)) }]]) }))
beforeEach(() => {
  vi.useFakeTimers()
  const fx = buildFixture()
  const a = Object.values(fx.project.assets)[0]!
  const project = { ...fx.project, assets: { m: { ...a, id: 'm', kind: 'audio' as const, hasAudio: true }, v: { ...a, id: 'v', kind: 'video' as const, hasAudio: true } } }
  const t = (id: string, kind: 'audio' | 'video', asset: string) => ({ id, kind, name: id, muted: false, items: [clip(`${id}1`, asset)] })
  seq = { ...fx.sequences.get(fx.seqId)!, tracks: [t('V', 'video', 'v'), t('M', 'audio', 'm'), t('N', 'audio', 'm')] }
  useStudio.setState({ project, sequences: new Map([[seq.id, seq]]), currentSequence: seq.id })
})
afterEach(() => {
  cleanup()
  vi.useRealTimers()
  vi.restoreAllMocks()
  useDucking.setState({ ducking: {} })
})

describe('ducking in the studio', () => {
  it('asks the core after an edit, once for a burst, and not at all without a ducked track', async () => {
    const get = vi.spyOn(api, 'get').mockResolvedValue({ [seq.id]: { M: line } } as never)
    const { result } = renderHook(() => useFollowDucking())
    await act(() => vi.advanceTimersByTimeAsync(500))
    expect(get).not.toHaveBeenCalled()
    put(true)
    await act(() => vi.advanceTimersByTimeAsync(50))
    put(true)
    await act(() => vi.advanceTimersByTimeAsync(500))
    expect(get.mock.calls.map((c) => c[0])).toEqual([`/api/audio/ducking?sequence=${seq.id}`])
    expect(result.current).toEqual({ [seq.id]: { M: line } })
    put(false)
    expect(result.current).toEqual({})
  })

  it('turns down what passes the track, a video by its sound too, and nothing else', () => {
    put(true)
    const s = useStudio.getState()
    const at = (frame: number) => Object.fromEntries(layersAt(frame, { ...s, ducking: { [seq.id]: { M: line, V: line } } }).flatMap((l) => ('volume' in l ? [[l.itemId, Math.round(20 * Math.log10(l.volume) * 100) / 100]] : [])))
    expect(at(5)).toEqual({ V1: -6, M1: -6, N1: -6 })
    expect(at(15)).toEqual({ V1: -12, M1: -12, N1: -6 })
    expect(at(25)).toEqual({ V1: -18, M1: -18, N1: -6 })
    // Until the core has answered, it plays as it is.
    expect(layersAt(25, s).every((l) => !('volume' in l) || Math.abs(20 * Math.log10(l.volume) + 6) < 1e-6)).toBe(true)
  })
})

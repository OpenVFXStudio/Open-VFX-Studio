import { describe, expect, it } from 'vitest'
import type { Asset, Sequence } from '@ovs/project'
import { addToTimelineOps, assetName, describeAsset } from '../src/media'

const T = { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 }
const asset = (o: Partial<Asset>): Asset =>
  ({ id: 'a', path: 'media/clip one.mp4', kind: 'video', durationFrames: 300, srcFps: 30, width: 1920, height: 1080, hasAudio: true, vfr: false, proxy: null, meta: {}, ...o }) as Asset
const seq = (tracks: unknown[]): Sequence => ({ id: 'q', name: 'Main', tracks, markers: [], comments: [] }) as unknown as Sequence
const track = (id: string, kind: string, items: unknown[] = []) => ({ id, kind, name: id, muted: false, items })

describe('addToTimelineOps', () => {
  it('appends a video to the end of the first video track, the whole file', () => {
    const s = seq([track('v1', 'video', [{ id: 'x', type: 'clip', start: 0, version: 1, asset: 'z', in: 0, out: 90, volumeDb: 0, transform: T }]), track('a1', 'audio')])
    expect(addToTimelineOps(s, asset({}), 30)).toEqual([
      { op: 'addItem', sequence: 'q', track: 'v1', item: { type: 'clip', start: 90, asset: 'a', in: 0, out: 300, volumeDb: 0, transform: T } },
    ])
  })

  it('puts audio on an audio track and images on video for five seconds', () => {
    const s = seq([track('v1', 'video'), track('a1', 'audio')])
    expect(addToTimelineOps(s, asset({ kind: 'audio' }), 30)[0]).toMatchObject({ track: 'a1' })
    expect(addToTimelineOps(s, asset({ kind: 'image', durationFrames: 0 }), 30)[0]).toMatchObject({ track: 'v1', item: { in: 0, out: 150 } })
  })

  it('drops at a given frame on a given track when the kinds fit, else falls back to the first fitting track', () => {
    const s = seq([track('v1', 'video'), track('v2', 'video'), track('a1', 'audio')])
    expect(addToTimelineOps(s, asset({}), 30, { at: 45, track: 'v2' })[0]).toMatchObject({ track: 'v2', item: { start: 45 } })
    expect(addToTimelineOps(s, asset({}), 30, { at: 45, track: 'a1' })[0]).toMatchObject({ track: 'v1', item: { start: 45 } })
  })

  it('never drops on top of another clip: the next free track of that kind, else a new one', () => {
    const busy = (id: string) => track(id, 'video', [{ id: `x${id}`, type: 'clip', start: 0, version: 1, asset: 'z', in: 0, out: 200, volumeDb: 0, transform: T }])
    const s = seq([busy('v1'), track('v2', 'video'), track('a1', 'audio')])
    expect(addToTimelineOps(s, asset({}), 30, { at: 100, track: 'v1' })[0]).toMatchObject({ track: 'v2', item: { start: 100 } })
    const full = seq([busy('v1'), busy('v2')])
    const ops = addToTimelineOps(full, asset({}), 30, { at: 100, track: 'v1' })
    expect(ops[0]).toMatchObject({ op: 'addTrack', kind: 'video', name: 'V3' })
    expect(ops[1]).toMatchObject({ track: (ops[0] as { id: string }).id, item: { start: 100 } })
  })

  it('puts nothing on a locked track: the next one of that kind, else a new one', () => {
    const locked = (id: string) => ({ ...track(id, 'video'), locked: true })
    expect(addToTimelineOps(seq([locked('v1'), track('v2', 'video')]), asset({}), 30)[0]).toMatchObject({ op: 'addItem', track: 'v2' })
    expect(addToTimelineOps(seq([locked('v1')]), asset({}), 30, { at: 10, track: 'v1' })[0]).toMatchObject({ op: 'addTrack', name: 'V2' })
  })

  it('makes a track when the sequence has none of that kind', () => {
    const ops = addToTimelineOps(seq([track('c', 'caption')]), asset({ kind: 'audio' }), 30)
    expect(ops[0]).toMatchObject({ op: 'addTrack', sequence: 'q', kind: 'audio', name: 'A1' })
    const id = (ops[0] as { id: string }).id
    expect(id).toBeTruthy()
    expect(ops[1]).toMatchObject({ op: 'addItem', track: id, item: { start: 0 } })
  })

  it('refuses a file that is missing on disk', () => {
    expect(addToTimelineOps(seq([track('v1', 'video')]), asset({ missing: true }), 30)).toEqual([])
  })
})

describe('asset labels', () => {
  it('names an asset by its file name and describes it plainly', () => {
    expect(assetName(asset({ path: 'C:\\media\\clip one.mp4' }))).toBe('clip one.mp4')
    expect(describeAsset(asset({}), 30)).toBe('Video · 0:10 · 1920×1080')
    expect(describeAsset(asset({ kind: 'audio', durationFrames: 30 * 75, width: null, height: null }), 30)).toBe('Audio · 1:15')
    expect(describeAsset(asset({ kind: 'image', durationFrames: 0, width: 800, height: 600 }), 30)).toBe('Image · 800×600')
  })

  it('names a control map by its kind', () => {
    const map = asset({ kind: 'image', durationFrames: 0, width: 512, height: 512, role: 'control', meta: { control: { kind: 'pose' } } })
    expect(describeAsset(map, 30)).toBe('Control map (pose) · 512×512')
  })
})

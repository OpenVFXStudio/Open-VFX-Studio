// The recorder smoke's verdict (OVS_RECORDER_SMOKE=1, smoke-recorder.mjs): what a saved recording must look like for
// the smoke to pass. Pure: it reads the done view's result, the project's assets and the sequence.
import { describe, expect, it } from 'vitest'
import { smokeVerdict, type SmokeFacts } from '../src/recorderSmoke.js'

const KINDS = ['screen', 'systemSound', 'webcam', 'mic'] as const

function facts(over: { frames?: Partial<Record<(typeof KINDS)[number], number>>; starts?: Partial<Record<(typeof KINDS)[number], number>>; shareTrack?: boolean; protectedWindow?: boolean; skip?: (typeof KINDS)[number][] } = {}): SmokeFacts {
  const frames = { screen: 120, systemSound: 120, webcam: 119, mic: 121, ...over.frames }
  const starts = { screen: 0, systemSound: 1, webcam: 0, mic: 1, ...over.starts }
  const kinds = KINDS.filter((k) => !over.skip?.includes(k))
  const assets: Record<string, { id: string; durationFrames: number }> = {}
  for (const k of kinds) assets[`a-${k}`] = { id: `a-${k}`, durationFrames: frames[k] }
  const tracks = kinds.map((k, i) => ({ id: over.shareTrack && i === 1 ? 't-screen' : `t-${k}`, items: [{ id: `i-${k}`, start: starts[k] }] }))
  if (over.shareTrack) {
    tracks[0]!.items.push(tracks[1]!.items[0]!)
    tracks.splice(1, 1)
  }
  return {
    planned: [...KINDS],
    result: {
      assets: kinds.map((k) => ({ source: k, asset: `a-${k}` })),
      tracks: kinds.map((k, i) => ({ source: k, track: over.shareTrack && i === 1 ? 't-screen' : `t-${k}` })),
      clips: kinds.map((k) => ({ source: k, clip: `i-${k}` })),
      skipped: over.skip ?? [],
    },
    project: { fps: 30, assets },
    sequence: { tracks },
    contentProtected: over.protectedWindow ?? true,
  }
}

describe('smokeVerdict', () => {
  it('passes four 4-second sources on their own tracks and says their durations and starts', () => {
    const v = smokeVerdict(facts())
    expect(v.problems).toEqual([])
    expect(v.ok).toBe(true)
    expect(v.line).toBe('OVS_RECORDER_SMOKE ok screen=4.00 sound=4.00 webcam=3.97 mic=4.03')
    expect(v.durations).toEqual({ screen: 4, systemSound: 4, webcam: 119 / 30, mic: 121 / 30 })
    expect(v.starts).toEqual({ screen: 0, systemSound: 1, webcam: 0, mic: 1 })
  })

  it('fails a source outside 4.0 ± 0.3 s', () => {
    const v = smokeVerdict(facts({ frames: { screen: 110, systemSound: 110, webcam: 110, mic: 110 } }))
    expect(v.ok).toBe(false)
    expect(v.line).toMatch(/^OVS_RECORDER_SMOKE FAILED screen=3\.67/)
    expect(v.problems.join(' ')).toMatch(/screen is 3\.67 s/)
  })

  it('fails sources that differ by more than 2 frames', () => {
    const v = smokeVerdict(facts({ frames: { screen: 116, mic: 124 } }))
    expect(v.ok).toBe(false)
    expect(v.problems.join(' ')).toMatch(/differ by 8 frames/)
  })

  it('takes a wider spread when the pass says so', () => {
    const f = facts({ frames: { screen: 118, systemSound: 121, webcam: 120, mic: 120 } })
    expect(smokeVerdict(f).ok).toBe(false)
    f.maxSpreadFrames = 3
    expect(smokeVerdict(f).problems).toEqual([])
  })

  it('fails a missing or skipped source', () => {
    const v = smokeVerdict(facts({ skip: ['webcam'] }))
    expect(v.ok).toBe(false)
    expect(v.line).toContain('webcam=missing')
  })

  it('fails two clips on one track', () => {
    const v = smokeVerdict(facts({ shareTrack: true }))
    expect(v.ok).toBe(false)
    expect(v.problems.join(' ')).toMatch(/own track/)
  })

  it('fails a recorder window that was not content-protected', () => {
    const v = smokeVerdict(facts({ protectedWindow: false }))
    expect(v.ok).toBe(false)
    expect(v.problems.join(' ')).toMatch(/content-protected/)
  })

  it('leaves out a source the run could not record here, and says so in the line', () => {
    const f = facts({ skip: ['systemSound'] })
    f.planned = ['screen', 'webcam', 'mic']
    const v = smokeVerdict(f)
    expect(v.problems).toEqual([])
    expect(v.ok).toBe(true)
    expect(v.line).toBe('OVS_RECORDER_SMOKE ok screen=4.00 sound=unavailable webcam=3.97 mic=4.03')
  })

  it('names its pass, and the sources a pass does not record', () => {
    const f = facts({ skip: ['webcam', 'mic'] })
    f.planned = ['screen', 'systemSound']
    f.pass = 'real'
    f.absent = { webcam: 'off', mic: 'off' }
    const v = smokeVerdict(f)
    expect(v.ok).toBe(true)
    expect(v.line).toBe('OVS_RECORDER_SMOKE real ok screen=4.00 sound=4.00 webcam=off mic=off')
  })
})

// A scene item's `in` point: it starts that many frames into the scene, which is that much longer.
import { describe, expect, it } from 'vitest'
import { createProject, DEFAULT_TRANSFORM } from '../src/index.js'
import { resolveTimeline } from '../src/resolve.js'

function setup(over: Record<string, unknown>) {
  const { project, sequence } = createProject('t')
  sequence.tracks[0]!.items.push({ id: 's1', type: 'scene', src: 'scenes/a.html', start: 30, version: 1, duration: 60, props: {}, transform: DEFAULT_TRANSFORM, ...over } as never)
  return { project, sequences: new Map([[sequence.id, sequence]]), seq: sequence.id }
}

describe('resolve: scene in points', () => {
  it('a scene without one starts at its beginning', () => {
    const s = setup({})
    const [l] = resolveTimeline(s.project, s.sequences, s.seq, { start: 40, end: 50 })
    expect(l!.source).toMatchObject({ scene: 'scenes/a.html', inSec: 10 / 30, durationFrames: 60 })
  })

  it('a scene with one starts partway in', () => {
    const s = setup({ in: 90 })
    const [l] = resolveTimeline(s.project, s.sequences, s.seq, { start: 40, end: 50 })
    expect(l!.source).toMatchObject({ scene: 'scenes/a.html', inSec: 100 / 30, durationFrames: 150 })
    expect([l!.start, l!.end]).toEqual([40, 50])
  })
})

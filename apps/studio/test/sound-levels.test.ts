import { describe, expect, it } from 'vitest'
import { channelGain } from '@ovs/project/levels'
import { IDENTITY } from '@ovs/project/sound'
import type { Project, Sequence } from '@ovs/project'
import cases from '../../../conformance/sound/levels.json' with { type: 'json' }
import { layersAt } from '../src/preview/player'
import type { Ducking } from '../src/sound/ducking'

type Case = { name: string; ducking?: Ducking; project: Project; sequences: Sequence[]; sequence: string; sources: Record<string, { hz: number; amp: number }[]>; expect: { levels: { frame: number; hz: number; left: number; right: number }[] } }

// The same numbers the render is measured against (crates/ovs-render/tests/sound.rs): what each element of the preview
// is told to play, summed per tone.
describe('the preview plays the levels of conformance/sound/levels.json', () => {
  for (const c of cases as unknown as Case[])
    it(c.name, () => {
      const src = { project: c.project, sequences: new Map(c.sequences.map((s) => [s.id, s])), currentSequence: c.sequence, ...(c.ducking ? { ducking: c.ducking } : {}) }
      for (const l of c.expect.levels) {
        const [asset, ch] = Object.entries(c.sources).flatMap(([id, tones]) => tones.flatMap((t, i) => (t.hz === l.hz ? [[id, i] as const] : [])))[0]!
        const tones = c.sources[asset]!
        const { amp } = tones[ch]!
        const one = tones.length === 1
        let [left, right] = [0, 0]
        for (const p of layersAt(l.frame, src)) {
          if ((p.type !== 'video' && p.type !== 'audio') || p.assetId !== asset || (p.type === 'video' && (p.silent || p.speed?.wav))) continue
          expect(c.sequences[0]!.tracks.some((t) => t.id === p.track)).toBe(true)
          const g = p.volume * channelGain(tones.length) * amp
          const [a, b, x, y] = p.mix ?? IDENTITY
          left += g * (one ? a + b : ch === 0 ? a : b)
          right += g * (one ? x + y : ch === 0 ? x : y)
        }
        // The case measures 5 ms into the frame; the preview sets its gains at the frame's start (a fade of 30 dB in 2 s
        // moves by 0.08 dB in that time, a step back of 12 dB in half a second by 0.12, two of them by more).
        const db = (got: number, want: number) => expect(Math.abs(want < 1e-5 ? got : 20 * Math.log10(got / want))).toBeLessThan(c.ducking ? 0.25 : 0.1)
        db(left, l.left)
        db(right, l.right)
      }
    })
})

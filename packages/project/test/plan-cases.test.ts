// Replays conformance/plan/plan-cases.json, which the Rust plans pass too, and holds the planners to their speed.
// Regenerate with `pnpm exec tsx scripts/gen-plan-cases.ts`.
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { describe, expect, it } from 'vitest'
import { insertGap, moveItems, rippleDelete, trimItems, type Item, type Plan } from '../src/index.js'
import { applied, cap, clip, runPlanCase, sequence, sourceFrames, track, type PlanCase } from './plan-kit.js'

const cases = JSON.parse(readFileSync(fileURLToPath(new URL('../../../conformance/plan/plan-cases.json', import.meta.url)), 'utf8')) as PlanCase[]

describe('plan cases', () => {
  it('have unique names and cover every planner two languages share, with and without a stop', () => {
    expect(new Set(cases.map((c) => c.name)).size).toBe(cases.length)
    expect([...new Set(cases.map((c) => c.call.fn))].sort()).toEqual(['closeGap', 'detachAudio', 'duplicateItems', 'insertGap', 'moveItems', 'pasteSettings', 'placeClip', 'replaceClip', 'rippleDelete'])
    expect([...new Set(cases.map((c) => c.expect.stopped?.why ?? 'none'))].sort()).toEqual(['collision', 'drifted', 'locked', 'noRoom', 'none'])
  })
  for (const { expect: want, ...input } of cases)
    it(input.name, () => {
      const before = structuredClone(input)
      expect(runPlanCase(input)).toStrictEqual(want)
      expect(input).toStrictEqual(before)
    })
})

describe('speed', () => {
  // 8 video, 21 sound and 91 caption tracks, about 900 items.
  const items = (t: string, n: number, make: (id: string, start: number, end: number) => Item) => Array.from({ length: n }, (_, i) => make(`${t}-${i}`, i * 40 + 20, i * 40 + 50))
  const seq = sequence(
    ...Array.from({ length: 8 }, (_, i) => track(`v${i}`, 'video', items(`v${i}`, 25, clip))),
    ...Array.from({ length: 21 }, (_, i) => track(`a${i}`, 'audio', items(`a${i}`, 12, clip))),
    ...Array.from({ length: 91 }, (_, i) => track(`c${i}`, 'caption', items(`c${i}`, 5, cap))),
  )
  const all = seq.tracks.flatMap((t) => t.items.map((i) => i.id))
  const plans: Record<string, () => Plan> = {
    rippleDelete: () => rippleDelete(seq, ['v0-0']),
    insertGap: () => insertGap(seq, 0, 10),
    'trimItems with ripple': () => trimItems(seq, ['v0-0'], 'end', -10, { ripple: true, sourceFrames }),
    'moveItems, all of them': () => moveItems(seq, all, { delta: 7, trackDelta: 0 }),
  }
  for (const [name, plan] of Object.entries(plans))
    it(`${name}: 120 tracks and ${all.length} items`, () => {
      const times: number[] = []
      let p = plan()
      for (let i = 0; i < 20; i++) {
        const t = performance.now()
        p = plan()
        times.push(performance.now() - t)
      }
      expect(p.ops.length).toBeGreaterThan(600)
      const t = performance.now()
      applied(seq, p)
      const apply = performance.now() - t
      const mid = times.sort((a, b) => a - b)[10]!
      if (process.env.PLAN_TIMES) console.log(`${name}: ${mid.toFixed(2)} ms to plan ${p.ops.length} ops, ${apply.toFixed(1)} ms to apply them`)
      // A few milliseconds on the machine it was written on; the limit leaves room for a slow, busy one.
      expect(mid).toBeLessThan(30)
    })
})

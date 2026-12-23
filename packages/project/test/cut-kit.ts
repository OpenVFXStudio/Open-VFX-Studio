// conformance/plan/cut-cases.json: its format, and how a case runs here (scripts/gen-cut-cases.ts writes them).
import { applyOps, cutRanges, type Range, type Stop } from '../src/index.js'
import { toOpState, toWire, type WireState } from './conformance-runner.js'
import { human, idMaker } from './plan-kit.js'

export type CutCase = {
  name: string
  state: WireState
  sequence: string
  ranges: Range[]
  tracks?: string[]
  /** The joins are soft: a frame of fade on each side of them. */
  soft?: true
  expect: { state: WireState; stopped: Stop | null }
}

export function runCutCase(c: Omit<CutCase, 'expect'>): CutCase['expect'] {
  const state = toOpState(c.state)
  const plan = cutRanges(state, c.sequence, c.ranges, { newId: idMaker(), ...(c.tracks ? { tracks: c.tracks } : {}), ...(c.soft ? { soft: true } : {}) })
  const r = applyOps(state, plan.ops, human, new Map())
  if (!r.ok) throw new Error(`${c.name}: ${r.error.code}: ${r.error.message}`)
  return { state: toWire(r.state), stopped: plan.stopped ?? null }
}

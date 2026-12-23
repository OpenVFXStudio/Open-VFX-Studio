// Replays the committed conformance corpus (conformance/{ops,history,resolve,keys}/*.json) through the TypeScript
// implementation. The Rust core loads the same files, so this guards against hand edits to the corpus and
// against TS-side drift. Regenerate with `pnpm exec tsx scripts/gen-conformance.ts`.
import { readdirSync, readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { describe, expect, it } from 'vitest'
import {
  jsonify,
  runCutsCase,
  type CutsCase,
  runHistoryCase,
  runOpsCase,
  runResolveCase,
  runScalarCase,
  runTimeMapCase,
  runValuesCase,
  runWithSpeedCase,
  type HistoryCase,
  type OpsCase,
  type ResolveCase,
  type ScalarCase,
  type TimeMapCase,
  type ValuesCase,
  type WithSpeedCase,
} from './conformance-runner.js'

const ROOT = fileURLToPath(new URL('../../../conformance/', import.meta.url))

function load<T extends { name: string }>(dir: string, only?: string): Array<{ file: string; c: T }> {
  const out: Array<{ file: string; c: T }> = []
  for (const f of readdirSync(`${ROOT}${dir}`).filter((x) => (only ? x === only : x.endsWith('.json'))).sort()) {
    const cases = JSON.parse(readFileSync(`${ROOT}${dir}/${f}`, 'utf8')) as T[]
    expect(Array.isArray(cases), `${dir}/${f} must be an array of cases`).toBe(true)
    for (const c of cases) out.push({ file: f, c })
  }
  return out
}

const opsCases = load<OpsCase>('ops')
const historyCases = load<HistoryCase>('history')
const resolveCases = load<ResolveCase>('resolve')
const scalarCases = load<ScalarCase>('keys', 'scalar.json')
const valuesCases = load<ValuesCase>('keys', 'values.json')
const timemapAll = load<TimeMapCase | WithSpeedCase>('keys', 'timemap.json')
const timemapCases = timemapAll.filter((x): x is { file: string; c: TimeMapCase } => !('clip' in x.c))
const withSpeedCases = timemapAll.filter((x): x is { file: string; c: WithSpeedCase } => 'clip' in x.c)

describe('transition and fade cases', () => {
  for (const { file, c } of load<CutsCase>('keys', 'cuts.json')) {
    it(`${file}: ${c.name}`, () => {
      const { expect: want, ...input } = c
      expect(runCutsCase(input)).toStrictEqual(want)
    })
  }
})

describe('corpus shape', () => {
  it('is big enough and has unique case names per folder', () => {
    expect(opsCases.length).toBeGreaterThanOrEqual(60)
    expect(resolveCases.length).toBeGreaterThanOrEqual(15)
    expect(historyCases.length).toBeGreaterThanOrEqual(20)
    for (const list of [opsCases, historyCases, resolveCases]) {
      const names = list.map((x) => x.c.name)
      expect(new Set(names).size).toBe(names.length)
    }
  })

  it('covers every op type and every error code in ops cases', () => {
    const seen = new Set<string>()
    const codes = new Set<string>()
    for (const { c } of opsCases) {
      for (const op of c.ops) if (typeof op === 'object' && op !== null) seen.add(op.op)
      const err = c.expect.error as { code: string } | undefined
      if (err) codes.add(err.code)
    }
    expect([...seen].filter((o) => o !== 'explode').sort()).toEqual(
      [
        'addAsset', 'addComment', 'addItem', 'addMarker', 'addSequence', 'addTrack', 'deleteItem', 'editBins', 'moveItem',
        'removeAsset', 'removeComment', 'removeMarker', 'removeSequence', 'removeTrack', 'restoreItems', 'setAsset',
        'setComment', 'setItem', 'setTrack', 'splitItem', 'trimItem', 'moveTrack', 'setMarker',
        'setLoudness', 'setMaster', 'setProject', 'setSequence',
      ].sort(),
    )
    expect([...codes].sort()).toEqual(['Invalid', 'Locked', 'NotFound', 'Overlap', 'StaleVersion'])
  })

  it('has history cases for conflicts with and without force, the R35 guards and throwing targets', () => {
    const has = (p: (c: HistoryCase) => boolean) => historyCases.some((x) => p(x.c))
    expect(has((c) => c.force && (c.expect.conflicts as string[]).length > 0 && c.expect.applied === true)).toBe(true)
    expect(has((c) => !c.force && (c.expect.conflicts as string[]).length > 0 && c.expect.applied === false)).toBe(true)
    expect(has((c) => (c.expect.conflicts as string[] | undefined)?.some((x) => x.startsWith('comment:')) ?? false)).toBe(true)
    expect(has((c) => c.expect.throws === true)).toBe(true)
  })
})

describe('ops cases', () => {
  for (const { file, c } of opsCases) {
    it(`${file}: ${c.name}`, () => {
      const { expect: want, ...input } = c
      const before = structuredClone(input)
      expect(runOpsCase(input)).toStrictEqual(want)
      // the runner never mutates what it was given
      expect(input).toStrictEqual(before)
    })
  }
})

describe('history cases', () => {
  for (const { file, c } of historyCases) {
    it(`${file}: ${c.name}`, () => {
      const { expect: want, ...input } = c
      const before = structuredClone(input)
      expect(runHistoryCase(input)).toStrictEqual(want)
      expect(input).toStrictEqual(before)
    })
  }
})

describe('resolve cases', () => {
  for (const { file, c } of resolveCases) {
    it(`${file}: ${c.name}`, () => {
      const { expect: want, ...input } = c
      const before = structuredClone(input)
      expect(runResolveCase(input)).toStrictEqual(want)
      expect(input).toStrictEqual(before)
    })
  }
})

describe('keys scalar cases', () => {
  it('has cases with unique names', () => {
    expect(scalarCases.length).toBeGreaterThanOrEqual(15)
    const names = scalarCases.map((x) => x.c.name)
    expect(new Set(names).size).toBe(names.length)
  })
  for (const { file, c } of scalarCases) {
    it(`${file}: ${c.name}`, () => {
      const { expect: want, ...input } = c
      const before = structuredClone(input)
      expect(runScalarCase(input)).toStrictEqual(want)
      expect(input).toStrictEqual(before)
    })
  }
})

describe('keys values cases', () => {
  it('has cases with unique names', () => {
    expect(valuesCases.length).toBeGreaterThanOrEqual(5)
    const names = valuesCases.map((x) => x.c.name)
    expect(new Set(names).size).toBe(names.length)
  })
  for (const { file, c } of valuesCases) {
    it(`${file}: ${c.name}`, () => {
      const { expect: want, ...input } = c
      const before = structuredClone(input)
      expect(runValuesCase(input)).toStrictEqual(want)
      expect(input).toStrictEqual(before)
    })
  }
})

describe('keys timemap cases', () => {
  it('has cases with unique names', () => {
    expect(timemapCases.length).toBeGreaterThanOrEqual(20)
    const names = timemapCases.map((x) => x.c.name)
    expect(new Set(names).size).toBe(names.length)
  })
  for (const { file, c } of timemapCases) {
    it(`${file}: ${c.name}`, () => {
      const { expect: want, ...input } = c
      const before = structuredClone(input)
      expect(runTimeMapCase(input)).toStrictEqual(want)
      expect(input).toStrictEqual(before)
    })
  }
  it('has withSpeed cases, refusals among them', () => {
    expect(withSpeedCases.length).toBeGreaterThanOrEqual(10)
    expect(withSpeedCases.some((x) => 'error' in x.c.expect)).toBe(true)
    const names = timemapAll.map((x) => x.c.name)
    expect(new Set(names).size).toBe(names.length)
  })
  for (const { file, c } of withSpeedCases) {
    it(`${file}: withSpeed ${c.name}`, () => {
      const { expect: want, ...input } = c
      expect(runWithSpeedCase(input)).toStrictEqual(want)
    })
  }
})

describe('plain JSON', () => {
  it('survives a stringify/parse round trip unchanged (no undefined, NaN or Infinity anywhere)', () => {
    for (const { c } of [...opsCases, ...historyCases, ...resolveCases, ...scalarCases, ...valuesCases, ...timemapAll]) expect(jsonify(c)).toStrictEqual(c)
  })
})

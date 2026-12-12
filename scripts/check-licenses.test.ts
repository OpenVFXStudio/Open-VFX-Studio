import { describe, expect, it } from 'vitest'
// @ts-expect-error plain .mjs without types
import { evaluate } from './check-licenses.mjs'

describe('check-licenses evaluate', () => {
  it('fails closed on output without JSON', () => {
    expect(evaluate('No licenses found', true).ok).toBe(false)
    expect(evaluate('', false).ok).toBe(false)
    expect(evaluate('{ broken', false).ok).toBe(false)
  })
  it('fails on empty result when prod deps are declared', () => {
    expect(evaluate('{}', true).ok).toBe(false)
    expect(evaluate('{}', false).ok).toBe(true)
  })
  it('rejects bad licenses and remotion, accepts OR expressions', () => {
    expect(evaluate('{"GPL-3.0":[{"name":"x"}]}', true).ok).toBe(false)
    expect(evaluate('{"MIT":[{"name":"@remotion/cli"}]}', true).ok).toBe(false)
    expect(evaluate('{"(MIT OR GPL-3.0)":[{"name":"y"}]}', true).ok).toBe(true)
  })
})

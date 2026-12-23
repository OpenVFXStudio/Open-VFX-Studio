// The chapter list for YouTube: the shared cases, which the Rust twin passes too.
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { describe, expect, it } from 'vitest'
import { chaptersOf, type Marker } from '../src/index.js'

type Case = { name: string; fps: number; from: number; to: number; markers: [number, string, Marker['kind']][]; expect: unknown }
const cases = JSON.parse(readFileSync(fileURLToPath(new URL('../../../conformance/plan/chapters.json', import.meta.url)), 'utf8')) as Case[]

describe('the chapters for YouTube', () => {
  it.each(cases.map((c) => [c.name, c] as const))('%s', (_, c) => {
    const markers = c.markers.map(([at, label, kind], i): Marker => ({ id: `m${i}`, at, label, kind }))
    expect(chaptersOf(markers, c.fps, c.from, c.to)).toEqual(c.expect)
  })
})

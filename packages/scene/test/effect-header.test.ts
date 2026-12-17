// The effect header in TypeScript (stage 3): every case of conformance/effects/headers.json, which the Rust parser
// (crates/ovs-project/tests/conformance_effect_header.rs) runs too, so the two parsers give the same headers and the
// same refusals. Plan: Open-VFX-Studio-dev plans/2026-12-18-effect-pages (Task 5).
import { describe, it, expect } from 'vitest'
import { readFileSync } from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { parseEffectHeader, MAX_SETTINGS, MAX_OPTIONS, MAX_TITLE, MAX_TEXT } from '../src/effect-header'

type Case = {
  name: string
  page: string
  expect: { header: unknown } | { error: string } | { errorContains: string[] }
}

const file = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../../conformance/effects/headers.json')
const cases = JSON.parse(readFileSync(file, 'utf8')) as Case[]

describe('the effect header corpus', () => {
  it('has its cases', () => {
    expect(cases.length).toBeGreaterThanOrEqual(100)
    expect(new Set(cases.map((c) => c.name)).size).toBe(cases.length)
  })

  for (const c of cases) {
    it(c.name, () => {
      const got = parseEffectHeader(c.page)
      if ('header' in c.expect) {
        expect(got).toEqual({ ok: true, header: c.expect.header })
      } else if ('error' in c.expect) {
        expect(got).toEqual({ ok: false, error: c.expect.error })
      } else {
        expect(got.ok).toBe(false)
        const error = got.ok ? '' : got.error
        for (const part of c.expect.errorContains) expect(error).toContain(part)
      }
    })
  }
})

describe('the effect header', () => {
  it("has the Rust parser's bounds", () => {
    expect([MAX_SETTINGS, MAX_OPTIONS, MAX_TITLE, MAX_TEXT]).toEqual([64, 64, 80, 400])
  })

  it('gives settings as plain data with Korean labels as own keys', () => {
    const r = parseEffectHeader(
      '<!-- ovs-effect: {"title":"G","about":"","settings":[{"name":"strength","kind":"number","min":0,"max":1,"default":0.5}],"ko":{"title":"지","about":"","labels":{"strength":"세기"}}} -->',
    )
    if (!r.ok) throw new Error(r.error)
    expect(r.header.settings[0]).toEqual({ name: 'strength', kind: 'number', min: 0, max: 1, default: 0.5 })
    expect(Object.getPrototypeOf(r.header.ko!.labels)).toBe(Object.prototype)
    expect(r.header.ko!.labels.strength).toBe('세기')
  })
})

// The built-in effects (playbooks/effects/): their headers parse here as they do in Rust (Task 8), with a Korean
// title, about and a label for every setting.
describe('the built-in effect pages', () => {
  const dir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../../playbooks/effects')
  for (const name of ['glitch', 'chromatic-aberration', 'vignette', 'film-grain']) {
    it(`${name} has a complete header`, () => {
      const r = parseEffectHeader(readFileSync(path.join(dir, `${name}.html`), 'utf8'))
      if (!r.ok) throw new Error(r.error)
      const { header } = r
      expect(header.ko?.title).toBeTruthy()
      expect(header.ko?.about).toBeTruthy()
      expect(Object.keys(header.ko?.labels ?? {}).sort()).toEqual(header.settings.map((s) => s.name).sort())
      for (const s of header.settings) expect(s.label, s.name).toBeTruthy()
    })
  }
})

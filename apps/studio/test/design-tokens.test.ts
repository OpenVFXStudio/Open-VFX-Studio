import { describe, expect, it } from 'vitest'
import { existsSync, readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'

// DESIGN.md §2-3: every colour, corner and type size is a token on :root; components use the tokens, and each
// component's look is set once (no later "rounds" that override earlier rules for the same selector).

let dir = process.cwd()
while (!existsSync(join(dir, 'apps/studio/src/styles.css')) && dirname(dir) !== dir) dir = dirname(dir)
const css = readFileSync(join(dir, 'apps/studio/src/styles.css'), 'utf8')

interface Decl {
  prop: string
  value: string
  important: boolean
}
interface Rule {
  selector: string
  context: string
  decls: Decl[]
}

/** A small CSS reader: rules with their at-rule context and declarations (enough for this file's plain CSS). */
function parse(text: string): Rule[] {
  const src = text.replace(/\/\*[\s\S]*?\*\//g, '')
  const out: Rule[] = []
  const walk = (s: string, context: string) => {
    let i = 0
    while (i < s.length) {
      const open = s.indexOf('{', i)
      if (open < 0) break
      const head = s.slice(i, open).trim()
      let depth = 1
      let j = open + 1
      while (j < s.length && depth > 0) {
        if (s[j] === '{') depth++
        else if (s[j] === '}') depth--
        j++
      }
      const body = s.slice(open + 1, j - 1)
      if (head.startsWith('@')) {
        if (!/^@(-webkit-)?keyframes/.test(head)) walk(body, context + head + '|')
      } else {
        const decls: Decl[] = []
        for (const part of body.split(/;(?![^(]*\))/)) {
          const m = part.match(/^\s*([-\w]+)\s*:\s*([\s\S]*?)\s*$/)
          if (!m) continue
          const [, prop = '', raw = ''] = m
          const important = /!important$/.test(raw)
          decls.push({ prop, value: raw.replace(/\s*!important$/, '').replace(/\s+/g, ' '), important })
        }
        out.push({ selector: head.replace(/\s+/g, ' '), context, decls })
      }
      i = j
    }
  }
  walk(src, '')
  return out
}
const rules = parse(css)
const used = rules.flatMap((r) => r.decls.filter((d) => !d.prop.startsWith('--')).map((d) => ({ ...d, selector: r.selector })))
const rootTokens = new Set(rules.filter((r) => r.selector === ':root').flatMap((r) => r.decls.map((d) => d.prop)))

describe('design tokens', () => {
  it('defines the corner, type and space scales on :root', () => {
    for (const t of ['--r-dialog', '--r-panel', '--r-card', '--r-inner', '--r-small', '--r-pill', '--fs-ui', '--fs-small', '--fs-head', '--sp-2', '--sp-4']) {
      expect(rootTokens.has(t), t).toBe(true)
    }
    expect(rootTokens.has('--radius')).toBe(false) // the old single radius is gone
  })

  it('uses a corner token for every corner (a circle or the icon’s own shape may be a percentage)', () => {
    const bad = used
      .filter((d) => /radius$/.test(d.prop))
      .filter((d) => !d.value.split(/\s+(?![^(]*\))/).every((v) => /^(0|inherit|revert|\d+%|var\(--r-[a-z]+\)|calc\(var\(--r-[a-z]+\) [+-] \d+px\))$/.test(v)))
    expect(bad.map((d) => `${d.selector} { ${d.prop}: ${d.value} }`)).toEqual([])
  })

  it('uses a type token for every font size (captions scale with the picture)', () => {
    const bad = used.filter((d) => d.prop === 'font-size' && !/^(var\(--fs-[a-z]+\)|inherit|[\d.]+cqw|[\d.]+em)$/.test(d.value))
    expect(bad.map((d) => `${d.selector} { ${d.value} }`)).toEqual([])
  })

  it('uses colour tokens: no hex colours, and rgba only as black or white light and shade', () => {
    const bad = used
      .filter((d) => !/mask/.test(d.prop))
      .filter((d) => {
        if (/#[0-9a-f]{3,8}\b/i.test(d.value)) return true
        for (const m of d.value.matchAll(/rgba?\((\d+),\s*(\d+),\s*(\d+)/g)) {
          const [r, g, b] = [m[1], m[2], m[3]].map(Number)
          const grey = (r === 0 && g === 0 && b === 0) || (r === 255 && g === 255 && b === 255)
          if (!grey) return true
        }
        return false
      })
    expect(bad.map((d) => `${d.selector} { ${d.prop}: ${d.value} }`)).toEqual([])
  })

  it('sets each component’s corners once (no later round overrides an earlier rule for the same selector)', () => {
    const seen = new Map<string, number>()
    for (const r of rules) {
      for (const d of r.decls) {
        if (!/radius$/.test(d.prop)) continue
        for (const s of r.selector.split(/,(?![^(]*\))/).map((x) => x.trim())) {
          const k = `${r.context}${s}|${d.prop}`
          seen.set(k, (seen.get(k) ?? 0) + 1)
        }
      }
    }
    expect([...seen].filter(([, n]) => n > 1).map(([k]) => k)).toEqual([])
  })

  it('has no dead declarations: a later rule for exactly the same selector never sets the same property again', () => {
    const dead: string[] = []
    rules.forEach((r, i) => {
      for (const d of r.decls) {
        const later = rules.slice(i + 1).find((r2) => r2.context === r.context && r2.selector === r.selector && r2.decls.some((d2) => d2.prop === d.prop && (d2.important || !d.important)))
        if (later) dead.push(`${r.selector} { ${d.prop} }`)
      }
    })
    expect(dead).toEqual([])
  })
})

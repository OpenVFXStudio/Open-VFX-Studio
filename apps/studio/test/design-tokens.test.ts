import { describe, expect, it } from 'vitest'
import { existsSync, readdirSync, readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'

// DESIGN.md §1-3: one flat look. Every colour, corner and type size is a token on :root; components use the tokens, and
// each component's look is set once (no later "rounds" that override earlier rules for the same selector).

let dir = process.cwd()
while (!existsSync(join(dir, 'apps/studio/src/styles.css')) && dirname(dir) !== dir) dir = dirname(dir)
const src = join(dir, 'apps/studio/src')
const sheets = ['styles.css', ...readdirSync(join(src, 'styles')).map((f) => `styles/${f}`)]
const text = new Map(sheets.map((f) => [f, readFileSync(join(src, f), 'utf8')]))
const css = text.get('styles.css')!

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
const everywhere = sheets.flatMap((file) => parse(text.get(file)!).map((r) => ({ ...r, file })))
const uses = (rs: { selector: string; decls: Decl[]; file?: string }[]) => rs.flatMap((r) => r.decls.filter((d) => !d.prop.startsWith('--')).map((d) => ({ ...d, selector: r.selector, file: r.file ?? 'styles.css' })))
const used = uses(everywhere)
/** The orb keeps its light: it is a picture of the brand, not a part of the look (DESIGN.md §0, §1). */
const looks = used.filter((d) => !d.selector.includes('.agent-orb'))
const rootTokens = new Set(rules.filter((r) => r.selector === ':root').flatMap((r) => r.decls.map((d) => d.prop)))

/** The colours of a theme: dark is :root's, light sets over it. */
const colours = (theme: 'dark' | 'light') => {
  const of = (want: string) => rules.filter((r) => r.selector.split(', ').includes(want)).flatMap((r) => r.decls.filter((d) => d.prop.startsWith('--')).map((d) => [d.prop, d.value] as const))
  return new Map([...of(':root'), ...(theme === 'light' ? of(":root[data-theme='light']") : [])])
}
const luminance = (hex: string) => {
  const [r = 0, g = 0, b = 0] = [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16) / 255).map((v) => (v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4))
  return 0.2126 * r + 0.7152 * g + 0.0722 * b
}
const contrast = (a: string, b: string) => {
  const [hi = 0, lo = 0] = [luminance(a), luminance(b)].sort((x, y) => y - x)
  return (hi + 0.05) / (lo + 0.05)
}

describe('design tokens', () => {
  it('defines the corner, type and space scales on :root', () => {
    for (const t of ['--r-dialog', '--r-card', '--r-small', '--r-tiny', '--fs-ui', '--fs-small', '--fs-head', '--sp-2', '--sp-4']) {
      expect(rootTokens.has(t), t).toBe(true)
    }
  })

  it('uses a corner token for every corner, in every sheet (a circle or the icon’s own shape may be a percentage)', () => {
    const bad = used
      .filter((d) => /radius$/.test(d.prop))
      .filter((d) => !d.value.split(/\s+(?![^(]*\))/).every((v) => /^(0|inherit|\d+%|var\(--r-[a-z]+\)|calc\(var\(--r-[a-z]+\) [+-] \d+px\))$/.test(v)))
    expect(bad.map((d) => `${d.file} ${d.selector} { ${d.prop}: ${d.value} }`)).toEqual([])
  })

  it('keeps corners small: 8 px for what floats, 6 and 4 inside, 2 for bars and caps; only the orb has its own', () => {
    const corners = Object.fromEntries([...colours('dark')].filter(([k]) => k.startsWith('--r-')))
    expect(corners).toEqual({ '--r-dialog': '8px', '--r-card': '6px', '--r-small': '4px', '--r-tiny': '2px', '--r-orb': '18px' })
  })

  it('is flat: nothing see-through, blurred or bent, and none of the old glass values', () => {
    const glass = /backdrop-filter|lg-lens|data-material|--(lg|glass|mat|wall|aurora|panel-glass|panel-rim|float-glass|rec-glass|grain|btn-shadow|pri-shadow|knob)\b/
    const lines = [...text].flatMap(([file, t]) => t.split('\n').map((l, i) => `${file}:${i + 1} ${l.trim()}`))
    expect(lines.filter((l) => glass.test(l))).toEqual([])
  })

  it('names only values that exist (a value set from the code counts)', () => {
    const set = new Set(everywhere.flatMap((r) => r.decls.map((d) => d.prop)).filter((p) => p.startsWith('--')))
    const code = readdirSync(src, { recursive: true, encoding: 'utf8' })
      .filter((f) => /\.tsx?$/.test(f))
      .map((f) => readFileSync(join(src, f), 'utf8'))
      .join('\n')
    const named = new Set([...text.values()].flatMap((t) => [...t.matchAll(/var\((--[\w-]+)/g)].map((m) => m[1]!)))
    expect([...named].filter((n) => !set.has(n) && !code.includes(`'${n}'`))).toEqual([])
  })

  it('shows the cap of a slider and of a switch, on and off, in both themes', () => {
    for (const theme of ['dark', 'light'] as const) {
      const c = colours(theme)
      for (const ground of ['--switch-on', '--switch-off']) expect(contrast(c.get('--cap')!, c.get(ground)!), `${theme} ${ground}`).toBeGreaterThanOrEqual(3)
    }
  })

  it('uses a type token for every font size, in every sheet (captions scale with the picture)', () => {
    const size = /^(var\(--fs-[a-z]+\)|inherit|[\d.]+cqw|[\d.]+em)$/
    // The recorder's clock and the countdowns are read from afar.
    const afar = ['.rec-timer', '.rec-count', '.voice-count']
    const bad = used.filter((d) => !afar.includes(d.selector)).filter((d) => (d.prop === 'font-size' && !size.test(d.value)) || (d.prop === 'font' && d.value !== 'inherit' && !/var\(--fs-[a-z]+\)/.test(d.value)))
    expect(bad.map((d) => `${d.file} ${d.selector} { ${d.value} }`)).toEqual([])
  })

  it('has one soft shadow for what floats; every other shadow is a line without a blur', () => {
    const soft = (value: string) => value.split(/,(?![^(]*\))/).some((s) => !/^(none|inherit|var\(--float-shadow(-tight)?\)|(inset )?-?\d+(px)? -?\d+(px)? 0 .+)$/.test(s.trim()))
    expect(looks.filter((d) => d.prop === 'box-shadow' && soft(d.value)).map((d) => `${d.file} ${d.selector} { ${d.value} }`)).toEqual([])
  })

  it('uses colour tokens, in every sheet: a colour that is not the look (a wheel’s hues, a sample picture) has its own on :root', () => {
    const bad = looks.filter((d) => !/mask/.test(d.prop) && /#[0-9a-f]{3,8}\b|\b(rgb|hsl)a?\(|\b(white|black)\b/i.test(d.value))
    expect(bad.map((d) => `${d.file} ${d.selector} { ${d.prop}: ${d.value} }`)).toEqual([])
  })

  it('sets each component’s corners once (no later round overrides an earlier rule for the same selector)', () => {
    const seen = new Map<string, number>()
    for (const r of everywhere) {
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

  it('has no dead declarations: a later rule of a sheet for exactly the same selector never sets the same property again', () => {
    const dead: string[] = []
    everywhere.forEach((r, i) => {
      for (const d of r.decls) {
        const later = everywhere.slice(i + 1).find((r2) => r2.file === r.file && r2.context === r.context && r2.selector === r.selector && r2.decls.some((d2) => d2.prop === d.prop && (d2.important || !d.important)))
        if (later) dead.push(`${r.file} ${r.selector} { ${d.prop} }`)
      }
    })
    expect(dead).toEqual([])
  })

  it('a step for little room is never beaten: styles.css is read last, so it sets no such thing for the same parts plainly', () => {
    const list = (s: string) => s.split(/,(?![^(]*\))/).map((x) => x.trim())
    const beaten = everywhere
      .filter((r) => r.file !== 'styles.css' && /^@(container|media)/.test(r.context))
      .flatMap((r) => r.decls.filter((d) => !d.important).flatMap((d) => list(r.selector).map((s) => ({ s, d, r }))))
      .filter(({ s, d }) => rules.some((r2) => !r2.context && list(r2.selector).includes(s) && r2.decls.some((d2) => d2.prop === d.prop)))
    expect(beaten.map(({ s, d, r }) => `${r.file} ${r.context} ${s} { ${d.prop}: ${d.value} }`)).toEqual([])
  })

  it('what a toast says can be read while a dialog is open: it lies over dialogs, under menus', () => {
    const layer = (selector: string) => Number(rules.filter((r) => r.selector === selector && !r.context).flatMap((r) => r.decls).find((d) => d.prop === 'z-index')?.value ?? 0)
    const [dialog, backdrop, toast, menu] = ['.dialog', '.dialog-backdrop', '.toast', '.menu'].map(layer) as [number, number, number, number]
    expect(Math.min(dialog, backdrop)).toBeGreaterThan(0)
    expect(toast).toBeGreaterThan(Math.max(dialog, backdrop))
    expect(toast).toBeLessThan(menu)
  })
})

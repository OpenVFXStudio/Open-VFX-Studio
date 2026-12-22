// A button that is only a drawing says what it does: a name for screen readers, and a tooltip (DESIGN.md §0).
import { readdirSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import { expect, it } from 'vitest'

const SRC = join(__dirname, '../src')

/** Each `<button …>` of a file: its opening tag, what is in it, and its line. */
function* buttons(text: string): Generator<{ tag: string; body: string; line: number }> {
  for (let at = text.indexOf('<button'); at >= 0; at = text.indexOf('<button', at + 1)) {
    let end = at
    for (let depth = 0; end < text.length; end++) {
      if (text[end] === '{') depth++
      else if (text[end] === '}') depth--
      else if (text[end] === '>' && depth === 0) break
    }
    yield { tag: text.slice(at, end + 1), body: text.slice(end + 1, text.indexOf('</button>', end)), line: text.slice(0, at).split('\n').length }
  }
}
const drawing = (body: string) => /^(×)?$/.test(body.replace(/<svg[\s\S]*?<\/svg>|<Icon\b[^>]*\/>|\{\/\*[\s\S]*?\*\/\}|\s+/g, ''))

it('every button that is only a drawing has a name and a tooltip', () => {
  const found: string[] = []
  let seen = 0
  for (const file of (readdirSync(SRC, { recursive: true }) as string[]).filter((f) => f.endsWith('.tsx')))
    for (const { tag, body, line } of buttons(readFileSync(join(SRC, file), 'utf8'))) {
      if (!drawing(body)) continue
      seen++
      if (!/\baria-label=/.test(tag) || !/\btitle=/.test(tag)) found.push(`${file}:${line}`)
    }
  expect(seen).toBeGreaterThan(40)
  expect(found).toEqual([])
})

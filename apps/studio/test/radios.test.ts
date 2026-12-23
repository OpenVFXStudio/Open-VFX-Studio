// A radio button itself is out of sight in every panel (styles.css: `input[type='radio']`): what shows and takes the click
// is the label it stands in. One without a label is a choice nobody can see (the nine places of a title were).
import { readdirSync, readFileSync } from 'node:fs'
import { join, relative } from 'node:path'
import { expect, it } from 'vitest'

const SRC = join(__dirname, '../src')
const files = (dir: string): string[] => readdirSync(dir, { withFileTypes: true }).flatMap((e) => (e.isDirectory() ? files(join(dir, e.name)) : e.name.endsWith('.tsx') ? [join(dir, e.name)] : []))

it('every radio button stands in a label', () => {
  let radios = 0
  const bare = files(SRC).flatMap((f) => {
    const text = readFileSync(f, 'utf8')
    return [...text.matchAll(/type="radio"/g)].flatMap((hit) => {
      radios++
      const before = text.slice(0, hit.index)
      const open = before.lastIndexOf('<label')
      return open >= 0 && open > before.lastIndexOf('</label>') ? [] : [`${relative(SRC, f)}:${before.split('\n').length}`]
    })
  })
  expect(bare).toEqual([])
  expect(radios).toBeGreaterThan(10)
})

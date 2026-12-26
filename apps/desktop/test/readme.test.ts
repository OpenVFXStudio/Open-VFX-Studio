// The README in nine languages: each opens with the home screen in its own language, as one still picture, and leads to
// the other eight. A play button is drawn on that picture, and it opens the intro video.
import { existsSync, readdirSync, readFileSync } from 'node:fs'
import path from 'node:path'
import { describe, expect, it } from 'vitest'

const root = path.resolve(__dirname, '../../..')
const LANGS = ['en', 'ko', 'ja', 'zh-Hans', 'zh-Hant', 'es', 'pt-BR', 'fr', 'de']
const file = (l: string) => (l === 'en' ? 'README.md' : `README.${l}.md`)
const read = (l: string) => readFileSync(path.join(root, file(l)), 'utf8')
/** Where the picture of the home screen leads. */
const INTRO = 'https://youtu.be/X31SFJzG0eM'
/** Pictures and links into this repository. */
const local = (t: string) => [...t.matchAll(/(?:src="|href="|\]\()([^"#)][^")#]*)/g)].map((m) => m[1]!).filter((x) => !/^[a-z]+:/.test(x))
const pictures = (t: string) => local(t).filter((x) => x.startsWith('.github/readme/'))

describe('README in every language of OVS', () => {
  it('is there for each, and no other', () => {
    expect(readdirSync(root).filter((f) => /^README.*\.md$/.test(f)).sort()).toEqual(LANGS.map(file).sort())
  })

  for (const l of LANGS) {
    it(`${l}: its own home screen, standing still; the other languages; no dead link`, () => {
      const t = read(l)
      expect(pictures(t).filter((p) => /\/home/.test(p))).toEqual([`.github/readme/home-${l}.webp`])
      expect(readFileSync(path.join(root, `.github/readme/home-${l}.webp`)).includes('ANIM')).toBe(false)
      for (const other of LANGS.filter((x) => x !== l)) expect(t).toContain(`<a href="${file(other)}">`)
      for (const p of local(t)) expect(existsSync(path.join(root, p)), p).toBe(true)
    })

    it(`${l}: the home screen plays the intro video`, () => {
      expect(read(l)).toMatch(new RegExp(`<a href="${INTRO}"><img src="\\.github/readme/home-${l}\\.webp"`))
    })

    if (l !== 'en')
      it(`${l}: shows what the English one shows, in the same order`, () => {
        const bare = (x: string) => pictures(x).map((p) => p.replace(`-${l}.`, '.').replace('-en.', '.'))
        expect(bare(read(l))).toEqual(bare(read('en')))
      })
  }
})

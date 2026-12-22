// The words of effect pages, transition pages and scenes by language: the page's own, ours by the file's name, English.
import { readdirSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import { describe, expect, it } from 'vitest'
import { parseEffectHeader } from '../../../packages/scene/src/effect-header'
import { effectWords, modelSummary, pageSays, textWords } from '../src/cardWords'
import { en } from '../src/i18n/en'
import { ko } from '../src/i18n/ko'
import { cardOf, headerOf } from '../src/words/fields'

const PLAYBOOKS = join(__dirname, '../../../playbooks')
const pages = (dir: string, starts = '') => readdirSync(join(PLAYBOOKS, dir)).filter((f) => f.startsWith(starts) && f.endsWith('.html')).map((f) => ({ id: f.slice(0, -5), text: readFileSync(join(PLAYBOOKS, dir, f), 'utf8') }))

describe('our own pages', () => {
  it('the dictionary has the English of every effect page, word for word', () => {
    const said = Object.fromEntries(
      pages('effects').map(({ id, text }) => {
        const r = parseEffectHeader(text)
        if (!r.ok) throw new Error(`${id}: ${r.error}`)
        const { title, about, settings } = r.header
        expect(r.header.ko ?? r.header.i18n, `${id}: its translations are in the dictionary`).toBeUndefined()
        return [id, { title, about, labels: Object.fromEntries(settings.map((s) => [s.name, s.label])) }]
      }),
    )
    expect(en.own.effects).toEqual(said)
  })

  it('and of every text template', () => {
    const templates = pages('scenes', 'text-')
    expect(Object.keys(en.own.texts).sort()).toEqual(templates.map((t) => t.id).sort())
    for (const { id, text } of templates) {
      const card = headerOf(text)!
      const own: { title: string; fields: Record<string, string>; props: Record<string, string> } = en.own.texts[id as keyof typeof en.own.texts]
      expect(own.title).toBe(card.title)
      expect(card.i18n, id).toEqual({ ko: { labels: {}, options: {} } })
      const shared: Record<string, string> = en.own.fields
      for (const f of card.fields!) expect(own.fields[f.name] ?? shared[f.name], `${id} ${f.name}`).toBe(f.label)
      for (const k of Object.keys(own.fields)) expect(card.fields!.map((f) => f.name), id).toContain(k)
      for (const [k, v] of Object.entries(own.props)) expect(card.props[k], `${id} ${k}`).toBe(v)
    }
  })
})

describe("a model's line", () => {
  const RECIPES = join(__dirname, '../../../recipes')
  const recipes = readdirSync(RECIPES).map((d) => JSON.parse(readFileSync(join(RECIPES, d, 'recipe.json'), 'utf8')) as { id: string; summary: string; summaryKo: string })
  it("is in the dictionary for OVS's own; the Korean also in the recipe, where the core's search reads it", () => {
    expect(en.own.models).toEqual(Object.fromEntries(recipes.map((r) => [r.id, r.summary])))
    expect(ko.own.models).toEqual(Object.fromEntries(recipes.map((r) => [r.id, r.summaryKo])))
  })
  it('comes from the recipe, ours, or is the English', () => {
    const { id, summary } = recipes[0]!
    expect(modelSummary({ id, summary }, 'ko')).toBe(ko.own.models[id as keyof typeof ko.own.models])
    expect(modelSummary({ id, summary, summaryKo: '다른 말' }, 'ko')).toBe('다른 말')
    expect(modelSummary({ id, summary, summaryKo: '다른 말' }, 'en')).toBe(summary)
    expect(modelSummary({ id, summary: 'Another model of that name.' }, 'ko')).toBe('Another model of that name.')
  })
})

describe('an effect in the language shown', () => {
  const glitch = { name: 'glitch', title: 'Glitch', about: en.own.effects.glitch.about, settings: [{ name: 'strength', label: 'Strength' }, { name: 'mine', label: 'My own' }, { name: 'bare' }] }
  it('ours comes from the dictionary, a copy in a project too', () => {
    for (const name of ['glitch', 'glitch-2']) {
      const w = effectWords({ ...glitch, name }, 'ko')
      expect([w.title, w.about, w.label('strength')]).toEqual(['글리치', ko.own.effects.glitch.about, '세기'])
      // What somebody added to it is as they wrote it.
      expect([w.label('mine'), w.label('bare')]).toEqual(['My own', 'bare'])
    }
    expect(effectWords(glitch, 'en').title).toBe('Glitch')
  })
  it("a page that says something else is not ours, whatever it is called", () => {
    const w = effectWords({ ...glitch, title: 'Signal lost', settings: [{ name: 'strength', label: 'How much' }] }, 'ko')
    expect([w.title, w.label('strength')]).toEqual(['Signal lost', 'How much'])
    expect(effectWords({ name: 'constructor', title: 'C' }, 'ko').title).toBe('C')
  })
  it("a page's own words win: `ko`, the older way, or any language in `i18n`", () => {
    const own = { ...glitch, ko: { title: '깨짐', about: '', labels: { mine: '내 것' } } }
    const w = effectWords(own, 'ko')
    expect([w.title, w.about, w.label('mine'), w.label('strength')]).toEqual(['깨짐', ko.own.effects.glitch.about, '내 것', '세기'])
    expect(effectWords({ title: 'Ink', i18n: { ko: { title: '잉크' } } }, 'ko').title).toBe('잉크')
    expect(effectWords({ title: 'Ink', i18n: { ja: { title: 'インク' } } }, 'ko').title).toBe('Ink')
  })
  it('reads the tags of a page as the ones of the system', () => {
    const i18n = { 'zh-TW': { title: '墨' }, pt: { title: 'Tinta' }, zh: { title: '墨水' } }
    expect(['zh-Hant', 'zh-Hans', 'pt-BR', 'fr'].map((l) => pageSays({ i18n }, l).title)).toEqual(['墨', '墨水', 'Tinta', undefined])
  })
})

describe('a scene in the language shown', () => {
  const plain = headerOf(pages('scenes', 'text-plain')[0]!.text)!
  it('ours comes from the dictionary: its name, its fields and the words it starts with', () => {
    const w = textWords(plain, 'scenes/text-plain-2.html', 'ko')
    expect([w.title, w.label({ name: 'text', label: 'Text' }), w.label({ name: 'size', label: 'Size' })]).toEqual(['텍스트', '텍스트', '크기'])
    expect(w.props()).toEqual({ ...plain.props, text: '내용을 입력하세요' })
    expect(textWords(plain, 'text-plain.html', 'en').props()).toEqual(plain.props)
    // Words an agent put in the file stay.
    expect(textWords({ ...plain, props: { ...plain.props, text: 'Buy now' } }, 'text-plain.html', 'ko').props().text).toBe('Buy now')
  })
  it('a field of another scene that is only named like ours stays as written', () => {
    expect(textWords({ title: 'Mine', props: {} }, 'scenes/mine.html', 'ko').label({ name: 'size', label: 'Size' })).toBe('Size')
  })
  it('older files read as before: `ko` in the card, in a field and in a choice; and any language in `i18n`', () => {
    const card = cardOf({
      title: 'Old',
      props: { a: 'x' },
      fields: [{ name: 'a', label: 'Side', ko: '쪽', kind: 'choice', options: [{ value: 'x', label: 'Left', ko: '왼쪽' }, { value: 'y', label: 'Right' }] }],
      ko: { title: '예전', props: { a: 'y' } },
      i18n: { de: { title: 'Alt', labels: { a: 'Seite' }, options: { a: { x: 'Links' } } }, junk: 3 },
    })!
    const f = card.fields![0]!
    const w = textWords(card, 'scenes/old.html', 'ko')
    expect([w.title, w.label(f), w.option(f, { value: 'x', label: 'Left' }), w.option(f, { value: 'y', label: 'Right' }), w.props().a]).toEqual(['예전', '쪽', '왼쪽', 'Right', 'y'])
    expect(pageSays(card, 'de')).toEqual({ title: 'Alt', labels: { a: 'Seite' }, options: { a: { x: 'Links' } } })
  })
})

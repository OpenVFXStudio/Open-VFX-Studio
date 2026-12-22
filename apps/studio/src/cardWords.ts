// What a page's card says, in the language shown. Three places, the first that has it: the page itself (`i18n`, by
// language; `ko` is the older way to write its Korean), for OVS's own pages the dictionary (i18n/own.ts, by the file's
// name), and the page's English. A copy of one of our pages in a project counts as ours as long as its English is still ours:
// what somebody changed in it is shown as they wrote it.
import type { Lang } from './i18n'
import { MESSAGES } from './i18n/prefs'
import { langOfTag } from './i18n/tags'

/** The words a page has for one language. `options`: of its choices, by field. `props`: the words a scene starts with. */
export type Said = { title?: string; about?: string; labels?: Record<string, string>; options?: Record<string, Record<string, string>>; props?: Record<string, unknown> }
export type SaidBy = { ko?: Said; i18n?: Record<string, Said> }

/** What the page itself says in `lang`; its tags are read as the system's are ("zh-TW", "pt"). */
export function pageSays(card: SaidBy, lang: string): Said {
  const by: Record<string, Said> = { ...(card.ko ? { ko: card.ko } : {}), ...card.i18n }
  const tag = Object.hasOwn(by, lang) ? lang : Object.keys(by).find((k) => langOfTag(k) === lang)
  return (tag !== undefined && by[tag]) || {}
}

/** `effects/glitch-2.html` → `glitch`: the name of the page that a copy was made of. */
const idOf = (file: string): string => file.replace(/^.*\//, '').replace(/\.\w+$/, '').replace(/-\d+$/, '')
const at = <T>(table: Record<string, T>, id: string): T | undefined => (Object.hasOwn(table, id) ? table[id] : undefined)
/** The translation of `said`, when it is what ours says in English. */
const same = (said: unknown, english: string | undefined, theirs: string | undefined): string | undefined => (said !== undefined && said === english ? theirs : undefined)

type Effect = SaidBy & { name?: string; title: string; about?: string; settings?: readonly { name: string; label?: string }[] }
export type EffectWords = { title: string; about: string; label(name: string): string }

/** An effect's or a transition page's title, line and settings. */
export function effectWords(card: Effect, lang: Lang): EffectWords {
  const id = idOf(card.name ?? '')
  const en = at<Own>(MESSAGES.en.own.effects, id)
  const ours = at<Own>(MESSAGES[lang].own.effects, id)
  const page = pageSays(card, lang)
  return {
    title: page.title || same(card.title, en?.title, ours?.title) || card.title,
    about: page.about || same(card.about, en?.about, ours?.about) || card.about || '',
    label: (name) => {
      const label = card.settings?.find((s) => s.name === name)?.label
      return at(page.labels ?? {}, name) || same(label, en?.labels[name], ours?.labels[name]) || label || name
    },
  }
}
type Own = { title: string; about: string; labels: Record<string, string> }

/** The line under a model: a recipe's own Korean, ours by the recipe's id, English. */
export function modelSummary(c: { id: string; summary: string; summaryKo?: string }, lang: Lang): string {
  const [en, ours] = [MESSAGES.en.own.models, MESSAGES[lang].own.models].map((t) => at<string>(t, c.id))
  return pageSays({ ko: { about: c.summaryKo } }, lang).about || same(c.summary, en, ours) || c.summary
}

type Text = SaidBy & { title: string; props: Record<string, unknown> }
type OwnText = { title: string; fields: Record<string, string>; props: Record<string, string> }
type Field = { name: string; label: string }
export type TextWords = {
  title: string
  label(f: Field): string
  option(f: Field, o: { value: string; label: string }): string
  /** What a new one starts with: its props, their words in the language. */
  props(): Record<string, unknown>
}

/** A scene's title, fields and first words; `file` is its path or name. */
export function textWords(card: Text, file: string, lang: Lang): TextWords {
  const [en, ours] = [MESSAGES.en.own, MESSAGES[lang].own]
  const id = idOf(file)
  const [from, to] = [at<OwnText>(en.texts, id), at<OwnText>(ours.texts, id)]
  const shared = (own: typeof en, t: OwnText | undefined, name: string) => at(t?.fields ?? {}, name) ?? (t && at<string>(own.fields, name))
  const page = pageSays(card, lang)
  return {
    title: page.title || same(card.title, from?.title, to?.title) || card.title,
    label: (f) => at(page.labels ?? {}, f.name) || same(f.label, shared(en, from, f.name), shared(ours, to, f.name)) || f.label,
    option: (f, o) => at(at(page.options ?? {}, f.name) ?? {}, o.value) || o.label,
    props: () => ({
      ...card.props,
      ...Object.fromEntries(Object.entries(to?.props ?? {}).filter(([k]) => Object.hasOwn(card.props, k) && card.props[k] === from?.props[k])),
      ...page.props,
    }),
  }
}

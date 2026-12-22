// The languages OVS can speak once a dictionary is there: their own names, and the system language tags that lead to
// them. The shell reads this file too (apps/desktop/src/language.ts), so both choose alike. No imports here.
// One that has no dictionary yet is offered nowhere (LANGUAGES, prefs.ts).
export const KNOWN = [
  { id: 'en', name: 'English' },
  { id: 'ko', name: '한국어' },
  { id: 'ja', name: '日本語' },
  { id: 'zh-Hans', name: '简体中文' },
  { id: 'zh-Hant', name: '繁體中文' },
  { id: 'es', name: 'Español' },
  { id: 'pt-BR', name: 'Português (Brasil)' },
  { id: 'fr', name: 'Français' },
  { id: 'de', name: 'Deutsch' },
] as const
export type KnownLang = (typeof KNOWN)[number]['id']

const TRADITIONAL = ['tw', 'hk', 'mo']

/** The language a tag means ("de-AT" → de, "zh-TW" → zh-Hant, "pt" → pt-BR), or null for one OVS does not know. */
export function langOfTag(tag: string): KnownLang | null {
  const [base, ...rest] = tag.toLowerCase().split(/[-_]/)
  if (base === 'zh') return !rest.includes('hans') && (rest.includes('hant') || rest.some((r) => TRADITIONAL.includes(r))) ? 'zh-Hant' : 'zh-Hans'
  return KNOWN.find((l) => l.id.split('-')[0] === base)?.id ?? null
}

/** The first of the system's languages, most wanted first, that is one of `have`; else English. */
export function firstOf<T extends string>(tags: readonly string[], have: readonly T[]): T | 'en' {
  for (const tag of tags) {
    const id = langOfTag(tag) as T | null
    if (id && have.includes(id)) return id
  }
  return 'en'
}

// Transition pages: transitions an agent wrote. One is an effect page (effectCatalog.ts) whose header has a number
// setting `progress` and a choice `side` (`from`, `to`): OVS sets those two on every frame, the rest are the user's. The
// clip before the cut and the one after it each go through it while the transition plays.
import { isCutKind } from '@ovs/project/cuts'
import { api } from '../api'
import { effectWords } from '../cardWords'
import { refreshEffectCatalog, useEffectCatalog, type EffectCard, type EffectCatalog } from '../effectCatalog'
import { t } from '../i18n'
import { HUMAN, useStudio } from '../store'

type Spec = EffectCard['settings'][number]
const OWN = ['progress', 'side']

/** What a kind is called: OVS's own by the dictionary, a page by its file. */
export const cutName = (kind: string): string => (isCutKind(kind) ? t().cuts.kinds[kind] : (kind.split('/').filter((p) => p && !/^index\.\w+$/.test(p)).at(-1) ?? kind).replace(/\.\w+$/, ''))

/** Whether an effect page is a transition. */
export function isCutCard(c: Pick<EffectCard, 'settings'>): boolean {
  const has = (name: string, ok: (s: Spec) => boolean) => c.settings.some((s) => s.name === name && ok(s))
  return has('progress', (s) => s.kind === 'number') && has('side', (s) => s.kind === 'choice' && s.options.includes('from') && s.options.includes('to'))
}

/** The settings of a transition page that are the user's. */
export const cutCardSettings = (c: Pick<EffectCard, 'settings'>): Spec[] => c.settings.filter((s) => !OWN.includes(s.name))

/** The transition pages there are to choose from: the project's own, then the kept ones it has no copy of. */
export function cutCards(c: EffectCatalog | null): EffectCard[] {
  const good = (x: EffectCard) => !x.error && isCutCard(x)
  const own = (c?.project ?? []).filter(good)
  return [...own, ...[...(c?.kept ?? []), ...(c?.builtin ?? [])].filter((x) => good(x) && !own.some((o) => o.copyOf === x.use))]
}

/** The transition pages to choose from, the one a cut names, and what a kind is called: by its page's title. */
export function useCutPages(): { pages: EffectCard[]; page(kind: string): EffectCard | undefined; title(kind: string): string } {
  const { catalog, cards } = useEffectCatalog()
  const lang = useStudio((s) => s.lang)
  const pages = cutCards(catalog)
  const page = (kind: string) => cards?.get(kind) ?? pages.find((p) => p.use === kind)
  return {
    pages,
    page,
    title: (kind) => {
      const c = page(kind)
      return c && !c.error ? effectWords(c, lang).title : cutName(kind)
    },
  }
}

/** Whether a kind is a page that is not the project's own yet (`kept:…`, `builtin:…`). */
export const isElsewhere = (kind: string): boolean => /^(kept|builtin):/.test(kind)

/** Copies a kept page into the project and answers its path there. */
export async function bringCutPage(use: string): Promise<string> {
  const { path } = await api.post<{ path: string }>('/api/effects/use', { use, actor: HUMAN })
  // Its settings are read before it is chosen.
  await refreshEffectCatalog()
  return path
}

// What a licence limits, in small badges: Non-commercial or Check licence, and Credit required. One that allows
// commercial use and asks nothing says nothing: it is most of them (DESIGN.md §0, "Few words"). Shared by the render check, the model store and add-on lists (plan 2c,
// Decision 1).
import { useT, type Messages } from '../i18n'

/** Licence ids (SPDX and Hugging Face's) by their proper names; names are not translated (DESIGN.md §6). */
const NAMES: Record<string, string> = {
  'apache-2.0': 'Apache 2.0',
  mit: 'MIT',
  'bsd-2-clause': 'BSD 2-Clause',
  'bsd-3-clause': 'BSD 3-Clause',
  'cc0-1.0': 'CC0 1.0',
  'cc-by-4.0': 'CC BY 4.0',
  'cc-by-sa-4.0': 'CC BY-SA 4.0',
  'cc-by-nc-4.0': 'CC BY-NC 4.0',
  'cc-by-nc-sa-4.0': 'CC BY-NC-SA 4.0',
  'cc-by-nc-nd-4.0': 'CC BY-NC-ND 4.0',
  openrail: 'OpenRAIL',
  'openrail++': 'OpenRAIL++',
  'creativeml-openrail-m': 'CreativeML OpenRAIL-M',
  'flux-1-dev-non-commercial-license': 'FLUX.1 [dev] Non-Commercial License',
  'lgpl-2.1-or-later': 'LGPL 2.1 or later',
  'gpl-3.0': 'GPL 3.0',
  'agpl-3.0': 'AGPL 3.0',
  llama2: 'Llama 2 Community License',
  llama3: 'Llama 3 Community License',
}

/** A licence's name for people: its proper name when known, "Licence not stated" when the core does not know it,
 *  "Other licence" for Hugging Face's "other"; anything else as written. */
export function licenceName(id: string | null | undefined, m: Messages): string {
  const k = (id ?? '').trim().toLowerCase()
  if (!k || k === 'unknown') return m.licence.notStated
  if (k === 'other') return m.licence.other
  return NAMES[k] ?? id!.trim()
}

export type LicenceUse = 'commercial' | 'check' | 'nonCommercial'
export type Label = { use: LicenceUse; credit: boolean }

export function LicenceBadge({ label }: { label: Label }) {
  const m = useT().licence
  if (label.use === 'commercial' && !label.credit) return null
  return (
    <span className="licence-badges">
      {label.use !== 'commercial' && <span className={`licence-badge use-${label.use}`}>{m[label.use]}</span>}
      {label.credit && <span className="licence-badge credit">{m.credit}</span>}
    </span>
  )
}

/** The label of a model card: the core's, else read from the licence id and its commercial flag (`null`: not clear).
 *  Credit is asked by every Creative Commons "by" licence (Decision 1). */
export function labelOf(licence: string | null | undefined, commercial: boolean | null | undefined, label?: Label | null): Label {
  if (label) return label
  const use: LicenceUse = commercial === true ? 'commercial' : commercial === false ? 'nonCommercial' : 'check'
  return { use, credit: /^cc-by/i.test(licence ?? '') }
}

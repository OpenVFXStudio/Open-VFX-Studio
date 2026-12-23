// The number a person decides an install by: all that will be fetched on this PC, the model's files and the Python packages
// that are not here yet (the core works it out: crates/ovs-core/src/models/download.rs), as one short number.
import { formats } from './i18n/format'
import { MESSAGES } from './i18n/prefs'
import { useStudio } from './store'

// Not through './i18n': errors.ts, which the store itself loads, comes here, and that module needs the store when it is read.
export type Download = {
  gb: number
  /** Of it, the Python packages. */
  packagesGb: number
  /** Packages come along whose size nobody knows: they are not in `gb`. */
  more?: boolean
}

/** "3.5 GB", "33 GB", "10 MB". */
export const sizeText = (gb: number): string => formats().size(gb)

/** `gb` with a word about packages of unknown size. */
export const fetchText = (gb: number, more?: boolean): string => (more ? MESSAGES[useStudio.getState().lang].modelStore.withPackages(sizeText(gb)) : sizeText(gb))

/** What installing `m` fetches; the size of its files from a core that does not say more. */
export const downloadText = (m: { download?: Download | null; sizeGb?: number; diskGb?: number }): string =>
  m.download ? fetchText(m.download.gb, m.download.more) : sizeText(m.sizeGb ?? m.diskGb ?? 0)

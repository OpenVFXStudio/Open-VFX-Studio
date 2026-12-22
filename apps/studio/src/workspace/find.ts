// Finding media in the library: by words and by kind.
import type { Asset } from '@ovs/project'
import { create } from 'zustand'
import { assetName, promptOf } from '../media'

export const MEDIA_KINDS = ['all', 'video', 'audio', 'image', 'made'] as const
export type MediaKind = (typeof MEDIA_KINDS)[number]

/** What is looked for: this window's, so it is still there after another section was open. */
export const useMediaFind = create<{ text: string; kind: MediaKind }>(() => ({ text: '', kind: 'all' }))
export const showAllMedia = (): void => useMediaFind.setState({ text: '', kind: 'all' })

/** A model made it: it carries the recipe it was made with. */
const isMade = (a: Asset): boolean => (a.meta as { recipe?: unknown }).recipe !== undefined

// A file name may store a letter in pieces (NFD, as macOS writes Korean): both sides are put together first.
const plain = (s: string): string => s.normalize('NFC').toLowerCase()

/** The assets with every one of the words in their name or the words they were made with, of that kind. */
export function findMedia(assets: readonly Asset[], text: string, kind: MediaKind): Asset[] {
  const words = plain(text).split(/\s+/).filter(Boolean)
  return assets.filter((a) => {
    if (kind === 'made' ? !isMade(a) : kind !== 'all' && a.kind !== kind) return false
    if (words.length === 0) return true
    const all = plain(`${assetName(a)} ${promptOf(a) ?? ''}`)
    return words.every((w) => all.includes(w))
  })
}

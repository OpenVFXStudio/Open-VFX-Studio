// What is being typed or dragged and not kept yet: the picture shows it, the project gets it in one edit at the end.
import { create } from 'zustand'

export interface Draft {
  item: string
  /** A scene's props, over its own. */
  props?: Record<string, unknown>
  /** A caption's words. */
  text?: string
}

export const useDraft = create<{ on: Draft | null }>(() => ({ on: null }))
export const setDraft = (on: Draft | null): void => useDraft.setState({ on })

/** A preview layer with what is being typed into its item. */
export function withDraft<L extends { type: string; itemId: string }>(layer: L, d: Draft | null): L {
  if (!d || d.item !== layer.itemId) return layer
  if (layer.type === 'scene' && d.props) return { ...layer, props: { ...(layer as { props?: Record<string, unknown> }).props, ...d.props } }
  if (layer.type === 'caption' && d.text !== undefined) return { ...layer, text: d.text }
  return layer
}

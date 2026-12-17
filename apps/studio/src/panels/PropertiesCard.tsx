// The Properties section (DESIGN.md §4): its own glass card at the bottom of the right column, under the side panel's
// tabs, beside the timeline. It is always there while a project is open, so selecting or deselecting never moves
// anything: only what is in it changes. Its header names the item shown and says when the playhead is not on it; a
// click on the header folds the card to that header and opens it again. The gap above it resizes it (SideColumn).
import { useEffect, useId, useState } from 'react'
import { itemEnd } from '@ovs/project'
import { itemKeyFrame } from '@ovs/project/resolve'
import { useT } from '../i18n'
import { assetName } from '../media'
import { useStudio } from '../store'
import { PropertiesPanel } from './PropertiesPanel'

/** How long the card takes to fold (--dur-base); its rows go once it has. */
const FOLD_MS = 200

/** The card's id, for the gap that resizes it. */
export const PROPERTIES_ID = 'properties-section'

/** The name of the item the section shows and whether the playhead is on it (null: nothing it can show). */
function useShown(): { name: string; on: boolean } | null {
  // Plain values out of the store, so playback re-renders the header only when the playhead crosses the item's ends.
  const name = useStudio((s) => {
    const item = shownItem(s)
    if (!item) return null
    const asset = item.type === 'clip' ? s.project?.assets[item.asset] : undefined
    return item.type === 'scene' ? item.src : asset ? assetName(asset) : item.asset
  })
  const on = useStudio((s) => {
    const item = shownItem(s)
    if (!item) return false
    const f = itemKeyFrame(item, s.playhead - item.start)
    // Between the key times of both ends, whichever is lower: a reversed clip's run backwards.
    const a = itemKeyFrame(item, 0)
    const b = itemKeyFrame(item, itemEnd(item) - item.start - 1)
    return f >= Math.min(a, b) && f <= Math.max(a, b)
  })
  return name === null ? null : { name, on }
}
type State = ReturnType<typeof useStudio.getState>
const shownItem = (s: State) => {
  const seq = s.currentSequence ? s.sequences.get(s.currentSequence) : undefined
  const id = s.selection[0]
  const item = id ? seq?.tracks.flatMap((t) => t.items).find((i) => i.id === id) : undefined
  return item && (item.type === 'clip' || item.type === 'scene') ? item : null
}

export function PropertiesCard({ open, onToggle }: { open: boolean; onToggle(): void }) {
  const m = useT()
  const bodyId = useId()
  const shown = useShown()
  // The rows stay while the card folds (they shrink away with it), then go: a folded card draws nothing on playback.
  const [rows, setRows] = useState(open)
  useEffect(() => {
    if (open) {
      setRows(true)
      return
    }
    const t = setTimeout(() => setRows(false), FOLD_MS)
    return () => clearTimeout(t)
  }, [open])
  return (
    <section data-testid="properties-panel" id={PROPERTIES_ID} className={open ? 'panel props' : 'panel props shut'} aria-label={m.properties.title}>
      <header className="props-head">
        <button type="button" className="props-toggle" aria-expanded={open} aria-controls={bodyId} onClick={onToggle}>
          <svg className="props-chevron" viewBox="0 0 12 12" aria-hidden="true">
            <path d="M3 4.5l3 3 3-3" />
          </svg>
          <span className="props-title">{m.properties.title}</span>
          {shown && <span className="props-what">{shown.name}</span>}
        </button>
        {shown && !shown.on && (
          <span className="props-off" title={m.properties.offItemWhy}>
            {m.properties.offItem}
          </span>
        )}
      </header>
      <div id={bodyId} className="props-body scroll-area">
        {rows && <PropertiesPanel />}
      </div>
    </section>
  )
}

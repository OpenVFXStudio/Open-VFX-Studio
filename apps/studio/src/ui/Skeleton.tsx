// Skeletons, not "Loading…" (DESIGN.md §9): while a list, card, picture or panel waits for the core it shows its own
// shape in faint glass with a slow light sweeping across. The shapes come only after 150 ms, so fast loads never
// flash; the region says it is busy (aria-busy) and a hidden status beside it says what it waits for. Reduced motion:
// still bars.
import { useEffect, useState } from 'react'

/** rows: list rows; tile: pictures or cards (sized by the class it is given); lines: text lines. */
export type SkeletonKind = 'rows' | 'tile' | 'lines'

/** How long a load may take before its skeleton shows. */
export const SKELETON_DELAY = 150
/** At most this many shapes, whatever was there before. */
const MAX = 8

/** True once `ms` have passed since the first render. */
function useLate(ms: number): boolean {
  const [late, setLate] = useState(false)
  useEffect(() => {
    const t = setTimeout(() => setLate(true), ms)
    return () => clearTimeout(t)
  }, [ms])
  return late
}

export function Skeleton({
  kind = 'rows',
  count = 3,
  label,
  className,
}: {
  kind?: SkeletonKind
  /** The last known count (three when unknown); at most eight are drawn. */
  count?: number
  /** What it waits for, for screen readers only (the words the old "…" line said). One status per region: a
   *  second skeleton in the same region leaves it out. */
  label?: string
  /** The class of the list it stands in for, so the shapes lay out (and size) like the real items. */
  className?: string
}) {
  const late = useLate(SKELETON_DELAY)
  const n = Math.max(1, Math.min(MAX, Math.round(count)))
  // The status sits beside the busy region, not in it (what changes under aria-busy may not be read), and gets its
  // words just after it is on the page: a live region that arrives already filled is often not announced.
  const [said, setSaid] = useState('')
  useEffect(() => setSaid(label ?? ''), [label])
  return (
    <>
      {label ? (
        <span className="sr-only" role="status">
          {said}
        </span>
      ) : null}
      <div className={`skeleton skeleton-${kind}${className ? ` ${className}` : ''}`} aria-busy="true">
        {late && Array.from({ length: n }, (_, i) => <span key={i} className="skel" aria-hidden="true" />)}
      </div>
    </>
  )
}

/** A thin glass line with the light sweeping along it: work in progress where there is no progress to show (a sign-in
 *  in the browser, a recording being saved, the core restarting). */
export function Sweep({ className }: { className?: string }) {
  return <span className={`sweep-line${className ? ` ${className}` : ''}`} aria-hidden="true" />
}

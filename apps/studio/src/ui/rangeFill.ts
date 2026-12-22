// Sliders are filled up to their value, one with a middle (zero between its ends) from there (DESIGN.md §1). CSS cannot
// read a range input's position, so each one carries where its fill begins and ends as --from and --fill: set when it
// appears, and again whenever it moves.

/** The value as a percentage of [min, max]; 0 when the range is empty. */
export function fillPercent(min: number, max: number, value: number): number {
  if (!(max > min)) return 0
  return Math.min(100, Math.max(0, ((value - min) / (max - min)) * 100))
}

const isRange = (el: unknown): el is HTMLInputElement => el instanceof HTMLInputElement && el.type === 'range'

function mark(el: HTMLInputElement): void {
  const min = el.min === '' ? 0 : Number(el.min)
  const max = el.max === '' ? 100 : Number(el.max)
  const at = (v: number) => Math.round(fillPercent(min, max, v) * 100) / 100
  const [value, zero] = [at(Number(el.value)), min < 0 && max > 0 ? at(0) : 0]
  el.style.setProperty('--from', `${Math.min(zero, value)}%`)
  el.style.setProperty('--fill', `${Math.max(zero, value)}%`)
}

function markAll(node: ParentNode | Node): void {
  if (isRange(node)) mark(node)
  if ('querySelectorAll' in node) node.querySelectorAll<HTMLInputElement>('input[type=range]').forEach(mark)
}

/** Keeps every range input under `root` marked; returns a function that stops watching. */
export function watchRanges(root: HTMLElement): () => void {
  markAll(root)
  const onMove = (e: Event) => {
    if (isRange(e.target)) mark(e.target)
  }
  root.addEventListener('input', onMove)
  root.addEventListener('change', onMove)
  const seen = new MutationObserver((records) => {
    for (const r of records) {
      r.addedNodes.forEach((nd) => markAll(nd))
      if (r.type === 'attributes' && isRange(r.target)) mark(r.target)
    }
  })
  seen.observe(root, { childList: true, subtree: true, attributes: true, attributeFilter: ['value', 'min', 'max'] })
  return () => {
    root.removeEventListener('input', onMove)
    root.removeEventListener('change', onMove)
    seen.disconnect()
  }
}

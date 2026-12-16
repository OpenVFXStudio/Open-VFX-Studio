// A notice (DESIGN.md §5): one of the cards stacked at the top right (Layout.tsx, .notices), all of one width. One
// line: the words (cut with … when they do not fit), then the answers. What does not fit on the line, and any detail
// (rows to pick up, files, code), opens with the chevron (Show more) and closes again (Show less).
import { useLayoutEffect, useRef, useState, type ReactNode } from 'react'
import { useT } from '../i18n'

export function NoticeCard({
  label,
  tone,
  text,
  actions,
  children,
  className,
  defaultOpen = false,
}: {
  /** The region's name, for screen readers. */
  label: string
  /** `error` (a crash: the red edge) or `ask` (a question: the amber edge). */
  tone: 'error' | 'ask'
  /** The one line. */
  text: ReactNode
  /** Its answers, beside the line. */
  actions: ReactNode
  /** What Show more opens under the line. */
  children?: ReactNode
  className?: string
  /** Start open (work to pick up shows at once). */
  defaultOpen?: boolean
}) {
  const m = useT()
  const [open, setOpen] = useState(defaultOpen)
  const line = useRef<HTMLParagraphElement>(null)
  // Whether the line was cut (only knowable once laid out, and only while closed).
  const [cut, setCut] = useState(false)
  useLayoutEffect(() => {
    const el = line.current
    if (el && !open) setCut(el.scrollWidth > el.clientWidth + 1)
  })
  const more = cut || children != null
  const cls = ['recovery', 'notice', tone === 'ask' ? 'ask' : '', open ? 'open' : '', className ?? ''].filter(Boolean).join(' ')
  return (
    <section role="region" aria-label={label} className={cls}>
      <div className="recovery-head">
        <p ref={line} className="notice-text">
          {text}
        </p>
        {more && (
          <button
            type="button"
            className="notice-more"
            aria-expanded={open}
            aria-label={open ? m.notices.less : m.notices.more}
            title={open ? m.notices.less : m.notices.more}
            onClick={() => setOpen((o) => !o)}
          >
            <svg viewBox="0 0 16 16" aria-hidden="true">
              <path d="M4 6l4 4 4-4" />
            </svg>
          </button>
        )}
        {actions}
      </div>
      {open && children != null && <div className="notice-detail">{children}</div>}
    </section>
  )
}

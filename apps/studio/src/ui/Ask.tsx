// A question over a dialog that is open (DESIGN.md §5): a dialog like the others, with its own backdrop, so a press beside
// it is no and Escape closes only it. For a question that is words alone there is askConfirm().
import { useRef, type ReactNode } from 'react'
import { createPortal } from 'react-dom'
import { Backdrop } from './Backdrop'
import { Leave, useFocusBack } from './Leave'

/** Where a question over another dialog stands: on the page itself, so the dialog under it does not hold it in. */
export const Over = ({ children }: { children: ReactNode }) => createPortal(<Leave>{children}</Leave>, document.body)

/** The focus starts on its first field, else its first button (Cancel). */
export function Ask({ title, role = 'alertdialog', className = '', onClose, children }: { title: string; role?: 'dialog' | 'alertdialog'; className?: string; onClose: () => void; children: ReactNode }) {
  const box = useRef<HTMLDivElement>(null)
  useFocusBack(box, () => box.current?.querySelector<HTMLElement>('input, select, button'))
  return (
    <Backdrop onClose={onClose}>
      <div
        ref={box}
        role={role}
        aria-modal="true"
        aria-label={title}
        className={`dialog confirm ${className}`}
        onKeyDown={(e) => {
          if (e.key !== 'Escape') return
          e.stopPropagation()
          onClose()
        }}
      >
        <h2>{title}</h2>
        {children}
      </div>
    </Backdrop>
  )
}

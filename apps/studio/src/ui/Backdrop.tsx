// What is behind every dialog: a press on it closes the dialog. Words marked in a field with the mouse let go out here
// are a click on it too, as far as the browser goes: only a press that also began on it counts.
import { useRef, type ReactNode } from 'react'

export function Backdrop({ onClose, children }: { onClose(): void; children: ReactNode }) {
  const began = useRef(false)
  return (
    <div
      className="dialog-backdrop"
      onPointerDown={(e) => {
        began.current = e.target === e.currentTarget
      }}
      onClick={(e) => {
        if (e.target === e.currentTarget && began.current) onClose()
        began.current = false
      }}
    >
      {children}
    </div>
  )
}

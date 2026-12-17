// An empty panel: a glowing brand icon, what to do next, and the action that does it (DESIGN.md §1).
import type { ReactNode } from 'react'

export type EmptyIcon = 'sparkle' | 'wand' | 'comment' | 'jobs' | 'history' | 'media' | 'folder' | 'update' | 'sliders'

/** Line icons drawn here (24 px grid, round caps), so no icon library is needed. */
const PATHS: Record<EmptyIcon, string> = {
  sparkle: 'M12 3l1.8 4.9L19 9.7l-4.9 1.8L12 16.5l-1.8-5L5 9.7l5.2-1.8zM18.5 15l.8 2.2 2.2.8-2.2.8-.8 2.2-.8-2.2-2.2-.8 2.2-.8z',
  wand: 'M4 20L15 9M13 7l4 4M17 3v3M15.5 4.5h3M20 8v2M19 9h2M8 3v2M7 4h2',
  comment: 'M5 5h14a1 1 0 0 1 1 1v9a1 1 0 0 1-1 1h-8l-4 3.5V16H5a1 1 0 0 1-1-1V6a1 1 0 0 1 1-1zM8 9.5h8M8 12.5h5',
  jobs: 'M4 7h16M4 12h10M4 17h13M18 12l2 2-2 2',
  history: 'M4 12a8 8 0 1 0 2.4-5.7M4 4v4h4M12 8v4.5l3 1.8',
  media: 'M4 6h16v12H4zM4 9h16M4 15h16M8 6v3M12 6v3M16 6v3M8 15v3M12 15v3M16 15v3',
  update: 'M19.5 12a7.5 7.5 0 0 1-13.3 4.8M4.5 12a7.5 7.5 0 0 1 13.3-4.8M18 3.5v3.8h-3.8M6 20.5v-3.8h3.8',
  sliders: 'M4 7h9M17 7h3M15 4.5v5M4 17h3M11 17h9M9 14.5v5',
  folder: 'M3.5 7a1.5 1.5 0 0 1 1.5-1.5h4l2 2h8a1.5 1.5 0 0 1 1.5 1.5v8a1.5 1.5 0 0 1-1.5 1.5H5A1.5 1.5 0 0 1 3.5 17zM3.5 10h17',
}

export function EmptyState({ icon, text, action }: { icon: EmptyIcon; text: ReactNode; action?: ReactNode }) {
  return (
    <div className="empty-state">
      <div className="empty-icon" aria-hidden="true">
        <svg viewBox="0 0 24 24">
          <path d={PATHS[icon]} />
        </svg>
      </div>
      <p>{text}</p>
      {action}
    </div>
  )
}

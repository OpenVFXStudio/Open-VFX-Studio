// The view of the timeline that is on screen (Timeline.tsx puts it here), for the commands that change it from outside:
// fit and zoom in the toolbar and the keys.
import { create } from 'zustand'
import type { Row } from './rows'
import type { TimelineView } from './useTimelineView'

export const timelineView: { current: Pick<TimelineView, 'fit' | 'zoomBy' | 'zoomTo'> | null } = { current: null }

/** The same view for what is drawn under the timeline on its time axis (the keyframe graph): it follows every scroll and
 *  zoom of it. */
export const useShownView = create<{ tv: (Pick<TimelineView, 'view' | 'size' | 'setView'> & { rows: readonly Row[] }) | null }>(() => ({ tv: null }))

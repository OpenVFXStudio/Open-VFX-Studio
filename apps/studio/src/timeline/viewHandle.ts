// The view of the timeline that is on screen (Timeline.tsx puts it here), for the commands that change it from outside:
// fit and zoom in the toolbar and the keys.
import type { TimelineView } from './useTimelineView'

export const timelineView: { current: Pick<TimelineView, 'fit' | 'zoomBy' | 'zoomTo'> | null } = { current: null }

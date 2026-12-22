// Everything on the editor's screen, in its order. To add a part: describe it in a file of its own (registry.ts has the
// types), import it here, and add one line to its list.
import { GraphPanel } from '../graph/GraphPanel'
import { GRAPH_ICON } from '../graph/icon'
import { EditsPanel } from '../panels/EditsPanel'
import { GeneratePanel } from '../panels/GeneratePanel'
import { HistoryPanel } from '../panels/HistoryPanel'
import { JobsPanel } from '../panels/JobsPanel'
import { MediaPanel } from '../panels/MediaPanel'
import { Meters, METERS_ICON } from '../sound/Meters'
import { Mixer, MIXER_ICON } from '../sound/Mixer'
import '../styles/sound.css'
import { CaptionsPanel } from '../words/CaptionsPanel'
import type { InspectorSection, InspectorTab, LibrarySection, TimelinePanel } from './registry'

export const LIBRARY: readonly LibrarySection[] = [
  { id: 'media', name: (m) => m.tabs.media, component: MediaPanel, icon: 'M4 5h16v14H4zM8 5v14M16 5v14M4 12h16' },
  { id: 'generate', name: (m) => m.tabs.generate, component: GeneratePanel, icon: 'M12 3l2 6 6 2-6 2-2 6-2-6-6-2 6-2z' },
  { id: 'captions', name: (m) => m.tabs.captions, component: CaptionsPanel, fills: true, icon: 'M3 5h18v14H3zM7 15h4M14 15h3M7 11h7' },
  { id: 'edits', name: (m) => m.tabs.comments, component: EditsPanel, icon: 'M4 5h16v11H10l-4 4v-4H4z' },
  { id: 'history', name: (m) => m.tabs.history, component: HistoryPanel, icon: 'M4 12a8 8 0 1 0 2.4-5.7M4 4v4h4M12 8v4.5l3 1.8', rail: false },
  { id: 'jobs', name: (m) => m.tabs.jobs, component: JobsPanel, icon: 'M4 7h16M4 12h10M4 17h13', rail: false },
]

/** Tabs beside Video, Effects, Colour, Sound and Speed. */
export const INSPECTOR_TABS: readonly InspectorTab[] = []

/** Sections in the inspector's tabs, after the tab's own rows. */
export const INSPECTOR: readonly InspectorSection[] = []

export const TIMELINE_PANELS: readonly TimelinePanel[] = [
  { id: 'graph', name: (m) => m.commands.graph, component: GraphPanel, place: 'under', icon: GRAPH_ICON },
  { id: 'mixer', name: (m) => m.sound.mixer, component: Mixer, place: 'under', icon: MIXER_ICON },
  { id: 'meters', name: (m) => m.sound.meters, component: Meters, place: 'end', icon: METERS_ICON },
]

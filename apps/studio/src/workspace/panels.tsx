// Everything on the editor's screen, in its order. To add a part: describe it in a file of its own (registry.ts has the
// types), import it here, and add one line to its list.
import { EditsPanel } from '../panels/EditsPanel'
import { GeneratePanel } from '../panels/GeneratePanel'
import { HistoryPanel } from '../panels/HistoryPanel'
import { JobsPanel } from '../panels/JobsPanel'
import { MediaPanel } from '../panels/MediaPanel'
import { EffectsLibrary } from './EffectsLibrary'
import { SoundLibrary } from './SoundLibrary'
import type { InspectorSection, InspectorTab, LibrarySection, TimelinePanel } from './registry'

export const LIBRARY: readonly LibrarySection[] = [
  { id: 'media', name: (m) => m.tabs.media, component: MediaPanel, icon: 'M4 5h16v14H4zM8 5v14M16 5v14M4 12h16' },
  { id: 'generate', name: (m) => m.tabs.generate, component: GeneratePanel, icon: 'M12 3l2 6 6 2-6 2-2 6-2-6-6-2 6-2z' },
  { id: 'effects', name: (m) => m.effects.title, component: EffectsLibrary, icon: 'M4 20L15 9M14 4l1 3 3 1-3 1-1 3-1-3-3-1 3-1z' },
  { id: 'sound', name: (m) => m.workspace.tabs.sound, component: SoundLibrary, icon: 'M9 18a2.5 2.5 0 1 1-2.5-2.5H9V5l10-2v13a2.5 2.5 0 1 1-2.5-2.5H19' },
  { id: 'edits', name: (m) => m.tabs.comments, component: EditsPanel, icon: 'M4 5h16v11H10l-4 4v-4H4z' },
  { id: 'history', name: (m) => m.tabs.history, component: HistoryPanel, icon: 'M4 12a8 8 0 1 0 2.4-5.7M4 4v4h4M12 8v4.5l3 1.8', rail: false },
  { id: 'jobs', name: (m) => m.tabs.jobs, component: JobsPanel, icon: 'M4 7h16M4 12h10M4 17h13', rail: false },
]

/** Tabs beside Video, Effects, Colour, Sound and Speed. */
export const INSPECTOR_TABS: readonly InspectorTab[] = []

/** Sections in the inspector's tabs, after the tab's own rows. */
export const INSPECTOR: readonly InspectorSection[] = []

export const TIMELINE_PANELS: readonly TimelinePanel[] = []

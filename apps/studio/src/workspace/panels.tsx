// Everything on the editor's screen, in its order. To add a part: describe it in a file of its own (registry.ts has the
// types), import it here, and add one line to its list.
import { GraphPanel } from '../graph/GraphPanel'
import { GRAPH_ICON } from '../graph/icon'
import { canFade, cutChosen, CutInspector, FadeRows } from '../panels/CutInspector'
import { KeySection } from '../cut/KeySection'
import { ShapesSection } from '../cut/ShapesSection'
import { FollowSection } from '../track/FollowTools'
import { ReframeSection } from '../track/ReframeSection'
import { canReframe } from '../track/reframe'
import { SteadySection } from '../track/SteadySection'
import { EditsPanel } from '../panels/EditsPanel'
import { GeneratePanel } from '../panels/GeneratePanel'
import { HistoryPanel } from '../panels/HistoryPanel'
import { JobsMark, useJobsCalled } from '../panels/JobsMark'
import { JobsPanel } from '../panels/JobsPanel'
import { MediaPanel } from '../panels/MediaPanel'
import { NotifyBell } from '../panels/NotifyBell'
import { TransitionsPanel } from '../panels/TransitionsPanel'
import { Meters, METERS_ICON } from '../sound/Meters'
import { Mixer, MIXER_ICON } from '../sound/Mixer'
import '../styles/sound.css'
import { captionChosen, CaptionInspector } from '../words/CaptionInspector'
import { CaptionsPanel } from '../words/CaptionsPanel'
import { PATHS as WORDS_ICONS } from '../words/Icon'
import { sceneChosen, TextFields } from '../words/TextFields'
import { TextLibrary } from '../words/TextLibrary'
import { ColourCurves } from '../colour/Curves'
import { colourClip } from '../colour/clip'
import { GradeBar } from '../colour/GradeBar'
import { ColourLut } from '../colour/LutSection'
import { OneColour } from '../colour/OneColour'
import { Scopes } from '../colour/Scopes'
import { ColourWheels } from '../colour/Wheels'
import { PausesPanel } from '../pauses/PausesPanel'
import type { StudioState } from '../store'
import { inspectedOf } from './inspected'
import { EffectsLibrary } from './EffectsLibrary'
import { SoundLibrary } from './SoundLibrary'
import type { InspectorSection, InspectorTab, LibrarySection, TimelinePanel } from './registry'

export const LIBRARY: readonly LibrarySection[] = [
  { id: 'media', name: (m) => m.tabs.media, component: MediaPanel, fills: true, icon: 'M4 5h16v14H4zM8 5v14M16 5v14M4 12h16' },
  { id: 'generate', name: (m) => m.tabs.generate, component: GeneratePanel, icon: 'M12 3l2 6 6 2-6 2-2 6-2-6-6-2 6-2z' },
  { id: 'captions', name: (m) => m.tabs.captions, component: CaptionsPanel, fills: true, icon: 'M3 5h18v14H3zM7 15h4M14 15h3M7 11h7' },
  { id: 'text', name: (m) => m.words.texts.title, component: TextLibrary, icon: WORDS_ICONS.text },
  { id: 'transitions', name: (m) => m.cuts.title, short: (m) => m.cuts.rail, component: TransitionsPanel, icon: 'M3 5h8v14H3zM13 5h8v14h-8zM8 12h8M13 9l3 3-3 3' },
  { id: 'effects', name: (m) => m.effects.title, component: EffectsLibrary, icon: 'M4 20L15 9M14 4l1 3 3 1-3 1-1 3-1-3-3-1 3-1z' },
  { id: 'sound', name: (m) => m.workspace.tabs.sound, component: SoundLibrary, icon: 'M9 18a2.5 2.5 0 1 1-2.5-2.5H9V5l10-2v13a2.5 2.5 0 1 1-2.5-2.5H19' },
  { id: 'edits', name: (m) => m.tabs.comments, component: EditsPanel, icon: 'M4 5h16v11H10l-4 4v-4H4z' },
  { id: 'history', name: (m) => m.tabs.history, component: HistoryPanel, icon: 'M4 12a8 8 0 1 0 2.4-5.7M4 4v4h4M12 8v4.5l3 1.8', rail: false },
  { id: 'pauses', name: (m) => m.pauses.title, component: PausesPanel, fills: true, icon: 'M4 9v6M8 6v12M12 11.5v1M16 6v12M20 9v6', rail: false },
  { id: 'jobs', name: (m) => m.tabs.jobs, component: JobsPanel, icon: 'M4 7h16M4 12h10M4 17h13', rail: 'end', mark: JobsMark, useCalled: useJobsCalled, head: NotifyBell },
]

/** Tabs beside Video, Effects, Colour, Sound and Speed. */
export const INSPECTOR_TABS: readonly InspectorTab[] = [
  { id: 'transition', name: (m) => m.cuts.one, shows: cutChosen },
  { id: 'caption', name: (m) => m.tabs.captions, shows: captionChosen },
]

const graded = (s: StudioState): boolean => colourClip(s) !== null

/** Sections in the inspector's tabs, after the tab's own rows. */
export const INSPECTOR: readonly InspectorSection[] = [
  { id: 'transition', tab: 'transition', name: (m) => m.cuts.one, component: CutInspector, bare: true },
  { id: 'caption', tab: 'caption', name: (m) => m.tabs.captions, component: CaptionInspector, bare: true, shows: captionChosen },
  { id: 'textFields', tab: 'video', name: (m) => m.words.texts.fields, component: TextFields, bare: true, first: true, shows: sceneChosen },
  { id: 'chroma', tab: 'video', name: (m) => m.cut.key, component: KeySection, folded: true, alone: 'picture', shows: (s) => inspectedOf(s)?.item.type === 'clip' && inspectedOf(s)!.picture },
  { id: 'shapes', tab: 'video', name: (m) => m.cut.shapes, component: ShapesSection, folded: true, alone: 'looks', shows: (s) => !!inspectedOf(s)?.picture || !!inspectedOf(s)?.looks },
  { id: 'reframe', tab: 'video', name: (m) => m.reframe.title, component: ReframeSection, folded: true, alone: 'picture', shows: (s) => !!inspectedOf(s)?.picture && canReframe(inspectedOf(s)!) },
  { id: 'follow', tab: 'video', name: (m) => m.track.follow.title, component: FollowSection, folded: true, alone: 'picture', shows: (s) => !!inspectedOf(s)?.picture },
  { id: 'steady', tab: 'video', name: (m) => m.track.steady.title, component: SteadySection, folded: true, alone: 'picture', shows: (s) => inspectedOf(s)?.item.type === 'clip' && inspectedOf(s)!.picture && inspectedOf(s)?.asset?.kind === 'video' },
  { id: 'scopes', tab: 'colour', name: (m) => m.colour.scopes, component: Scopes, first: true, shows: graded },
  { id: 'gradeBar', tab: 'colour', name: (m) => m.properties.colour, component: GradeBar, first: true, bare: true, shows: graded },
  { id: 'wheels', tab: 'colour', name: (m) => m.colour.wheels, component: ColourWheels, shows: graded },
  { id: 'curves', tab: 'colour', name: (m) => m.colour.curves, component: ColourCurves, shows: graded },
  { id: 'lut', tab: 'colour', name: (m) => m.colour.lut, component: ColourLut, shows: graded },
  { id: 'oneColour', tab: 'colour', name: (m) => m.filters.oneColour.title, component: OneColour, shows: graded },
  // The same two: of a clip that is only heard they stand with its sound.
  { id: 'fades', tab: 'video', name: (m) => m.cuts.fades, component: FadeRows, alone: 'picture', shows: (s) => canFade(s) && inspectedOf(s)!.picture },
  { id: 'fadesSound', tab: 'sound', name: (m) => m.cuts.fades, component: FadeRows, alone: 'sound', shows: (s) => canFade(s) && !inspectedOf(s)!.picture },
]

export const TIMELINE_PANELS: readonly TimelinePanel[] = [
  { id: 'graph', name: (m) => m.commands.graph, component: GraphPanel, place: 'under', icon: GRAPH_ICON, closes: true },
  { id: 'mixer', name: (m) => m.sound.mixer, component: Mixer, place: 'under', icon: MIXER_ICON },
  { id: 'meters', name: (m) => m.sound.meters, component: Meters, place: 'end', icon: METERS_ICON },
]

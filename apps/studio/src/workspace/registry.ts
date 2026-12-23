// The places of the editor's screen that parts are put into (DESIGN.md of Open-VFX-Studio-dev, §4): a section of the
// library (left), a tab of the inspector or a section inside one (right), and a panel of the timeline (below). A part
// describes itself with one of these types in a file of its own, and is added with one line in panels.tsx. The screen
// does the rest: its button, its name, its heading, scrolling, sizes, the View menu, and what is open across restarts.
//
// A part's component takes no props: it reads the store, and `useInspected()` for what the inspector shows. It fills
// the width it is given (the library 260 px and more, the inspector 300 px and more, less 12 px at each side) and never
// scrolls itself, unless `fills` is set.
import type { ComponentType } from 'react'
import type { Messages } from '../i18n'
import type { StudioState } from '../store'

interface Part {
  /** Its own name in the code: 'captions'. Kept across restarts, so never change it. */
  id: string
  /** Its name on the screen, from the dictionary: `(m) => m.captions.title`. */
  name(m: Messages): string
  component: ComponentType
  /** Whether it is there now (left out: always). Asked on every change of the store, so keep it quick. */
  shows?(s: StudioState): boolean
}

/** A section of the library, on the left: opened from its button on the rail and from the View menu. */
export interface LibrarySection extends Part {
  /** A line drawing on a 24 px grid: the `d` of one path. */
  icon: string
  /** `false`: no button on the rail; opened from the View menu and from what concerns it (History). `end`: its button
   *  stands at the rail's lower end, over a line, and is there in a low window too (Jobs). */
  rail?: false | 'end'
  /** What the rail calls it, where the heading's word is too long for it (some 11 letters fit). */
  short?(m: Messages): string
  /** What its button shows of its state (drawn over the button), and its name with that state in words. */
  mark?: ComponentType
  useCalled?(): string
  /** It lays out and scrolls itself, in a column as tall as the panel (a pinned button, a virtual list). */
  fills?: true
  /** A button of its own in the panel's header, before the one that shuts it (the bell of Jobs). */
  head?: ComponentType
}

/** The inspector's tabs that are always there; one with nothing for what is selected is greyed. */
/** `project` (for an InspectorSection's `tab`): what shows with nothing selected. */
export type BaseTab = 'video' | 'effects' | 'colour' | 'sound' | 'speed'

/** One more tab of the inspector, there while `shows` says so (a caption's words and style). */
export interface InspectorTab extends Omit<Part, 'component'> {
  shows(s: StudioState): boolean
}

/** A section inside a tab of the inspector: a heading that folds it, and its rows. Sections stand in the order of
 *  panels.tsx, after the tab's own. */
export interface InspectorSection extends Part {
  tab: BaseTab | (string & {})
  /** Folded until the user opens it (used now and then). */
  folded?: true
  /** Without a heading: the first thing in a tab, that needs no name of its own (scopes, wheels). */
  bare?: true
  /** Its settings go on the clip shown alone: said while more are chosen that have them. */
  alone?: 'picture' | 'looks' | 'sound'
  /** Before the tab's own rows rather than after them. */
  first?: true
}

/** A panel of the timeline. `under`: over the lower part of the tracks' area, as tall as the user drags it, one at a
 *  time, opened from its button in the timeline's bar and from the View menu (the keyframe graph, the mixer). `end`: a
 *  narrow column at the timeline's right end, always there while it shows (the level meters). */
export interface TimelinePanel extends Part {
  place: 'under' | 'end'
  /** A line drawing on a 24 px grid. */
  icon: string
  /** It has a button of its own to close it (`under`: the others get one in the corner). */
  closes?: true
}

export const shownIn = <T extends { shows?(s: StudioState): boolean }>(parts: readonly T[], s: StudioState): T[] => parts.filter((p) => p.shows?.(s) ?? true)

// Every command with a key, a menu entry or a toolbar button, in one table: what it is called, its keys, when it can run
// and what it does. The menus, the tooltips, the key handler and Help > Keyboard shortcuts all read it, so they cannot
// disagree. Keys of what one part of the window handles itself (Space and J K L in the preview, Ctrl+J in the agent's
// window) are listed here too, without a `run`.
import { useEffect } from 'react'
import { api } from '../api'
import { plainError } from '../errors'
import { closeProject, startAction } from '../actions'
import { inDesktopApp, studioRecorder } from '../desktop'
import { t, type Messages } from '../i18n'
import { canRecord, isBusy, openRecord } from '../recording'
import { openSettings } from '../panels/SettingsDialog'
import { dialogOpen } from '../ui/dialogKeys'
import { inField } from '../ui/field'
import { useStudio, type StudioState } from '../store'
import { libraryShown, openLibrary, resetWorkspace, toggleLibrary, toggleTimelinePanel, useWorkspace } from '../workspace/state'
import { addAdjustment } from '../adjustment'
import { canCopyKeys, canPasteKeys, copyKeysNow, pasteKeysNow } from '../graph/state'
import { fitViewer, toggleBefore, toggleFullScreen, toggleSafeAreas, useViewer } from '../preview/viewer'
import * as src from '../source/act'
import { fileShown } from '../source/shown'
import * as act from './act'
import { focusTimeline } from './focus'
import { redoLast, undoLast } from './interactions'
import { addMarkerAtPlayhead, clearRange, nextMark, prevMark, setRangeIn, setRangeOut, toggleLoop } from './marks'
import { putDefaultCut } from './cuts'
import { clipToHold, freezeFrame, saveFrame } from './stills'
import { canChangeTimelines, newTimeline, stepTimeline } from './timelines'
import type { EditSwitch, Tool } from './tools'
import { canExchange, exchangeWithFile } from './exchange'
import { canPasteSettings, openPasteSettings } from './pasteSettings'
import { timelineView } from './viewHandle'
import { canVoice, toggleVoice } from '../voice/take'
import { voiceTake } from '../voice/taking'
import { openPauses } from '../pauses/state'
import { isMac } from '../system'

/** The MenuBar opens the list of shortcuts on it. */
export const SHOW_SHORTCUTS = 'ovs:show-shortcuts'

export type Group = 'app' | 'play' | 'tools' | 'edit' | 'clip' | 'marks' | 'source' | 'view'
export interface Command {
  id: string
  group: Group
  title(m: Messages): string
  /** `mod` is Ctrl, or Command on a Mac: 'mod+shift+z', 'comma', 'delete'. The first one is shown. */
  keys?: readonly string[]
  /** What the list of shortcuts shows in place of the keys (several at once, the wheel). */
  shown?(m: Messages): string
  /** Its keys mean this only now; else they are those of the command without a `when`. */
  when?(): boolean
  enabled(s: StudioState): boolean
  /** Greyed in the menus and the toolbar, though the key still answers (Undo says that there is nothing to undo). */
  idle?(s: StudioState): boolean
  /** A switch or a choice: whether it is on. */
  on?(s: StudioState): boolean
  /** `key`: which of its keys was pressed, for a command with several that do different things. */
  run?(key?: string): void
  /** Works on the timeline: not while a dialog, a menu or the agent's window has the keys; in a panel (`data-panel`) all but
   *  the keys panels use themselves (`PANEL_KEYS`). */
  timeline?: true
  /** Changes what the screen shows: from any panel, not while a dialog, a menu or the agent's window has the keys. */
  screen?: true
  /** Holding the key repeats it. */
  repeats?: true
  /** The key is taken before anything else, even in a text field. */
  always?(): boolean
}

const toast = (m: string) => useStudio.getState().showToast(m)
const undo = () => void undoLast(api, toast).catch((e) => toast(plainError(e, t())))
const redo = () => void redoLast(api, toast).catch((e) => toast(plainError(e, t())))
const open = (s: StudioState) => s.project !== null
const chosen = (s: StudioState) => act.canEdit(s) && s.selection.length > 0
const chosenOrCut = (s: StudioState) => chosen(s) || (act.canEdit(s) && s.cuts.length > 0)
const shows = (s: StudioState) => s.project !== null && s.currentSequence !== null
const several = (s: StudioState) => (s.project?.sequenceIds ?? []).length > 1

let sending = false
/** The preview plays and steps, with its own keys when it has the focus; pressed elsewhere they are sent on to it. */
function toPreview(spec = ''): void {
  const el = document.querySelector('[data-testid="preview"]')
  if (!el || sending) return
  const name = spec.replace('shift+', '')
  const key = { arrowleft: 'ArrowLeft', arrowright: 'ArrowRight', space: ' ' }[name] ?? name
  sending = true
  el.dispatchEvent(new KeyboardEvent('keydown', { key, shiftKey: spec !== name, bubbles: true, cancelable: true }))
  sending = false
}

/** Play or pause, from a menu. */
export const playPause = (): void => toPreview('space')

/** Of a file in the viewer: only while one is there. */
const ofFile = <K extends 'sourceIn' | 'sourceOut' | 'sourceClear' | 'insert' | 'overwrite'>(id: K, key: string, enabled: Command['enabled'], run: () => void): Command & { id: K } => ({ id, group: 'source', timeline: true, when: fileShown, title: (m) => m.commands[id], keys: [key], enabled, run })
const tool = <K extends Tool>(id: K, key: string): Command & { id: K } => ({ id, group: 'tools', timeline: true, title: (m) => m.commands[id], keys: [key], enabled: shows, on: (s) => s.tool === id, run: () => useStudio.getState().setTool(id) })
const flip = <K extends EditSwitch>(id: K, key?: string): Command & { id: K } => ({ id, group: 'tools', timeline: true, title: (m) => m.commands[id], ...(key ? { keys: [key] } : {}), enabled: shows, on: (s) => s[id], run: () => useStudio.getState().toggleEdit(id) })
const nudge = <K extends 'nudgeBack' | 'nudgeOn' | 'nudgeBack10' | 'nudgeOn10'>(id: K, by: number, key: string): Command & { id: K } => ({ id, group: 'clip', timeline: true, repeats: true, title: (m) => m.commands[id], keys: [key], enabled: chosen, run: () => act.nudge(by) })

export const COMMANDS = [
  { id: 'newProject', group: 'app', title: (m) => m.shortcuts.newProject, keys: ['mod+n'], enabled: () => true, run: () => void startAction('new') },
  { id: 'openProject', group: 'app', title: (m) => m.shortcuts.openProject, keys: ['mod+o'], enabled: () => true, run: () => void startAction('open') },
  // Only in the desktop app: a browser keeps Ctrl+W, and on a Mac it closes the window (the native menu's own).
  { id: 'closeProject', group: 'app', title: (m) => m.shortcuts.closeProject, keys: ['mod+w'], enabled: open, run: () => void closeProject() },
  { id: 'importMedia', group: 'app', title: (m) => m.shortcuts.importMedia, keys: ['mod+i'], enabled: open, run: () => void startAction('import') },
  { id: 'render', group: 'app', title: (m) => m.shortcuts.renderVideo, keys: ['mod+e'], enabled: open, run: () => void startAction('render') },
  // In the desktop app always taken, even when it does nothing (a recording runs, focus in a field), so it never
  // reaches the browser's reload.
  { id: 'record', group: 'app', title: (m) => m.shortcuts.record, keys: ['mod+shift+r'], enabled: (s) => canRecord() && !isBusy(s.recording?.phase), always: () => studioRecorder() !== null, run: openRecord },
  { id: 'recordVoice', group: 'app', timeline: true, title: (m) => m.voice.record, keys: ['shift+r'], enabled: canVoice, on: (s) => voiceTake(s) !== null, run: () => void toggleVoice() },
  { id: 'settings', group: 'app', title: (m) => m.shortcuts.settings, keys: ['mod+comma'], enabled: () => true, run: () => openSettings() },
  { id: 'agent', group: 'app', title: (m) => m.shortcuts.agent, keys: ['mod+j'], enabled: () => true },
  { id: 'shortcuts', group: 'app', title: (m) => m.shortcuts.title, keys: ['question'], enabled: () => true, run: () => void window.dispatchEvent(new Event(SHOW_SHORTCUTS)) },

  { id: 'play', group: 'play', title: (m) => m.shortcuts.playPause, keys: ['space'], enabled: open },
  { id: 'shuttle', group: 'play', title: (m) => m.shortcuts.shuttle, keys: ['j', 'k', 'l'], shown: () => 'J / K / L', enabled: open, timeline: true, run: toPreview },
  { id: 'frames', group: 'play', title: (m) => m.shortcuts.frameStep, keys: ['arrowleft', 'arrowright'], shown: () => '← / →', enabled: open, timeline: true, repeats: true, run: toPreview },
  { id: 'tenFrames', group: 'play', title: (m) => m.shortcuts.tenFrames, keys: ['shift+arrowleft', 'shift+arrowright'], shown: () => 'Shift+← / Shift+→', enabled: open, timeline: true, repeats: true, run: toPreview },
  { id: 'prevCut', group: 'play', timeline: true, repeats: true, title: (m) => m.commands.prevCut, keys: ['arrowup'], enabled: shows, run: () => act.goToCut(-1) },
  { id: 'nextCut', group: 'play', timeline: true, repeats: true, title: (m) => m.commands.nextCut, keys: ['arrowdown'], enabled: shows, run: () => act.goToCut(1) },
  { id: 'goStart', group: 'play', timeline: true, title: (m) => m.commands.goStart, keys: ['home'], enabled: shows, run: () => (fileShown() ? src.seekSource(0) : act.goToStart()) },
  { id: 'goEnd', group: 'play', timeline: true, title: (m) => m.commands.goEnd, keys: ['end'], enabled: shows, run: () => (fileShown() ? src.seekSource(Infinity) : act.goToEnd()) },
  { id: 'loop', group: 'play', timeline: true, title: (m) => m.commands.loop, enabled: shows, on: (s) => s.loop, run: toggleLoop },

  { id: 'back', group: 'tools', timeline: true, title: (m) => m.commands.back, keys: ['escape'], enabled: shows, run: () => (fileShown() ? src.leaveSource() : act.back()) },
  tool('select', 'v'),
  tool('blade', 'b'),
  tool('ripple', 't'),
  tool('slip', 'y'),
  flip('snapping', 'n'),
  flip('linking'),
  flip('closeGaps'),

  { id: 'undo', group: 'edit', repeats: true, title: (m) => m.shortcuts.undo, keys: ['mod+z'], enabled: act.canEdit, idle: (s) => !act.hasStep(s.history.entries, 0), run: undo },
  { id: 'redo', group: 'edit', repeats: true, title: (m) => m.shortcuts.redo, keys: isMac ? ['mod+shift+z'] : ['mod+shift+z', 'mod+y'], enabled: act.canEdit, idle: (s) => !act.hasStep(s.history.entries, 1), run: redo },
  { id: 'cut', group: 'edit', timeline: true, title: (m) => m.commands.cut, keys: ['mod+x'], enabled: chosen, run: act.cut },
  { id: 'copy', group: 'edit', timeline: true, title: (m) => m.commands.copy, keys: ['mod+c'], enabled: (s) => shows(s) && s.selection.length > 0, run: () => void act.copy() },
  { id: 'paste', group: 'edit', timeline: true, title: (m) => m.commands.paste, keys: ['mod+v'], enabled: (s) => act.canEdit(s) && s.clipboard !== null, run: () => act.paste() },
  { id: 'pasteSettings', group: 'edit', timeline: true, title: (m) => m.pasted.command, keys: ['alt+v'], enabled: canPasteSettings, run: openPasteSettings },
  { id: 'duplicate', group: 'edit', timeline: true, title: (m) => m.commands.duplicate, keys: ['mod+d'], enabled: chosen, run: act.duplicate },
  { id: 'delete', group: 'edit', timeline: true, title: (m) => m.commands.delete, keys: ['delete', 'backspace'], enabled: act.canEdit, idle: (s) => !chosenOrCut(s), run: () => act.remove() },
  { id: 'deleteClose', group: 'edit', timeline: true, title: (m) => m.commands.deleteClose, keys: ['shift+delete', 'shift+backspace'], enabled: act.canEdit, idle: (s) => !chosenOrCut(s) && !act.inGap(s), run: () => act.remove(true) },
  { id: 'chooseHere', group: 'edit', timeline: true, title: (m) => m.commands.chooseHere, keys: ['d'], enabled: shows, run: act.chooseHere },
  { id: 'selectAll', group: 'edit', timeline: true, title: (m) => m.commands.selectAll, keys: ['mod+a'], enabled: shows, run: act.selectAll },

  { id: 'split', group: 'clip', timeline: true, title: (m) => m.commands.split, keys: ['s', 'mod+b'], enabled: act.canEdit, idle: (s) => !act.canSplit(s), run: act.split },
  { id: 'trimBefore', group: 'clip', timeline: true, title: (m) => m.commands.trimBefore, keys: ['q'], enabled: act.canEdit, idle: (s) => !act.overClip(s), run: () => act.trimHere('start') },
  { id: 'trimAfter', group: 'clip', timeline: true, title: (m) => m.commands.trimAfter, keys: ['w'], enabled: act.canEdit, idle: (s) => !act.overClip(s), run: () => act.trimHere('end') },
  { id: 'freezeFrame', group: 'clip', timeline: true, title: (m) => m.commands.freezeFrame, keys: ['alt+f'], enabled: (s) => clipToHold(s) !== undefined, run: () => void freezeFrame() },
  { id: 'saveFrame', group: 'clip', timeline: true, title: (m) => m.commands.saveFrame, keys: ['alt+s'], enabled: (s) => shows(s) && act.canEdit(s), run: () => void saveFrame() },
  { id: 'transition', group: 'clip', timeline: true, title: (m) => m.commands.transition, keys: ['mod+t'], enabled: act.canEdit, run: putDefaultCut },
  { id: 'exchange', group: 'clip', timeline: true, title: (m) => m.pasted.exchange.command, enabled: canExchange, run: () => void exchangeWithFile() },
  { id: 'detach', group: 'clip', timeline: true, title: (m) => m.commands.detach, enabled: act.canDetach, run: act.detach },
  { id: 'link', group: 'clip', timeline: true, title: (m) => m.commands.link, keys: ['mod+l'], enabled: act.canLink, run: act.link },
  { id: 'unlink', group: 'clip', timeline: true, title: (m) => m.commands.unlink, keys: ['mod+shift+l'], enabled: act.canUnlink, run: act.unlink },
  { id: 'resync', group: 'clip', timeline: true, title: (m) => m.commands.resync, enabled: (s) => act.canEdit(s) && act.outOfStep(s) !== null, run: act.resync },
  { id: 'pauses', group: 'clip', title: (m) => m.pauses.title, enabled: shows, run: openPauses },
  nudge('nudgeBack', -1, 'comma'),
  nudge('nudgeOn', 1, 'period'),
  nudge('nudgeBack10', -10, 'shift+comma'),
  nudge('nudgeOn10', 10, 'shift+period'),

  { id: 'marker', group: 'marks', timeline: true, title: (m) => m.commands.marker, keys: ['m'], enabled: act.canEdit, run: addMarkerAtPlayhead },
  { id: 'prevMarker', group: 'marks', timeline: true, title: (m) => m.commands.prevMarker, keys: ['shift+arrowup'], enabled: shows, run: prevMark },
  { id: 'nextMarker', group: 'marks', timeline: true, title: (m) => m.commands.nextMarker, keys: ['shift+arrowdown'], enabled: shows, run: nextMark },
  { id: 'rangeIn', group: 'marks', timeline: true, title: (m) => m.commands.rangeIn, keys: ['i'], enabled: shows, run: setRangeIn },
  { id: 'rangeOut', group: 'marks', timeline: true, title: (m) => m.commands.rangeOut, keys: ['o'], enabled: shows, run: setRangeOut },
  { id: 'clearRange', group: 'marks', timeline: true, title: (m) => m.commands.clearRange, keys: ['alt+x'], enabled: (s) => shows(s) && s.range !== null, run: clearRange },

  ofFile('sourceIn', 'i', src.canMark, src.markIn),
  ofFile('sourceOut', 'o', src.canMark, src.markOut),
  ofFile('sourceClear', 'alt+x', (s) => src.canMark(s) && src.shownFile(s)?.marks !== undefined, src.clearMarks),
  ofFile('insert', 'comma', src.canPlace, () => src.placeSource('insert')),
  ofFile('overwrite', 'period', src.canPlace, () => src.placeSource('overwrite')),

  { id: 'newTimeline', group: 'view', title: (m) => m.timelines.add, enabled: canChangeTimelines, run: () => void newTimeline() },
  { id: 'previousTimeline', group: 'view', screen: true, title: (m) => m.timelines.previous, keys: ['mod+pageup'], enabled: several, run: () => stepTimeline(-1) },
  { id: 'nextTimeline', group: 'view', screen: true, title: (m) => m.timelines.next, keys: ['mod+pagedown'], enabled: several, run: () => stepTimeline(1) },
  { id: 'library', group: 'view', screen: true, title: (m) => m.commands.library, keys: ['mod+1'], enabled: open, on: () => libraryShown(), run: toggleLibrary },
  { id: 'inspector', group: 'view', screen: true, title: (m) => m.commands.inspector, keys: ['mod+2'], enabled: open, on: () => useWorkspace.getState().inspectorOpen, run: () => useWorkspace.getState().setInspectorOpen(!useWorkspace.getState().inspectorOpen) },
  { id: 'safeAreas', group: 'view', title: (m) => m.commands.safeAreas, enabled: open, on: () => useViewer.getState().safe, run: toggleSafeAreas },
  { id: 'before', group: 'view', screen: true, title: (m) => m.commands.before, keys: ['backslash'], enabled: open, on: () => useViewer.getState().before, run: toggleBefore },
  { id: 'fullScreen', group: 'view', screen: true, title: (m) => m.commands.fullScreen, keys: ['f'], enabled: open, on: () => useViewer.getState().full, run: toggleFullScreen },
  { id: 'fitViewer', group: 'view', title: (m) => m.commands.fitViewer, enabled: (s) => open(s) && useViewer.getState().zoom !== null, run: fitViewer },
  { id: 'history', group: 'view', title: (m) => m.commands.history, enabled: open, run: () => openLibrary('history') },
  { id: 'jobs', group: 'view', title: (m) => m.commands.jobs, enabled: open, run: () => openLibrary('jobs') },
  { id: 'resetLayout', group: 'view', title: (m) => m.commands.resetLayout, enabled: open, run: resetWorkspace },
  { id: 'mixer', group: 'view', timeline: true, title: (m) => m.commands.mixer, keys: ['shift+m'], enabled: shows, on: () => useWorkspace.getState().under === 'mixer', run: () => toggleTimelinePanel('mixer') },
  { id: 'graph', group: 'view', timeline: true, title: (m) => m.commands.graph, keys: ['g'], enabled: shows, on: () => useWorkspace.getState().under === 'graph', run: () => toggleTimelinePanel('graph') },
  { id: 'adjustment', group: 'clip', timeline: true, title: (m) => m.commands.adjustment, enabled: act.canEdit, run: () => addAdjustment() },
  { id: 'copyKeys', group: 'clip', timeline: true, title: (m) => m.commands.copyKeys, keys: ['mod+alt+c'], enabled: canCopyKeys, run: () => void copyKeysNow() },
  { id: 'pasteKeys', group: 'clip', timeline: true, title: (m) => m.commands.pasteKeys, keys: ['mod+alt+v'], enabled: canPasteKeys, run: pasteKeysNow },
  { id: 'fit', group: 'view', timeline: true, title: (m) => m.commands.fit, keys: ['shift+z'], enabled: shows, run: () => timelineView.current?.fit() },
  { id: 'zoomIn', group: 'view', timeline: true, repeats: true, title: (m) => m.commands.zoomIn, keys: ['mod+plus'], enabled: shows, run: () => timelineView.current?.zoomBy(1.5) },
  { id: 'zoomOut', group: 'view', timeline: true, repeats: true, title: (m) => m.commands.zoomOut, keys: ['mod+minus'], enabled: shows, run: () => timelineView.current?.zoomBy(1 / 1.5) },
  { id: 'wheelZoom', group: 'view', title: (m) => m.shortcuts.zoom, shown: (m) => m.shortcuts.zoomKeys(isMac ? '⌘' : 'Ctrl+'), enabled: shows },
] as const satisfies readonly Command[]

export type CommandId = (typeof COMMANDS)[number]['id']
const BY_ID = new Map<string, Command>(COMMANDS.map((c) => [c.id, c]))
export const command = (id: CommandId): Command => BY_ID.get(id)!

/** A command that is not there now: Close project's key outside the desktop app, Record without a recorder. */
const absentKeys = (c: Command): boolean => (c.id === 'closeProject' ? !inDesktopApp() || isMac : c.id === 'record' || c.id === 'recordVoice' ? !canRecord() : false)

const NAMES: Record<string, string> = { delete: 'Del', backspace: 'Backspace', comma: ',', period: '.', plus: '+', minus: '-', question: '?', backslash: '\\', space: 'Space', enter: 'Enter', escape: 'Esc', home: 'Home', end: 'End', pageup: 'PgUp', pagedown: 'PgDn', arrowup: '↑', arrowdown: '↓', arrowleft: '←', arrowright: '→' }
/** A key as it is written: 'mod+shift+z' is Ctrl+Shift+Z, or ⇧⌘Z on a Mac. */
export function keyLabel(spec: string, mac = isMac): string {
  const parts = spec.split('+')
  const key = parts.pop()!
  // A Mac's own sign for its delete key; Del is not on it.
  const name = mac && key === 'delete' ? '⌫' : (NAMES[key] ?? key.toUpperCase())
  if (mac) return `${parts.includes('alt') ? '⌥' : ''}${parts.includes('shift') ? '⇧' : ''}${parts.includes('mod') ? '⌘' : ''}${name}`
  return [...(parts.includes('mod') ? ['Ctrl'] : []), ...(parts.includes('shift') ? ['Shift'] : []), ...(parts.includes('alt') ? ['Alt'] : []), name].join('+')
}
/** A command's key as the menus and the tooltips show it (undefined: it has none now). */
export const shortcutOf = (id: CommandId): string | undefined => {
  const c = command(id)
  return c.keys?.[0] === undefined || absentKeys(c) ? undefined : keyLabel(c.keys[0])
}
/** "Blade (B)". */
export const tooltip = (id: CommandId, m: Messages = t()): string => {
  const keys = shortcutOf(id)
  return keys ? `${command(id).title(m)} (${keys})` : command(id).title(m)
}

/** Words with a key after them, for a button that does one part of a command (a frame back is half of "a frame step"). */
export const withKey = (words: string, spec: string): string => `${words} (${keyLabel(spec)})`

/** Words with a command's key after them. */
export const withKeyOf = (words: string, id: CommandId): string => {
  const keys = shortcutOf(id)
  return keys ? `${words} (${keys})` : words
}

/** The list of shortcuts, by group: what each does and all its keys. */
export function shortcutList(m: Messages): { group: Group; rows: { id: string; title: string; keys: string }[] }[] {
  const out: ReturnType<typeof shortcutList> = []
  for (const c of COMMANDS as readonly Command[]) {
    const keys = absentKeys(c) ? '' : (c.shown?.(m) ?? (c.keys ?? []).filter((k) => !k.includes('backspace')).map((k) => keyLabel(k)).join(' / '))
    if (!keys) continue
    let g = out.find((x) => x.group === c.group)
    if (!g) out.push((g = { group: c.group, rows: [] }))
    g.rows.push({ id: c.id, title: c.title(m), keys })
  }
  return out
}

// The keyboard -----------------------------------------------------------------------------------------------------

const PUNCT: Record<string, string> = { ',': 'comma', '<': 'comma', '.': 'period', '>': 'period', '+': 'plus', '=': 'plus', '-': 'minus', _: 'minus', '?': 'question', '\\': 'backslash', '|': 'backslash', '₩': 'backslash', ' ': 'space' }
const CODES: Record<string, string> = { Comma: 'comma', Period: 'period', Equal: 'plus', NumpadAdd: 'plus', Minus: 'minus', NumpadSubtract: 'minus', Backslash: 'backslash', IntlBackslash: 'backslash' }
type KeyPress = Pick<KeyboardEvent, 'key' | 'code' | 'ctrlKey' | 'metaKey' | 'shiftKey' | 'altKey'>

/** The key by its letter; by its place on the keyboard when the letter is not a Latin one (a Korean, Greek or Russian
 *  layout, or an input method that keeps the key). */
function keyName(e: KeyPress): string {
  if (PUNCT[e.key]) return PUNCT[e.key]!
  if (/^[a-z0-9]$/i.test(e.key)) return e.key.toLowerCase()
  if (/^Key[A-Z]$/.test(e.code ?? '')) return e.code.slice(3).toLowerCase()
  if (e.key.length !== 1 && e.key !== 'Process' && e.key !== 'Unidentified') return e.key.toLowerCase()
  return CODES[e.code ?? ''] ?? e.key.toLowerCase()
}

/** A key press as the table writes it; null with a modifier no command uses. */
export function keySpec(e: KeyPress, mac = isMac): string | null {
  if (mac ? e.ctrlKey : e.metaKey) return null
  const key = keyName(e)
  // On most keyboards + and ? need Shift: they are what they are, with it or without.
  const shift = e.shiftKey && key !== 'plus' && key !== 'question'
  return `${(mac ? e.metaKey : e.ctrlKey) ? 'mod+' : ''}${shift ? 'shift+' : ''}${e.altKey ? 'alt+' : ''}${key}`
}

/** By key, those with a `when` before the one that has the key otherwise. */
const BY_KEY = new Map<string, Command[]>()
for (const c of COMMANDS as readonly Command[]) if (c.run) for (const k of c.keys ?? []) BY_KEY.set(k, c.when ? [c, ...(BY_KEY.get(k) ?? [])] : [...(BY_KEY.get(k) ?? []), c])
export const commandFor = (e: KeyPress): Command | undefined => BY_KEY.get(keySpec(e) ?? '')?.find((c) => c.when?.() ?? true)

/** What a slider, a checkbox and a radio button do with keys themselves. */
const OWN_KEYS = /^(arrow|home|end|page|enter| $)/i
function typesHere(target: EventTarget | null, key: string): boolean {
  const el = target as HTMLElement | null
  if (!el?.tagName) return false
  if (el.tagName === 'INPUT' && /^(range|checkbox|radio)$/.test((el as HTMLInputElement).type)) return OWN_KEYS.test(key)
  return inField(el)
}
/** Escape means something in many places: it is the timeline's only on it, or where nothing has the focus. */
const onTimeline = (target: EventTarget | null): boolean => !(target instanceof Element) || target === document.body || target.closest('.timeline-wrap, .tl-toolbar') !== null
const inside = (target: EventTarget | null, where: string): boolean => target instanceof Element && target.closest(where) !== null
/** Something over the editor has the keys: a dialog, a menu, the agent's window. */
const keysAbove = (target: EventTarget | null): boolean => inside(target, '[role="menu"], [role="menubar"], .agent-window') || document.querySelector('[aria-modal="true"]') !== null
/** What lists, buttons and the graph do with keys themselves, in every panel that is not the timeline or the viewer: the
 *  arrows, Home, End, Enter, Delete, Escape, and select all, cut, copy, paste. Every other key is the timeline's there too. */
const PANEL_KEYS = /^(mod\+|shift\+|alt\+)*(arrow(up|down|left|right)|home|end|enter|delete|backspace|escape)$|^mod\+[acxv]$/
/** The key belongs to something else than the timeline. */
const ownKeysHere = (target: EventTarget | null, spec: string): boolean => (inside(target, '[data-panel]') && PANEL_KEYS.test(spec)) || keysAbove(target)
/** Escape in a panel that has nothing to close or to give up with it: the keys are the timeline's again. After the field's
 *  own Escape has been drawn, so that leaving it keeps nothing. */
function leavePanel(from: EventTarget | null): void {
  setTimeout(() => {
    const at = document.activeElement
    if (!dialogOpen() && (at === from || at === document.body || at === null)) focusTimeline()
  })
}

export function onCommandKey(e: KeyboardEvent): void {
  const c = commandFor(e)
  if (!c) return
  const s = useStudio.getState()
  if (c.always?.()) {
    e.preventDefault()
    if (c.enabled(s) && !dialogOpen()) c.run?.()
    return
  }
  if (c.id === 'back' && !e.defaultPrevented && !e.isComposing && inside(e.target, '[data-panel]') && !keysAbove(e.target)) {
    e.preventDefault()
    return leavePanel(e.target)
  }
  if (e.defaultPrevented || typesHere(e.target, e.key) || absentKeys(c)) return
  // Nothing behind a dialog changes unseen; nor does the project while a pose is edited over it.
  if (dialogOpen() || (c.group === 'edit' && document.querySelector('.control-editor'))) {
    // Not the browser's own meaning of the key either (Ctrl+N, Ctrl+O). Copy and the like are the dialog's.
    if (!c.timeline) e.preventDefault()
    return
  }
  // The viewer shows a file: the timeline's clip is not what is looked at.
  if ((c.id === 'delete' || c.id === 'deleteClose') && fileShown() && inside(e.target, '[data-testid="preview"]')) return e.preventDefault()
  if (c.timeline) {
    // In a panel the browser would mark every word of the window.
    if (c.id === 'selectAll') e.preventDefault()
    if (s.project === null || ownKeysHere(e.target, keySpec(e)!) || (c.id === 'back' && !onTimeline(e.target))) return
    // Words marked somewhere on the page are what Copy means.
    if ((c.id === 'copy' || c.id === 'cut') && !(getSelection()?.isCollapsed ?? true)) return
  }
  if (c.screen && (s.project === null || keysAbove(e.target))) return
  // Taken even with no project open, so it never reaches anything else; not while a modal dialog has the window.
  if (c.id === 'closeProject') {
    e.preventDefault()
    if (c.enabled(s) && !document.querySelector('[aria-modal="true"]')) c.run?.()
    return
  }
  if (!c.timeline && s.project === null && !c.enabled(s)) return
  e.preventDefault()
  if (e.repeat && !c.repeats) return
  if (c.enabled(s)) c.run?.(keySpec(e) ?? undefined)
}

let listeners = 0
/** Listens for the commands' keys while any part of the window that uses them is there (once, however many ask). */
export function useCommandKeys(): void {
  useEffect(() => {
    if (listeners++ === 0) window.addEventListener('keydown', onCommandKey)
    return () => {
      if (--listeners === 0) window.removeEventListener('keydown', onCommandKey)
    }
  }, [])
}

// The title bar's File, Edit, Clip, Playback, View and Help dropdowns, and the list of shortcuts. What the entries do,
// their keys and when they can run come from the table of commands (timeline/commands.ts), and so do all keys.
import { useEffect, useReducer, useRef, useState, type KeyboardEvent as ReactKeyboardEvent } from 'react'
import { api } from '../api'
import { closeProject, perform, startAction } from '../actions'
import { canReveal, reveal } from '../desktop'
import { command, COMMANDS, playPause, shortcutOf, SHOW_SHORTCUTS, useCommandKeys, type CommandId } from '../timeline/commands'
import { useStudio, type StudioState } from '../store'
import { reportProblem } from '../report'
import { checkForUpdates } from '../updates'
import { t, useT, type Messages } from '../i18n'
import { NewProjectDialog } from './NewProjectDialog'
import { RenderDialog } from './RenderDialog'
import { SaveCopyDialog } from './SaveCopyDialog'
import { openSaveStyle } from '../styles'
import { openSettings, SettingsDialog, SHOW_SETTINGS, type Section } from './SettingsDialog'
import { ModelStore, SHOW_MODEL_STORE, type StoreStart } from './ModelStore'
import { RecordDialog } from './RecordDialog'
import { canRecord, isBusy, openRecord, SHOW_RECORD } from '../recording'
import { fileShown } from '../source/shown'
import { TIMELINE_PANELS } from '../workspace/panels'
import { ShortcutsDialog } from '../workspace/ShortcutsDialog'
import { shownIn } from '../workspace/registry'
import { toggleTimelinePanel, useWorkspace } from '../workspace/state'
import { Leave } from '../ui/Leave'

/** `exists` null: its drive has not answered, so it may be there. */
type Recent = { dir: string; name: string; exists: boolean | null }
/** `on`: a switch, ticked while it is on. */
type Item = { label: string; shortcut?: string | undefined; enabled: boolean; on?: boolean; run: () => void }
type Entry = Item | 'separator' | { heading: string }
type Menu = { name: string; entries: Entry[] }

/** The menus as the table of commands has them. None longer than the smallest window (640 px) is high. */
const EDIT: readonly (CommandId | 'separator')[] = ['undo', 'redo', 'separator', 'cut', 'copy', 'paste', 'pasteSettings', 'duplicate', 'delete', 'deleteClose', 'separator', 'selectAll', 'chooseHere', 'separator', 'select', 'blade', 'ripple', 'slip', 'separator', 'snapping', 'linking', 'closeGaps']
const CLIP: readonly (CommandId | 'separator')[] = ['split', 'trimBefore', 'trimAfter', 'pauses', 'separator', 'freezeFrame', 'saveFrame', 'separator', 'transition', 'adjustment', 'separator', 'copyKeys', 'pasteKeys', 'separator', 'exchange', 'detach', 'link', 'unlink', 'resync', 'separator', 'nudgeBack', 'nudgeOn', 'nudgeBack10', 'nudgeOn10']
const PLAYBACK: readonly (CommandId | 'separator')[] = ['goStart', 'goEnd', 'prevCut', 'nextCut', 'separator', 'marker', 'prevMarker', 'nextMarker', 'separator', 'rangeIn', 'rangeOut', 'clearRange', 'loop']
/** What takes the place of a command while a file is in the viewer: the menus have what the keys mean then. */
const OF_FILE: Partial<Record<CommandId | 'separator', CommandId>> = { rangeIn: 'sourceIn', rangeOut: 'sourceOut', clearRange: 'sourceClear', nudgeBack: 'insert', nudgeOn: 'overwrite' }
/** View: the panels, then the timeline's zoom. The timeline's own panels are put between (buildMenus). */
const PANELS: readonly CommandId[] = ['library', 'inspector']
const VIEW: readonly (CommandId | 'separator')[] = ['history', 'jobs', 'separator', 'previousTimeline', 'nextTimeline', 'separator', 'safeAreas', 'before', 'fitViewer', 'fullScreen', 'separator', 'fit', 'zoomIn', 'zoomOut', 'separator', 'resetLayout']

function entriesOf(ids: readonly (CommandId | 'separator')[], s: StudioState, m: Messages): Entry[] {
  return ids.map((was): Entry => {
    const id = (fileShown() && OF_FILE[was]) || was
    if (id === 'separator') return id
    const c = command(id)
    const on = c.on?.(s)
    return { label: c.title(m), shortcut: shortcutOf(id), enabled: c.enabled(s) && !c.idle?.(s), ...(on === undefined ? {} : { on }), run: () => c.run?.() }
  })
}

/** The menus for the current state, in the current language (pure apart from the actions it wires). */
export function buildMenus(st: StudioState, recent: Recent[], m: Messages = t()): Menu[] {
  const open = st.project !== null
  const others = recent.filter((r) => r.exists !== false && r.dir !== st.dir).slice(0, 5)
  const sep = st.dir && /\\/.test(st.dir) && !st.dir.includes('/') ? '\\' : '/'
  return [
    {
      name: m.menu.file,
      entries: [
        { label: m.menu.newProject, shortcut: shortcutOf('newProject'), enabled: true, run: () => void startAction('new') },
        { label: m.menu.openProject, shortcut: shortcutOf('openProject'), enabled: true, run: () => void startAction('open') },
        ...(others.length ? [{ heading: m.menu.recent } as Entry, ...others.map((r): Entry => ({ label: r.name, enabled: true, run: () => void perform('open', [r.dir]) })), 'separator' as const] : []),
        { label: m.timelines.saveCopy.menu, enabled: open && !!st.dir, run: () => st.setSaveCopyOf({ dir: st.dir!, name: st.project!.name }) },
        // Back to the welcome screen (a running recording goes on and is saved into this project).
        { label: m.menu.closeProject, shortcut: shortcutOf('closeProject'), enabled: open, run: () => void closeProject() },
        'separator',
        ...entriesOf(['newTimeline'], st, m),
        { label: m.menu.importMedia, shortcut: shortcutOf('importMedia'), enabled: open, run: () => void startAction('import') },
        { label: m.menu.export, shortcut: shortcutOf('render'), enabled: open, run: () => void startAction('render') },
        { label: m.menu.saveAsStyle, enabled: open, run: openSaveStyle },
        // Styles live in Settings › Styles; this is the way there from the menu (a place of its own, not only New project).
        { label: m.menu.styles, enabled: true, run: () => openSettings('styles') },
        // Only with the desktop app's recorder; one recording at a time. Without a project the dialog asks for one.
        ...(canRecord() ? [{ label: m.menu.record, shortcut: shortcutOf('record'), enabled: !isBusy(st.recording?.phase), run: openRecord } as Entry] : []),
        ...(canReveal() ? (['separator', { label: m.menu.showProjectFolder, enabled: open && !!st.dir, run: () => void reveal(`${st.dir}${sep}project.json`) }] as Entry[]) : []),
        // App settings sit at the end of File, as on Windows (File > Preferences): DESIGN.md (Open-VFX-Studio-dev) §5.
        'separator',
        { label: m.modelStore.open, enabled: true, run: () => window.dispatchEvent(new Event(SHOW_MODEL_STORE)) },
        { label: m.menu.settings, shortcut: shortcutOf('settings'), enabled: true, run: () => window.dispatchEvent(new Event(SHOW_SETTINGS)) },
      ],
    },
    { name: m.menu.edit, entries: entriesOf(EDIT, st, m) },
    { name: m.menu.clip, entries: entriesOf(CLIP, st, m) },
    { name: m.shortcuts.groups.play, entries: [{ label: m.shortcuts.playPause, shortcut: shortcutOf('play'), enabled: open, run: playPause }, ...entriesOf(canRecord() ? ['recordVoice'] : [], st, m), 'separator', ...entriesOf(PLAYBACK, st, m)] },
    {
      name: m.menu.view,
      entries: [
        ...entriesOf(PANELS, st, m),
        ...shownIn(TIMELINE_PANELS, st).filter((p) => p.place === 'under').map((p): Entry => ({ label: p.name(m), enabled: open, on: useWorkspace.getState().under === p.id, run: () => toggleTimelinePanel(p.id), ...(COMMANDS.some((c) => c.id === p.id) ? { shortcut: shortcutOf(p.id as CommandId) } : {}) })),
        'separator',
        ...entriesOf(VIEW, st, m),
      ],
    },
    {
      name: m.menu.help,
      entries: [
        { label: m.menu.keyboardShortcuts, shortcut: shortcutOf('shortcuts'), enabled: true, run: () => window.dispatchEvent(new Event(SHOW_SHORTCUTS)) },
        'separator',
        { label: m.menu.report, enabled: true, run: reportProblem },
        { label: m.updates.check, enabled: true, run: () => checkForUpdates() },
      ],
    },
  ]
}


/** The first entry has the keys when a menu opens. (One function for every render: a new one would take them back there.) */
const focusFirst = (menu: HTMLElement | null) => menu?.querySelector<HTMLElement>('[role^=menuitem]:not([aria-disabled=true])')?.focus({ preventScroll: true })

export function MenuBar() {
  // The menus read the state as it is; these are what makes them look again.
  useStudio((s) => s.project)
  useStudio((s) => s.dir)
  const m = useT()
  const [openName, setOpenName] = useState<string | null>(null)
  const [recent, setRecent] = useState<Recent[]>([])
  const [help, setHelp] = useState(false)
  const [settings, setSettings] = useState<{ section?: Section } | null>(null)
  const newProjectOpen = useStudio((s) => s.newProjectOpen)
  const saveCopyOf = useStudio((s) => s.saveCopyOf)
  const renderOpen = useStudio((s) => s.renderOpen)
  const [store, setStore] = useState<false | { start?: StoreStart }>(false)
  const [record, setRecord] = useState(false)
  // The File menu and the shortcuts list follow the recorder coming and going, and a recording starting.
  useStudio((s) => s.recorderAvailable)
  useStudio((s) => s.recording)
  const root = useRef<HTMLDivElement>(null)

  // They show what can be done now: read when one opens, and again while it is open.
  const [, look] = useReducer((n: number) => n + 1, 0)
  useEffect(() => (openName === null ? undefined : useStudio.subscribe((s, prev) => (s.playhead === prev.playhead ? look() : undefined))), [openName])

  const showHelp = useRef(() => setHelp(true)).current
  // An event without a section has `null` for its detail: then Settings opens where it always does.
  const showSettings = useRef((e?: Event) => setSettings({ section: (e as CustomEvent<Section | null> | undefined)?.detail ?? undefined })).current
  useCommandKeys()
  useEffect(() => {
    window.addEventListener(SHOW_SHORTCUTS, showHelp)
    window.addEventListener(SHOW_SETTINGS, showSettings)
    const showStore = (e: Event) => setStore({ start: (e as CustomEvent<StoreStart | undefined>).detail ?? undefined })
    window.addEventListener(SHOW_MODEL_STORE, showStore)
    const showRecord = () => setRecord(true)
    window.addEventListener(SHOW_RECORD, showRecord)
    return () => {
      window.removeEventListener(SHOW_RECORD, showRecord)
      window.removeEventListener(SHOW_MODEL_STORE, showStore)
      window.removeEventListener(SHOW_SHORTCUTS, showHelp)
      window.removeEventListener(SHOW_SETTINGS, showSettings)
    }
  }, [showHelp, showSettings])

  // The recent list is read each time File opens (it changes as projects are opened).
  useEffect(() => {
    if (openName !== m.menu.file) return
    let live = true
    api
      .get<{ projects: Recent[] }>('/api/recent')
      .then((r) => {
        if (live) setRecent(r.projects ?? [])
      })
      .catch(() => undefined)
    return () => {
      live = false
    }
  }, [openName, m])

  // The focus goes in once, as a menu opens: the bar draws again with every change of the project, and the arrows may have
  // moved it since.
  useEffect(() => {
    if (!openName) return
    const menu = root.current?.querySelector('.menu-title.open')?.parentElement?.querySelector('[role=menu]')
    menu?.querySelector<HTMLElement>('[role^=menuitem]:not([aria-disabled=true])')?.focus({ preventScroll: true })
  }, [openName])

  // A click anywhere else closes the open menu.
  useEffect(() => {
    if (!openName) return
    const onDown = (e: MouseEvent) => {
      if (!root.current?.contains(e.target as Node)) setOpenName(null)
    }
    window.addEventListener('mousedown', onDown)
    return () => window.removeEventListener('mousedown', onDown)
  }, [openName])

  const menus = buildMenus(useStudio.getState(), recent, m)
  const close = () => setOpenName(null)

  const onMenuKey = (e: ReactKeyboardEvent, i: number) => {
    const items = [...(e.currentTarget.querySelectorAll('[role^=menuitem]:not([aria-disabled=true])') as NodeListOf<HTMLElement>)]
    const at = items.indexOf(document.activeElement as HTMLElement)
    if (e.key === 'Escape') close()
    else if (e.key === 'ArrowDown') items[(at + 1) % items.length]?.focus()
    else if (e.key === 'ArrowUp') items[(at - 1 + items.length) % items.length]?.focus()
    else if (e.key === 'ArrowRight') setOpenName(menus[(i + 1) % menus.length]!.name)
    else if (e.key === 'ArrowLeft') setOpenName(menus[(i - 1 + menus.length) % menus.length]!.name)
    else return
    e.preventDefault()
  }

  return (
    <div ref={root} className="menubar" role="menubar" aria-label={m.menu.main}>
      {menus.map((m, i) => (
        <div key={m.name} className="menu-root">
          <button
            type="button"
            role="menuitem"
            aria-haspopup="menu"
            aria-expanded={openName === m.name}
            className={openName === m.name ? 'menu-title open' : 'menu-title'}
            onClick={() => setOpenName(openName === m.name ? null : m.name)}
            onMouseEnter={() => openName && openName !== m.name && setOpenName(m.name)}
          >
            {m.name}
          </button>
          <Leave>
            {openName === m.name && (
              <div role="menu" aria-label={m.name} className="menu" onKeyDown={(e) => onMenuKey(e, i)} ref={focusFirst}>
                {m.entries.map((en, k) =>
                  en === 'separator' ? (
                    <div key={k} role="separator" className="menu-sep" />
                  ) : 'heading' in en ? (
                    <div key={k} className="menu-heading" role="presentation">
                      {en.heading}
                    </div>
                  ) : (
                    <button
                      key={k}
                      type="button"
                      role={en.on === undefined ? 'menuitem' : 'menuitemcheckbox'}
                      aria-checked={en.on}
                      aria-disabled={!en.enabled}
                      tabIndex={-1}
                      className={en.on === undefined ? 'menu-item' : 'menu-item radio'}
                      onClick={() => {
                        if (!en.enabled) return
                        close()
                        en.run()
                      }}
                    >
                      <span className="menu-label">{en.label}</span>
                      {en.shortcut && <kbd className="menu-shortcut">{en.shortcut}</kbd>}
                    </button>
                  ),
                )}
              </div>
            )}
          </Leave>
        </div>
      ))}
      {/* Each fades out before it goes (ui/Leave.tsx, DESIGN.md §9). */}
      <Leave>{help && <ShortcutsDialog onClose={() => setHelp(false)} />}</Leave>
      <Leave>{newProjectOpen && <NewProjectDialog onClose={() => useStudio.getState().setNewProjectOpen(false)} />}</Leave>
      <Leave>{saveCopyOf && <SaveCopyDialog of={saveCopyOf} onClose={() => useStudio.getState().setSaveCopyOf(null)} />}</Leave>
      <Leave>{renderOpen && <RenderDialog onClose={() => useStudio.getState().setRenderOpen(false)} />}</Leave>
      <Leave>{store && <ModelStore key={JSON.stringify(store.start ?? null)} start={store.start} onClose={() => setStore(false)} />}</Leave>
      <Leave>{record && <RecordDialog onClose={() => setRecord(false)} />}</Leave>
      {/* After the library, so Settings opened from it shows on top. */}
      <Leave>{settings && <SettingsDialog initial={settings.section} onClose={() => setSettings(null)} />}</Leave>
    </div>
  )
}

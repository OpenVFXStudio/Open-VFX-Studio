// The title bar's File and Help dropdowns, the app-wide keyboard shortcuts, and the shortcuts list.
// Only app-level commands belong here: editing lives in the panels and the timeline, and the panel tabs switch
// themselves, so neither gets a menu (no duplicates). New app-level commands go into a menu, not the bar.
import { useEffect, useRef, useState, type KeyboardEvent as ReactKeyboardEvent } from 'react'
import { api } from '../api'
import { closeProject, perform, startAction } from '../actions'
import { canReveal, inDesktopApp, reveal, studioRecorder } from '../desktop'
import { redoLast, undoLast } from '../timeline/interactions'
import { useStudio, type StudioState } from '../store'
import { checkForUpdates } from '../updates'
import { t, useT, type Messages } from '../i18n'
import { NewProjectDialog } from './NewProjectDialog'
import { RenderDialog } from './RenderDialog'
import { openSaveStyle } from '../styles'
import { openSettings, SettingsDialog, SHOW_SETTINGS, type Section } from './SettingsDialog'
import { ModelStore, SHOW_MODEL_STORE, type StoreStart } from './ModelStore'
import { RecordDialog } from './RecordDialog'
import { canRecord, isBusy, openRecord, SHOW_RECORD } from '../recording'
import type { RecordingView } from '../recorder/bridge'
import { Leave, useFocusBack } from '../ui/Leave'

const isMac = typeof navigator !== 'undefined' && /Mac|iPhone|iPad/.test(navigator.platform)
const MOD = isMac ? '⌘' : 'Ctrl+'
const RECORD_KEYS = isMac ? '⇧⌘R' : 'Ctrl+Shift+R'
/** Close project: Ctrl+W in the desktop app (a browser keeps it: it closes the tab). None on macOS, where ⌘W closes the
 *  window (the native menu's own). */
const closeKeys = (): string | undefined => (inDesktopApp() && !isMac ? 'Ctrl+W' : undefined)

type Recent = { dir: string; name: string; exists: boolean }
/** `checked` makes it one of a set of choices (a radio item, e.g. the theme). */
type Item = { label: string; shortcut?: string; enabled: boolean; checked?: boolean; run: () => void }
type Entry = Item | 'separator' | { heading: string }
type Menu = { name: string; entries: Entry[] }

const toast = (m: string) => useStudio.getState().showToast(m)
const undo = () => void undoLast(api, toast).catch((e) => toast(String(e)))
const redo = () => void redoLast(api, toast).catch((e) => toast(String(e)))

/** The menus for the current state, in the current language (pure apart from the actions it wires). */
export function buildMenus(st: Pick<StudioState, 'project' | 'dir'> & { recording?: RecordingView | null }, recent: Recent[], m: Messages = t()): Menu[] {
  const open = st.project !== null
  const others = recent.filter((r) => r.exists && r.dir !== st.dir).slice(0, 5)
  const sep = st.dir && /\\/.test(st.dir) && !st.dir.includes('/') ? '\\' : '/'
  return [
    {
      name: m.menu.file,
      entries: [
        { label: m.menu.newProject, shortcut: `${MOD}N`, enabled: true, run: () => void startAction('new') },
        { label: m.menu.openProject, shortcut: `${MOD}O`, enabled: true, run: () => void startAction('open') },
        ...(others.length ? [{ heading: m.menu.recent } as Entry, ...others.map((r): Entry => ({ label: r.name, enabled: true, run: () => void perform('open', [r.dir]) }))] : []),
        // Back to the welcome screen (a running recording goes on and is saved into this project).
        { label: m.menu.closeProject, shortcut: closeKeys(), enabled: open, run: () => void closeProject() },
        'separator',
        { label: m.menu.importMedia, shortcut: `${MOD}I`, enabled: open, run: () => void startAction('import') },
        { label: m.menu.saveAsStyle, enabled: open, run: openSaveStyle },
        // Styles live in Settings › Styles; this is the way there from the menu (a place of its own, not only New project).
        { label: m.menu.styles, enabled: true, run: () => openSettings('styles') },
        // Only with the desktop app's recorder; one recording at a time. Without a project the dialog asks for one.
        ...(canRecord() ? [{ label: m.menu.record, shortcut: RECORD_KEYS, enabled: !isBusy(st.recording?.phase), run: openRecord } as Entry] : []),
        ...(canReveal() ? (['separator', { label: m.menu.showProjectFolder, enabled: open && !!st.dir, run: () => void reveal(`${st.dir}${sep}project.json`) }] as Entry[]) : []),
        // App settings sit at the end of File, as on Windows (File > Preferences): DESIGN.md (Open-VFX-Studio-dev) §5.
        'separator',
        { label: m.modelStore.open, enabled: true, run: () => window.dispatchEvent(new Event(SHOW_MODEL_STORE)) },
        { label: m.menu.settings, shortcut: `${MOD},`, enabled: true, run: () => window.dispatchEvent(new Event(SHOW_SETTINGS)) },
      ],
    },
    {
      name: m.menu.help,
      entries: [
        { label: m.menu.keyboardShortcuts, shortcut: '?', enabled: true, run: () => window.dispatchEvent(new Event(SHOW_SHORTCUTS)) },
        'separator',
        { label: m.updates.check, enabled: true, run: () => checkForUpdates() },
      ],
    },
  ]
}

const SHOW_SHORTCUTS = 'ovs:show-shortcuts'

const shortcuts = (m: Messages): [string, string][] => [
  [m.shortcuts.newProject, `${MOD}N`],
  [m.shortcuts.openProject, `${MOD}O`],
  ...(closeKeys() ? [[m.shortcuts.closeProject, closeKeys()!] as [string, string]] : []),
  [m.shortcuts.importMedia, `${MOD}I`],
  [m.shortcuts.renderVideo, `${MOD}E`],
  ...(canRecord() ? [[m.shortcuts.record, RECORD_KEYS] as [string, string]] : []),
  [m.shortcuts.settings, `${MOD},`],
  [m.shortcuts.agent, `${MOD}J`],
  [m.shortcuts.undo, `${MOD}Z`],
  [m.shortcuts.redo, isMac ? '⇧⌘Z' : 'Ctrl+Shift+Z'],
  [m.shortcuts.playPause, 'Space'],
  [m.shortcuts.shuttle, 'J / K / L'],
  [m.shortcuts.frameStep, '← / →'],
  [m.shortcuts.tenFrames, 'Shift+← / Shift+→'],
  [m.shortcuts.split, 'S'],
  [m.shortcuts.deleteClips, 'Del'],
  [m.shortcuts.zoom, m.shortcuts.zoomKeys(MOD)],
]

function ShortcutsDialog({ onClose }: { onClose: () => void }) {
  const m = useT()
  const ref = useRef<HTMLDivElement>(null)
  useFocusBack(ref)
  return (
    <div className="dialog-backdrop" onClick={onClose}>
      <div ref={ref} role="dialog" aria-modal="true" aria-label={m.shortcuts.title} tabIndex={-1} className="dialog shortcuts" onClick={(e) => e.stopPropagation()} onKeyDown={(e) => e.key === 'Escape' && onClose()}>
        <h2>{m.shortcuts.title}</h2>
        {/* Taller than a small window: the rows scroll, Close stays (DESIGN.md §4). */}
        <dl className="dialog-body scroll-area">
          {shortcuts(m).map(([what, keys]) => (
            <div key={what}>
              <dt>{what}</dt>
              <dd>
                <kbd>{keys}</kbd>
              </dd>
            </div>
          ))}
        </dl>
        <div className="confirm-actions">
          <button type="button" onClick={onClose}>
            {m.shortcuts.close}
          </button>
        </div>
      </div>
    </div>
  )
}

const inTextField = (t: EventTarget | null) => {
  const el = t as HTMLElement | null
  return !!el && (el.tagName === 'INPUT' || el.tagName === 'TEXTAREA' || el.tagName === 'SELECT' || el.isContentEditable)
}

/** App-wide shortcuts. The timeline handles its own Ctrl+Z when focused (and marks the event handled). */
function useShortcuts(onHelp: () => void, onSettings: () => void) {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const st = useStudio.getState()
      const mod = isMac ? e.metaKey : e.ctrlKey
      const k = e.key.toLowerCase()
      // Record… (Ctrl+Shift+R): in the desktop app always taken, even when it does nothing (a recording runs, focus in a
      // field), so it never reaches the browser's reload.
      if (mod && e.shiftKey && !e.altKey && k === 'r' && studioRecorder()) {
        e.preventDefault()
        if (canRecord() && !isBusy(st.recording?.phase)) openRecord()
        return
      }
      if (e.defaultPrevented || inTextField(e.target)) return
      if (!mod && !e.altKey && e.key === '?') return onHelp()
      if (!mod || e.altKey) return
      if (e.key === ',') {
        e.preventDefault()
        return onSettings()
      }
      const open = st.project !== null
      let run: (() => void) | null = null
      if (k === 'n') run = () => void startAction('new')
      else if (k === 'o') run = () => void startAction('open')
      else if (k === 'w' && !e.shiftKey && closeKeys()) {
        // Taken even with no project open, so it never reaches anything else; not while a modal dialog has the window.
        e.preventDefault()
        if (open && !document.querySelector('[aria-modal="true"]')) void closeProject()
        return
      }
      else if (k === 'i' && open) run = () => void startAction('import')
      else if (k === 'e' && open) run = () => void startAction('render')
      else if (k === 'z' && open) run = e.shiftKey ? redo : undo
      else if (k === 'y' && open && !isMac) run = redo
      if (!run) return
      e.preventDefault()
      run()
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [onHelp, onSettings])
}

export function MenuBar() {
  const project = useStudio((s) => s.project)
  const dir = useStudio((s) => s.dir)
  const m = useT()
  const [openName, setOpenName] = useState<string | null>(null)
  const [recent, setRecent] = useState<Recent[]>([])
  const [help, setHelp] = useState(false)
  const [settings, setSettings] = useState<{ section?: Section } | null>(null)
  const newProjectOpen = useStudio((s) => s.newProjectOpen)
  const renderOpen = useStudio((s) => s.renderOpen)
  const [store, setStore] = useState<false | { start?: StoreStart }>(false)
  const [record, setRecord] = useState(false)
  // The File menu and the shortcuts list follow the recorder coming and going, and a recording starting.
  useStudio((s) => s.recorderAvailable)
  const recording = useStudio((s) => s.recording)
  const root = useRef<HTMLDivElement>(null)

  const showHelp = useRef(() => setHelp(true)).current
  const showSettings = useRef((e?: Event) => setSettings({ section: (e as CustomEvent<Section | undefined> | undefined)?.detail })).current
  useShortcuts(showHelp, showSettings)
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

  // A click anywhere else closes the open menu.
  useEffect(() => {
    if (!openName) return
    const onDown = (e: MouseEvent) => {
      if (!root.current?.contains(e.target as Node)) setOpenName(null)
    }
    window.addEventListener('mousedown', onDown)
    return () => window.removeEventListener('mousedown', onDown)
  }, [openName])

  const menus = buildMenus({ project, dir, recording }, recent, m)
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
              <div role="menu" aria-label={m.name} className="menu" onKeyDown={(e) => onMenuKey(e, i)} ref={(el) => el?.querySelector<HTMLElement>('[role^=menuitem]:not([aria-disabled=true])')?.focus({ preventScroll: true })}>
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
                      role={en.checked === undefined ? 'menuitem' : 'menuitemradio'}
                      aria-checked={en.checked}
                      aria-disabled={!en.enabled}
                      tabIndex={-1}
                      className={en.checked === undefined ? 'menu-item' : 'menu-item radio'}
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
      <Leave>{renderOpen && <RenderDialog onClose={() => useStudio.getState().setRenderOpen(false)} />}</Leave>
      <Leave>{store && <ModelStore key={JSON.stringify(store.start ?? null)} start={store.start} onClose={() => setStore(false)} />}</Leave>
      <Leave>{record && <RecordDialog onClose={() => setRecord(false)} />}</Leave>
      {/* After the library, so Settings opened from it shows on top. */}
      <Leave>{settings && <SettingsDialog initial={settings.section} onClose={() => setSettings(null)} />}</Leave>
    </div>
  )
}

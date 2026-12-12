// In-app updates (spec: 2026-12-08-in-app-updates-design.md), the part with no Electron in it: the state the studio
// sees, the prefs (<userData>/updates.json), making room for the new core, and what's new after an update. The updater
// itself is wired in updater.ts.

/** What the studio shows. `off`: no updater here (not the installed app, or not Windows yet). */
export type UpdateState =
  | { kind: 'off' }
  | { kind: 'idle' }
  | { kind: 'checking' }
  | { kind: 'upToDate' }
  | { kind: 'downloading'; version: string; percent: number }
  | { kind: 'ready'; version: string }
  | { kind: 'error'; message: string }

/** The updater's events, as updater.ts passes them on. */
export type UpdaterEvent =
  | { type: 'checking-for-update' }
  | { type: 'update-available'; version: string }
  | { type: 'download-progress'; percent: number }
  | { type: 'update-downloaded'; version: string }
  | { type: 'update-not-available' }
  | { type: 'error'; message: string }

export function nextState(s: UpdateState, e: UpdaterEvent): UpdateState {
  // A downloaded version stays ready: later checks (every 6 h) do not hide it.
  if (s.kind === 'ready' && e.type !== 'update-downloaded') return s
  switch (e.type) {
    case 'checking-for-update':
      return { kind: 'checking' }
    case 'update-available':
      return { kind: 'downloading', version: e.version, percent: 0 }
    case 'download-progress':
      return s.kind === 'downloading' ? { ...s, percent: Math.round(e.percent) } : s
    case 'update-downloaded':
      return { kind: 'ready', version: e.version }
    case 'update-not-available':
      return { kind: 'upToDate' }
    case 'error':
      return { kind: 'error', message: e.message }
  }
}

/** Check automatically (default on); include beta pre-releases (default off). */
export type UpdatePrefs = { auto: boolean; beta: boolean }
export const DEFAULT_PREFS: UpdatePrefs = { auto: true, beta: false }

export function parsePrefs(text: string | null): UpdatePrefs {
  try {
    const v = JSON.parse(text ?? '') as Partial<Record<keyof UpdatePrefs, unknown>>
    return { auto: typeof v.auto === 'boolean' ? v.auto : DEFAULT_PREFS.auto, beta: typeof v.beta === 'boolean' ? v.beta : DEFAULT_PREFS.beta }
  } catch {
    return { ...DEFAULT_PREFS }
  }
}

/** The file operations the core rename needs (node:fs in the app, a fake in tests). */
export type CoreFs = { exists(p: string): boolean; rename(from: string, to: string): void; remove(p: string): void }

const core = (dir: string) => `${dir}/ovs.exe`
const old = (dir: string) => `${dir}/ovs.exe.old`

/**
 * Before the installer runs: an `ovs mcp` started by a connected agent session may keep `ovs.exe` in use, and Windows
 * will not let the installer overwrite it, but it does let it be renamed. So it becomes `ovs.exe.old` and the installer
 * writes a fresh `ovs.exe`. Best effort: when anything fails the installer still tries.
 */
export function retireRunningCore(dir: string, fs: CoreFs): void {
  try {
    if (fs.exists(old(dir))) fs.remove(old(dir))
  } catch {
    /* still in use from an earlier update: renaming over it fails below, and the installer reports it */
  }
  try {
    if (fs.exists(core(dir))) fs.rename(core(dir), old(dir))
  } catch {
    /* nothing to rename, or not allowed: the installer tries anyway */
  }
}

/** On a later start: the old core goes once nothing uses it (an agent session may still run it: then next time). */
export function cleanupOldCore(dir: string, fs: CoreFs): void {
  try {
    if (fs.exists(old(dir))) fs.remove(old(dir))
  } catch {
    /* still in use */
  }
}

/** Release notes saved before an update, to show once after it. */
export type SavedNotes = { version: string; notes: string }

/** On start: the notes to show (the update to `current` ran) and what to keep (the update has not run yet). */
export function whatsNew(current: string, saved: SavedNotes | null): { show: SavedNotes | null; keep: SavedNotes | null } {
  if (!saved) return { show: null, keep: null }
  if (saved.version === current) return { show: saved, keep: null }
  return { show: null, keep: saved }
}

/** The release notes electron-updater gives (HTML from GitHub, or per-version notes) as plain text. */
export function notesText(notes: unknown): string {
  const html = Array.isArray(notes)
    ? notes.map((n) => (n && typeof n === 'object' && 'note' in n ? String((n as { note: unknown }).note ?? '') : '')).join('\n\n')
    : typeof notes === 'string'
      ? notes
      : ''
  return html
    .replace(/<\s*br\s*\/?>/gi, '\n')
    .replace(/<\/(p|li|h[1-6])>/gi, '\n')
    .replace(/<li[^>]*>/gi, '• ')
    .replace(/<[^>]+>/g, '')
    .replace(/&amp;/g, '&')
    .replace(/&lt;/g, '<')
    .replace(/&gt;/g, '>')
    .replace(/&quot;/g, '"')
    .replace(/&#39;/g, "'")
    .replace(/\n{3,}/g, '\n\n')
    .trim()
}

/** IPC between the shell's updater and the studio. */
export const UPDATE_STATE_CHANNEL = 'ovs:update-state'
export const UPDATE_GET_CHANNEL = 'ovs:update-get'
export const UPDATE_CHECK_CHANNEL = 'ovs:update-check'
export const UPDATE_INSTALL_CHANNEL = 'ovs:update-install'
export const UPDATE_PREFS_CHANNEL = 'ovs:update-prefs'
export const UPDATE_SEEN_CHANNEL = 'ovs:update-seen'

/** What the studio reads once when it loads. `reopen`: the project open when the user updated, to open again. */
export type UpdateInfo = { state: UpdateState; prefs: UpdatePrefs; version: string; whatsNew: SavedNotes | null; reopen: string | null }

/** `<userData>/updates.json`: the prefs, the notes of a downloaded update, and the project to reopen after it. */
export type UpdatesFile = UpdatePrefs & { notes: SavedNotes | null; reopen: string | null }

export function parseUpdatesFile(text: string | null): UpdatesFile {
  const prefs = parsePrefs(text)
  try {
    const v = JSON.parse(text ?? '') as { notes?: unknown; reopen?: unknown }
    const n = v.notes as Partial<SavedNotes> | undefined
    const notes = n && typeof n.version === 'string' && typeof n.notes === 'string' ? { version: n.version, notes: n.notes } : null
    return { ...prefs, notes, reopen: typeof v.reopen === 'string' ? v.reopen : null }
  } catch {
    return { ...prefs, notes: null, reopen: null }
  }
}

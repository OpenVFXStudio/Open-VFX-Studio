// In-app updates (spec: 2026-12-08-in-app-updates-design.md), the part with no Electron in it: the state the studio
// sees, the prefs (<userData>/updates.json), making room for the new core, and what's new after an update. The updater
// itself is wired in updater.ts.

/** What the studio shows. `off`: no updater here (not the installed app). `available`: a newer version is out, to be
 *  downloaded and put in place by hand (`installsItself`). */
export type UpdateState =
  | { kind: 'off' }
  | { kind: 'idle' }
  | { kind: 'checking' }
  | { kind: 'upToDate' }
  | { kind: 'downloading'; version: string; percent: number }
  | { kind: 'ready'; version: string }
  | { kind: 'available'; version: string }
  | { kind: 'error'; message: string }

/** The updater's events, as updater.ts passes them on. */
export type UpdaterEvent =
  | { type: 'checking-for-update' }
  | { type: 'update-available'; version: string }
  | { type: 'download-progress'; percent: number }
  | { type: 'update-downloaded'; version: string }
  | { type: 'update-not-available' }
  | { type: 'error'; message: string }

/** macOS lets only an app with an Apple certificate replace itself, and OVS has none: there it says that a version is out. */
export const installsItself = (platform: string): boolean => platform !== 'darwin'

const RELEASES = 'https://github.com/OpenVFXStudio/Open-VFX-Studio/releases'
/** Where to get the version that is out; null while none is. */
export function downloadPage(s: UpdateState): string | null {
  if (s.kind !== 'available') return null
  // The version comes from the feed: nothing else may become part of an address.
  return /^\d+\.\d+\.\d+(-[0-9A-Za-z.]+)?$/.test(s.version) ? `${RELEASES}/tag/v${s.version}` : RELEASES
}

export function nextState(s: UpdateState, e: UpdaterEvent, installs = true): UpdateState {
  // A downloaded version stays ready: later checks (every 6 h) do not hide it.
  if (s.kind === 'ready' && e.type !== 'update-downloaded') return s
  // Nor do they hide one that is out, unless they find another, or none.
  if (s.kind === 'available' && (e.type === 'checking-for-update' || e.type === 'error')) return s
  switch (e.type) {
    case 'checking-for-update':
      return { kind: 'checking' }
    case 'update-available':
      return installs ? { kind: 'downloading', version: e.version, percent: 0 } : { kind: 'available', version: e.version }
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

/** The file operations making room for the new core needs (node:fs in the app, a fake in tests). */
export type CoreFs = {
  exists(p: string): boolean
  rename(from: string, to: string): void
  remove(p: string): void
  copy(from: string, to: string): void
  mkdir(p: string): void
  /** The names in a folder; none when it is missing. */
  list(dir: string): string[]
}

const core = (dir: string) => `${dir}/ovs.exe`
const old = (dir: string) => `${dir}/ovs.exe.old`
/** A retired core in the retired folder: `ovs-<stamp>.exe`, stamps sorting oldest first. */
const RETIRED = /^ovs-.+\.exe$/
const retiredCores = (retiredDir: string, fs: CoreFs): string[] => {
  try {
    return fs
      .list(retiredDir)
      .filter((n) => RETIRED.test(n))
      .sort()
      .map((n) => `${retiredDir}/${n}`)
  } catch {
    return []
  }
}

/** Moves `from` into the retired folder as `ovs-<stamp>.exe`; null when it cannot (another drive, no folder). */
function moveOut(from: string, retiredDir: string, name: string, fs: CoreFs): string | null {
  try {
    fs.mkdir(retiredDir)
    const to = `${retiredDir}/${name}`
    fs.rename(from, to)
    return to
  } catch {
    return null
  }
}

/**
 * Before the installer runs: an `ovs mcp` started by a connected agent session may keep `ovs.exe` in use. Windows will
 * not let anything overwrite or delete it, but it lets it be renamed, also into another folder of the same drive. The
 * update runs the old version's uninstaller first, which moves every file of the install folder away and gives up
 * (and with it the whole update) when one cannot move; so the core leaves the install folder for `retiredDir`
 * (`<userData>/retired-core`) and the installer writes a fresh `ovs.exe`. When that folder is on another drive the
 * core is renamed in place to `ovs.exe.old`, as before (the installer then installs over what it could not remove).
 * Best effort: when everything fails the installer still tries. Returns where the core went.
 */
export function retireRunningCore(dir: string, retiredDir: string, fs: CoreFs, stamp: string): string | null {
  try {
    // Already retired (run again on another quit): what is left, ovs.exe.old included, is the only core; keep it.
    if (!fs.exists(core(dir))) return null
  } catch {
    return null
  }
  try {
    // An earlier update's leftover: gone if free, else moved out of the way too.
    if (fs.exists(old(dir))) {
      try {
        fs.remove(old(dir))
      } catch {
        moveOut(old(dir), retiredDir, `ovs-${stamp}-old.exe`, fs)
      }
    }
  } catch {
    /* the installer tries anyway */
  }
  const moved = moveOut(core(dir), retiredDir, `ovs-${stamp}.exe`, fs)
  if (moved) return moved
  try {
    fs.rename(core(dir), old(dir))
    return old(dir)
  } catch {
    return null
  }
}

/**
 * On start, before the core starts: an update that did not finish can leave the install folder without `ovs.exe`
 * (it was retired, the installer then gave up). The newest retired core is copied back, so OVS starts on the version it
 * had. True when it put one back.
 */
export function restoreCore(dir: string, retiredDir: string, fs: CoreFs): boolean {
  try {
    if (fs.exists(core(dir))) return false
  } catch {
    return false
  }
  // ovs.exe.old first: only this update leaves one (retiring deletes or moves out older ones); renamed in place by
  // 0.1.5, or on another drive. Then the retired cores, newest first; an earlier update's leftovers (older still) last.
  const all = retiredCores(retiredDir, fs).reverse()
  const leftover = (p: string) => p.endsWith('-old.exe')
  for (const from of [old(dir), ...all.filter((p) => !leftover(p)), ...all.filter(leftover)]) {
    try {
      if (!fs.exists(from)) continue
      fs.copy(from, core(dir))
      return true
    } catch {
      /* the next one */
    }
  }
  return false
}

/**
 * On a later start, after restoreCore: retired cores go once nothing uses them (an agent session may still run one:
 * then next time).
 */
export function cleanupOldCore(dir: string, retiredDir: string, fs: CoreFs): void {
  // Nothing while there is no ovs.exe: a retired core is then the only one left.
  try {
    if (!fs.exists(core(dir))) return
  } catch {
    return
  }
  for (const p of [old(dir), ...retiredCores(retiredDir, fs)]) {
    try {
      if (fs.exists(p)) fs.remove(p)
    } catch {
      /* still in use */
    }
  }
}

/** A sortable stamp for a retired core's name: 20261217-201500-123. */
export function retireStamp(d: Date): string {
  const p = (n: number, w = 2) => String(n).padStart(w, '0')
  return `${d.getFullYear()}${p(d.getMonth() + 1)}${p(d.getDate())}-${p(d.getHours())}${p(d.getMinutes())}${p(d.getSeconds())}-${p(d.getMilliseconds(), 3)}`
}

/** Release notes saved before an update, to show once after it. */
export type SavedNotes = { version: string; notes: string }

/** Semver order of two versions (`0.1.10` after `0.1.9`; a pre-release before its release). */
export function compareVersions(a: string, b: string): number {
  const split = (v: string) => {
    const plain = v.split('+')[0] ?? ''
    const dash = plain.indexOf('-')
    const main = dash < 0 ? plain : plain.slice(0, dash)
    const pre = dash < 0 ? '' : plain.slice(dash + 1)
    return { nums: main.split('.').map((n) => Number(n) || 0), pre: pre ? pre.split('.') : [] }
  }
  const x = split(a)
  const y = split(b)
  for (let i = 0; i < 3; i++) {
    const d = (x.nums[i] ?? 0) - (y.nums[i] ?? 0)
    if (d) return Math.sign(d)
  }
  if (!x.pre.length || !y.pre.length) return x.pre.length === y.pre.length ? 0 : x.pre.length ? -1 : 1
  for (let i = 0; i < Math.max(x.pre.length, y.pre.length); i++) {
    const p = x.pre[i]
    const q = y.pre[i]
    if (p === undefined) return -1
    if (q === undefined) return 1
    const pn = /^\d+$/.test(p)
    const qn = /^\d+$/.test(q)
    if (pn && qn && Number(p) !== Number(q)) return Math.sign(Number(p) - Number(q))
    if (pn !== qn) return pn ? -1 : 1
    if (p !== q) return p < q ? -1 : 1
  }
  return 0
}

/**
 * On start, from the notes saved just before an update ran: what's new to show (the update to `current` ran), or the
 * version an update was going to install but did not (notes of a newer version: the installer gave up). Either way the
 * notes have done their job and are not kept.
 */
export function whatsNew(current: string, saved: SavedNotes | null): { show: SavedNotes | null; failed: string | null } {
  if (!saved) return { show: null, failed: null }
  if (saved.version === current) return { show: saved, failed: null }
  return { show: null, failed: compareVersions(saved.version, current) > 0 ? saved.version : null }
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
/** studio → main: open the page of the version that is out. */
export const UPDATE_PAGE_CHANNEL = 'ovs:update-page'
export const UPDATE_PREFS_CHANNEL = 'ovs:update-prefs'
export const UPDATE_SEEN_CHANNEL = 'ovs:update-seen'

/** What the studio reads once when it loads. `reopen`: the project open when the user updated, to open again. */
export type UpdateInfo = { state: UpdateState; prefs: UpdatePrefs; version: string; whatsNew: SavedNotes | null; reopen: string | null; installs: boolean }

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

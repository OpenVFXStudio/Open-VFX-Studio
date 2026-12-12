// Small UI settings that last across restarts (the preview's volume, folded tools, the agent window's place). In the
// desktop app the shell keeps them (the page is served from a new port every run, so its localStorage does not last);
// elsewhere, localStorage.
type Shell = { uiPrefs?: Record<string, string>; setUiPref?: (key: string, value: string) => void }

const shell = (): Shell | undefined => {
  const s = (globalThis as { ovsDesktop?: Shell }).ovsDesktop
  return s?.setUiPref ? s : undefined
}
/** What was set this run in the desktop app (its copy read at start is not updated in place: the bridge may freeze it). */
const written = new Map<string, string>()

export function readKept(key: string): string | null {
  const s = shell()
  if (s) return written.get(key) ?? s.uiPrefs?.[key] ?? null
  try {
    return globalThis.localStorage?.getItem(key) ?? null
  } catch {
    return null
  }
}

/** Back to the default: nothing kept (the shell keeps an empty value, which reads as none). */
export function forgetKept(key: string): void {
  if (shell()) {
    writeKept(key, '')
    return
  }
  try {
    globalThis.localStorage?.removeItem(key)
  } catch {
    /* no storage */
  }
}

export function writeKept(key: string, value: string): void {
  const s = shell()
  if (s) {
    written.set(key, value)
    s.setUiPref?.(key, value)
    return
  }
  try {
    globalThis.localStorage?.setItem(key, value)
  } catch {
    /* no storage: kept for this run only */
  }
}

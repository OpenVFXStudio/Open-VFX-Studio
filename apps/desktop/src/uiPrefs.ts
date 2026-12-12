// The studio's small UI settings (the preview's volume, folded review tools, the agent window's place), kept by the
// shell in <userData>/ui-prefs.json: the studio's page is served from a new port every run, so its localStorage does
// not last. Only `ovs.*` keys with short string values, and not too many of them.
export const UI_PREFS_CHANNEL = 'ovs:ui-prefs'
export const UI_PREF_SET_CHANNEL = 'ovs:ui-pref-set'

export type UiPrefs = Record<string, string>

const MAX_KEYS = 64
const MAX_VALUE = 4096
const KEY = /^ovs\.[A-Za-z0-9._-]{1,48}$/

const okKey = (k: unknown): k is string => typeof k === 'string' && KEY.test(k)
const okValue = (v: unknown): v is string => typeof v === 'string' && v.length <= MAX_VALUE

/** The kept file's settings (anything else in it is ignored). */
export function parseUiPrefs(text: string | null): UiPrefs {
  try {
    const v = JSON.parse(text ?? '') as unknown
    if (!v || typeof v !== 'object' || Array.isArray(v)) return {}
    const out: UiPrefs = {}
    for (const [k, val] of Object.entries(v)) {
      if (okKey(k) && okValue(val) && Object.keys(out).length < MAX_KEYS) out[k] = val
    }
    return out
  } catch {
    return {}
  }
}

/** The settings with one set, or null when it is not one the shell keeps. */
export function withUiPref(prefs: UiPrefs, key: unknown, value: unknown): UiPrefs | null {
  if (!okKey(key) || !okValue(value)) return null
  if (!(key in prefs) && Object.keys(prefs).length >= MAX_KEYS) return null
  return { ...prefs, [key]: value }
}

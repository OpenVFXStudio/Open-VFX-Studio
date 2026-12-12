// The studio's small UI settings (preview volume, folded tools, the agent window's place) kept by the shell in
// <userData>/ui-prefs.json: the page's origin changes every run, so its localStorage does not last.
import { describe, expect, it } from 'vitest'
import { parseUiPrefs, withUiPref } from '../src/uiPrefs'

describe('ui prefs', () => {
  it('reads a kept file, keeping only ovs.* keys with short string values', () => {
    expect(parseUiPrefs(JSON.stringify({ 'ovs.previewVolume': '0.4', 'ovs.agentDock': '{"right":20,"bottom":20}', other: 'x', 'ovs.n': 5 }))).toEqual({
      'ovs.previewVolume': '0.4',
      'ovs.agentDock': '{"right":20,"bottom":20}',
    })
    expect(parseUiPrefs(null)).toEqual({})
    expect(parseUiPrefs('not json')).toEqual({})
  })
  it('sets one, refusing other keys, long values and too many keys', () => {
    expect(withUiPref({}, 'ovs.previewTools', 'closed')).toEqual({ 'ovs.previewTools': 'closed' })
    expect(withUiPref({}, 'secret', 'x')).toBeNull()
    expect(withUiPref({}, 'ovs.big', 'x'.repeat(5000))).toBeNull()
    expect(withUiPref({}, 42 as never, 'x')).toBeNull()
    const full = Object.fromEntries(Array.from({ length: 64 }, (_, i) => [`ovs.k${i}`, 'v']))
    expect(withUiPref(full, 'ovs.new', 'v')).toBeNull()
    expect(withUiPref(full, 'ovs.k1', 'w')).toEqual({ ...full, 'ovs.k1': 'w' })
  })
})

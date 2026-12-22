// The places of the screen (workspace/registry.ts) and the parts put into them (workspace/panels.tsx).
import { afterEach, describe, expect, it } from 'vitest'
import { en } from '../src/i18n/en'
import { ko } from '../src/i18n/ko'
import { useStudio } from '../src/store'
import { inspectedOf } from '../src/workspace/inspected'
import { INSPECTOR, INSPECTOR_TABS, LIBRARY, TIMELINE_PANELS } from '../src/workspace/panels'
import { shownIn } from '../src/workspace/registry'
import { buildFixture } from './fixtures'

afterEach(() => useStudio.setState({ project: null, sequences: new Map(), currentSequence: null, selection: [] }))

describe('the parts of the screen', () => {
  it('each has its own id, a name in both languages and, on the rail or in a bar, an icon', () => {
    for (const list of [LIBRARY, INSPECTOR, INSPECTOR_TABS, TIMELINE_PANELS]) {
      const ids = list.map((p) => p.id)
      expect(new Set(ids).size).toBe(ids.length)
      for (const p of list) for (const m of [en, ko]) expect(p.name(m), p.id).toBeTruthy()
    }
    for (const p of [...LIBRARY, ...TIMELINE_PANELS]) expect(p.icon, p.id).toMatch(/^M/)
  })

  it('a part is there while its `shows` says so, and always without one', () => {
    const s = useStudio.getState()
    expect(shownIn([{ id: 'a' }, { id: 'b', shows: () => false }, { id: 'c', shows: () => true }], s).map((p) => p.id)).toEqual(['a', 'c'])
  })

  it('what is inspected: the first selected item, its file, and whether it has a picture and sound', () => {
    const fx = buildFixture()
    useStudio.setState({ project: fx.project, sequences: fx.sequences, currentSequence: fx.seqId, selection: [] })
    expect(inspectedOf(useStudio.getState())).toBeNull()
    useStudio.setState({ selection: ['clipB'] })
    const is = inspectedOf(useStudio.getState())!
    expect(is.item.id).toBe('clipB')
    expect(is.asset?.path).toContain('한 글.mp4')
    expect(is.picture).toBe(true)
    // The same object until something it depends on changes: parts may read it on every frame.
    useStudio.setState({ playhead: 7 })
    expect(inspectedOf(useStudio.getState())).toBe(is)
    useStudio.setState({ selection: ['gone'] })
    expect(inspectedOf(useStudio.getState())).toBeNull()
  })
})

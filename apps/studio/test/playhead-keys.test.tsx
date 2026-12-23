// The keys that work from the playhead: D chooses the clip there, Q and W take off what lies before and after it,
// Home and End go to the two ends, Shift+Delete closes the gap it is in, and the key that brought a message's offer
// takes it when it is pressed again.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { itemEnd, type Item, type Track } from '@ovs/project'
import { Toast } from '../src/panels/Layout'
import { useStudio } from '../src/store'
import { shortcutList } from '../src/timeline/commands'
import { Timeline } from '../src/timeline/Timeline'
import { MESSAGES } from '../src/i18n/prefs'
import { clean, clip, edits, item, line, openProject, track } from './pressed'

const linked = { link: 'l' }
const blur = (id: string, start: number) => ({ id, type: 'blur', start, version: 1, duration: 300, region: { x: 0, y: 0, w: 5, h: 5 }, effect: 'blur', strength: 4 }) as unknown as Item
/** V1: p 0-100 (its sound s below), q 100-200, r 300-400. V2: o 120-220. */
const tracks = (): Track[] => [track('V1', 'video', [clip('p', 0, linked), clip('q', 100), clip('r', 300)]), track('V2', 'video', [clip('o', 120)]), track('A1', 'audio', [clip('s', 0, linked)])]
async function show(at: number, chosen: string[] = [], rows = tracks()) {
  await openProject(rows, chosen)
  useStudio.setState({ playhead: at })
  render(
    <>
      <Timeline />
      <Toast />
    </>,
  )
}
const key = (k: string, o: object = {}) => fireEvent.keyDown(screen.getByTestId('timeline'), { key: k, ...o })
const at = (id: string) => [item(id).start, itemEnd(item(id) as never)]
const s = () => useStudio.getState()

beforeEach(clean)
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

describe('D', () => {
  it('chooses the topmost clip at the playhead, with what is linked to it', async () => {
    await show(150)
    key('d')
    expect(s().selection).toEqual(['o'])
    useStudio.setState({ playhead: 50, selection: [] })
    key('ㅇ', { code: 'KeyD' })
    expect(s().selection).toEqual(['p', 's'])
  })
  it('keeps to the track something is chosen on', async () => {
    await show(150, ['r'])
    key('d')
    expect(s().selection).toEqual(['q'])
  })
  it('leaves blurs, captions, hidden and locked tracks for when there is nothing else', async () => {
    const rows = [...tracks(), track('V3', 'video', [blur('b', 0)]), track('C1', 'caption', [line('c', 220)])]
    rows[1] = { ...rows[1]!, locked: true }
    await show(150, [], rows)
    key('d')
    expect(s().selection).toEqual(['q'])
    useStudio.setState({ playhead: 210, selection: [] })
    key('d')
    expect(s().selection).toEqual(['b'])
  })
  it('says that there is none', async () => {
    await show(250)
    key('d')
    expect(s().selection).toEqual([])
    expect(s().toast).toBe('There is no clip at the playhead.')
  })
})

describe('Q and W', () => {
  it('Q takes off what lies before the playhead, closes the gap and leaves the playhead at the cut', async () => {
    await show(30)
    key('q')
    expect(['p', 's', 'q', 'r', 'o'].map(at)).toEqual([[0, 70], [0, 70], [70, 170], [270, 370], [90, 190]])
    expect(item('p').in).toBe(130)
    expect(s().playhead).toBe(0)
    await waitFor(() => expect(edits()).toHaveLength(1))
    expect(edits()[0]!.body.description).toBe('Trim start to playhead')
  })
  it('W takes off what lies after it', async () => {
    await show(30)
    key('w')
    expect(['p', 's', 'q', 'r', 'o'].map(at)).toEqual([[0, 30], [0, 30], [30, 130], [230, 330], [50, 150]])
    expect(s().playhead).toBe(30)
  })
  it('take the chosen clip rather than the topmost', async () => {
    const rows = tracks()
    rows[1] = { ...rows[1]!, ripple: false }
    await show(150, ['q'], rows)
    key('w')
    expect([at('q'), at('o'), at('r')]).toEqual([[100, 150], [120, 220], [250, 350]])
  })
  it('say why nothing happens: between clips, on a cut, on a locked track', async () => {
    await show(250)
    key('q')
    expect(s().toast).toBe('There is no clip at the playhead.')
    useStudio.setState({ playhead: 0, toast: null })
    key('q')
    key('w')
    expect(s().toast).toBe('There is no clip at the playhead.')
    expect(edits()).toEqual([])
  })
  it('a clip in the way: the same key again leaves its track out, as the button says', async () => {
    // The first sound ends 40 frames before the second, which has to go with r.
    await show(130, ['q'], [track('V1', 'video', [clip('p', 0), clip('q', 100), clip('r', 200)]), track('A1', 'audio', [clip('x', 0, { out: 260 }), clip('y', 200)])])
    key('w')
    const button = screen.getByRole('button', { name: 'Close gap (W)' })
    expect(button).toBeTruthy()
    expect(at('r')).toEqual([160, 260])
    key('w')
    await waitFor(() => expect([at('q'), at('r'), at('y')]).toEqual([[100, 130], [130, 230], [200, 300]]))
    expect(s().toast).toBeNull()
  })
})

describe('Shift+Delete', () => {
  it('with nothing chosen closes the gap the playhead is in', async () => {
    await show(250)
    key('Delete', { shiftKey: true })
    expect(at('r')).toEqual([200, 300])
    expect(s().playhead).toBe(200)
  })
  it('does nothing over a clip, and says what it is for', async () => {
    await show(150)
    key('Delete', { shiftKey: true })
    expect(edits()).toEqual([])
    expect(s().toast).toBe('Choose a clip to delete, or put the playhead in a gap.')
  })
  it('again: leaves out what was in the way; not once another clip is chosen', async () => {
    const rows = () => [track('V1', 'video', [clip('p', 0), clip('q', 100), clip('r', 200)]), track('A1', 'audio', [clip('x', 0, { out: 230 }), clip('y', 200)])]
    await show(0, ['q'], rows())
    key('Delete', { shiftKey: true })
    expect(screen.getByRole('button', { name: 'Close gap (Shift+Del)' })).toBeTruthy()
    key('Delete', { shiftKey: true })
    await waitFor(() => expect([at('r'), at('y')]).toEqual([[100, 200], [200, 300]]))
    cleanup()
    await show(0, ['q'], rows())
    key('Delete', { shiftKey: true })
    useStudio.setState({ selection: ['p'] })
    key('Delete', { shiftKey: true })
    expect(item('p')).toBeUndefined()
  })
})

describe('Home and End', () => {
  it('go to the beginning and to the end of the last clip', async () => {
    await show(150)
    key('End')
    expect(s().playhead).toBe(400)
    key('Home')
    expect(s().playhead).toBe(0)
  })
})

it('a marker named: Enter gives the timeline its keys back, or the marker when it was opened there with a key', async () => {
  await show(150)
  key('m')
  await waitFor(() => expect(s().sequences.get('s')!.markers).toHaveLength(1))
  const name = () => screen.getByRole('textbox', { name: 'Name' })
  key('m')
  fireEvent.keyDown(name(), { key: 'Enter' })
  expect(document.activeElement).toBe(screen.getByTestId('timeline'))
  const mark = document.querySelector<HTMLElement>('[data-marker]')!
  fireEvent.keyDown(mark, { key: 'Enter' })
  fireEvent.keyDown(name(), { key: 'Enter' })
  await waitFor(() => expect(document.activeElement).toBe(mark))
})

it('all of them are in the list of shortcuts', () => {
  const keys = shortcutList(MESSAGES.en).flatMap((g) => g.rows.map((r) => r.keys))
  for (const k of ['D', 'Q', 'W', 'Home', 'End']) expect(keys).toContain(k)
})

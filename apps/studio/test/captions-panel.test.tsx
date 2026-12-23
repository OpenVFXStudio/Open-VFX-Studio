// @vitest-environment jsdom
// The Captions panel: what a click, a key and a typed word do to the project (through the real store and ops).
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import * as P from '@ovs/project'
import type { Op, Track } from '@ovs/project'
import { HUMAN, useStudio } from '../src/store'
import { CaptionsPanel } from '../src/words/CaptionsPanel'
import { refused } from './publicOps'

const cap = (id: string, start: number, duration: number, text: string) => ({ id, type: 'caption' as const, start, version: 1, duration, text, style: 'default' })
const track = (id: string, items: Track['items'], o: Partial<Track> = {}): Track => ({ id, kind: 'caption', name: id, muted: false, items, ...o })
const ASSET = { id: 'a', path: 'a.mp4', kind: 'video', durationFrames: 900, srcFps: 30, width: 16, height: 9, hasAudio: true, vfr: false, proxy: null, meta: {} } as P.Asset
const first = useStudio.getState()
let edits: { name: string | undefined; ops: Op[] }[]

function open(...tracks: Track[]) {
  const made = P.createProject('T')
  const seq = { ...made.sequence, tracks }
  edits = []
  useStudio.setState({
    ...first,
    project: { ...made.project, fps: 30, assets: { a: ASSET } },
    sequences: new Map([[seq.id, seq]]),
    currentSequence: seq.id,
    playhead: 0,
    selection: [],
    applyLocal: async (ops: Op[], name?: string) => {
      expect(refused(ops)).toBeNull()
      const s = useStudio.getState()
      const done = P.applyOps({ project: s.project!, sequences: s.sequences }, ops, HUMAN, new Map())
      if (!done.ok) throw new Error(done.error.message)
      edits.push({ name, ops })
      useStudio.setState({ sequences: done.state.sequences })
    },
  } as never)
  return render(<CaptionsPanel />)
}
const texts = () => {
  const s = useStudio.getState()
  return s.sequences.get(s.currentSequence!)!.tracks.flatMap((t) => t.items.map((i) => (i.type === 'caption' ? `${i.start}-${P.itemEnd(i)} ${i.text}` : '')))
}
const rows = () => screen.getAllByRole('option')
const list = () => screen.getByRole('listbox')
beforeEach(() => localStorage.clear())
afterEach(() => {
  cleanup()
  useStudio.setState(first, true)
})

describe('Captions panel', () => {
  it('shows the lines by time; the one at the playhead is marked, and a click goes there', () => {
    open(track('K', [cap('a', 0, 30, 'One'), cap('b', 60, 30, 'Two')]), track('E', [cap('e', 30, 30, 'Mid')]))
    expect(rows().map((r) => r.textContent)).toEqual([expect.stringContaining('One'), expect.stringContaining('Mid'), expect.stringContaining('Two')])
    expect(rows()[0]!.getAttribute('aria-current')).toBe('time')
    fireEvent.click(rows()[2]!)
    expect(useStudio.getState()).toMatchObject({ playhead: 60, selection: ['b'] })
    expect(rows()[2]!.getAttribute('aria-current')).toBe('time')
  })

  it('draws only the rows in sight', () => {
    open(track('K', Array.from({ length: 1000 }, (_, i) => cap(`c${i}`, i * 30, 30, `Line ${i}`))))
    expect(rows().length).toBeLessThan(40)
  })

  it('double click edits the words; Enter keeps them and goes on; Escape puts them back', () => {
    open(track('K', [cap('a', 0, 30, 'One'), cap('b', 60, 30, 'Two')]))
    fireEvent.doubleClick(rows()[0]!)
    fireEvent.change(screen.getByRole('textbox', { name: 'Caption text' }), { target: { value: 'First' } })
    fireEvent.keyDown(screen.getByRole('textbox', { name: 'Caption text' }), { key: 'Enter' })
    expect(texts()[0]).toBe('0-30 First')
    const second = screen.getByRole<HTMLTextAreaElement>('textbox', { name: 'Caption text' })
    expect(second.value).toBe('Two')
    fireEvent.change(second, { target: { value: 'Nope' } })
    fireEvent.keyDown(second, { key: 'Escape' })
    expect(texts()[1]).toBe('60-90 Two')
    expect(edits).toHaveLength(1)
  })

  it('what was typed is kept when another line is clicked, once', () => {
    open(track('K', [cap('a', 0, 30, 'One'), cap('b', 60, 30, 'Two')]))
    fireEvent.doubleClick(rows()[0]!)
    fireEvent.change(screen.getByRole('textbox', { name: 'Caption text' }), { target: { value: 'First' } })
    fireEvent.blur(screen.getByRole('textbox', { name: 'Caption text' }))
    fireEvent.click(rows()[0]!)
    expect(texts()[0]).toBe('0-30 First')
    expect(edits).toHaveLength(1)
  })

  it('splits at the text cursor, typed words included, and joins with the next', () => {
    open(track('K', [cap('a', 0, 60, 'One two')]))
    fireEvent.doubleClick(rows()[0]!)
    const area = screen.getByRole<HTMLTextAreaElement>('textbox', { name: 'Caption text' })
    fireEvent.change(area, { target: { value: 'One six' } })
    area.setSelectionRange(3, 3)
    fireEvent.click(screen.getByRole('button', { name: 'Split at the text cursor' }))
    expect(texts()).toEqual(['0-30 One', '30-60 six'])
    fireEvent.click(screen.getByRole('button', { name: 'Join with the next line' }))
    expect(texts()).toEqual(['0-60 One six'])
    expect(edits.map((e) => e.name)).toEqual([undefined, 'Split caption', 'Join captions'])
  })

  it('times typed in, held by the neighbours', () => {
    open(track('K', [cap('a', 0, 30, 'One'), cap('b', 60, 30, 'Two')]))
    fireEvent.doubleClick(rows()[0]!)
    const end = screen.getByRole('textbox', { name: 'End' })
    fireEvent.change(end, { target: { value: '1.5' } })
    fireEvent.keyDown(end, { key: 'Enter' })
    expect(texts()[0]).toBe('0-45 One')
    fireEvent.change(end, { target: { value: '9' } })
    fireEvent.keyDown(end, { key: 'Enter' })
    expect(texts()[0]).toBe('0-60 One')
    fireEvent.change(end, { target: { value: 'soon' } })
    fireEvent.keyDown(end, { key: 'Enter' })
    expect(edits).toHaveLength(2)
  })

  it('search shows only the lines with the words, and Replace all changes them as one edit', () => {
    open(track('K', [cap('a', 0, 30, 'red car'), cap('b', 60, 30, 'blue car'), cap('c', 90, 30, 'boat')]))
    fireEvent.change(screen.getByRole('textbox', { name: 'Search captions' }), { target: { value: 'CAR' } })
    expect(rows()).toHaveLength(2)
    expect(within(rows()[0]!).getByText('car').tagName).toBe('MARK')
    fireEvent.click(screen.getByRole('button', { name: 'Replace' }))
    fireEvent.change(screen.getByRole('textbox', { name: 'Replace with' }), { target: { value: 'bus' } })
    fireEvent.click(screen.getByRole('button', { name: 'Replace all' }))
    expect(texts()).toEqual(['0-30 red bus', '60-90 blue bus', '90-120 boat'])
    expect(edits).toHaveLength(1)
  })

  it('adds a line at the playhead, on a new track when there is none', () => {
    open(track('V', [], { kind: 'video' }))
    fireEvent.click(screen.getByRole('button', { name: 'Add line' }))
    expect(texts()).toEqual(['0-60 '])
    expect(edits).toHaveLength(1)
    fireEvent.change(screen.getByRole('textbox', { name: 'Caption text' }), { target: { value: '안녕' } })
    fireEvent.blur(screen.getByRole('textbox', { name: 'Caption text' }))
    expect(texts()).toEqual(['0-60 안녕'])
  })

  it('arrows go through the lines, Shift chooses, Delete takes the chosen ones', () => {
    open(track('K', [cap('a', 0, 30, 'One'), cap('b', 60, 30, 'Two'), cap('c', 90, 30, 'Three'), cap('d', 120, 30, 'Four')]))
    fireEvent.keyDown(list(), { key: 'ArrowDown' })
    expect(useStudio.getState()).toMatchObject({ selection: ['b'], playhead: 60 })
    fireEvent.keyDown(list(), { key: 'ArrowDown', shiftKey: true })
    fireEvent.keyDown(list(), { key: 'ArrowDown', shiftKey: true })
    expect([...useStudio.getState().selection].sort()).toEqual(['b', 'c', 'd'])
    fireEvent.keyDown(list(), { key: 'Delete' })
    expect(texts()).toEqual(['0-30 One'])
    expect(edits).toHaveLength(1)
  })

  it('shifts this line and the ones after it', () => {
    open(track('K', [cap('a', 0, 30, 'One'), cap('b', 60, 30, 'Two'), cap('c', 90, 30, 'Three')]))
    fireEvent.click(rows()[1]!)
    fireEvent.click(screen.getByRole('button', { name: 'More' }))
    fireEvent.click(screen.getByRole('menuitem', { name: /Shift lines/ }))
    fireEvent.change(screen.getByRole('textbox', { name: /By/ }), { target: { value: '0.5' } })
    fireEvent.click(screen.getByRole('button', { name: 'Shift' }))
    expect(texts()).toEqual(['0-30 One', '75-105 Two', '105-135 Three'])
    expect(edits.map((e) => e.name)).toEqual(['Shift captions'])
  })

  it('cuts a line out of the picture and the sound after saying what goes; music can be left alone', async () => {
    const T = { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 }
    const clip = (id: string, start: number, length: number) => ({ id, type: 'clip' as const, start, version: 1, asset: 'a', in: 0, out: length, volumeDb: 0, transform: T })
    open(track('V', [clip('v', 0, 90)], { kind: 'video', name: 'Picture' }), track('M', [clip('m', 0, 90)], { kind: 'audio', name: 'Music' }), track('K', [cap('a', 0, 30, 'One'), cap('b', 30, 30, 'Two'), cap('c', 60, 30, 'Three')]))
    fireEvent.contextMenu(rows()[1]!)
    fireEvent.click(screen.getByRole('menuitem', { name: /Cut it from the video/ }))
    const dialog = screen.getByRole('dialog', { name: 'Cut from the video' })
    expect(dialog.textContent).toContain('Two')
    expect(edits).toEqual([])
    const box = (name: RegExp) => within(dialog).getByRole<HTMLInputElement>('checkbox', { name })
    expect([box(/Picture/).checked, box(/Music/).checked, box(/Captions/).checked]).toEqual([true, true, true])
    fireEvent.click(box(/Music/))
    expect(within(dialog).getByText('Stays as it is')).toBeTruthy()
    fireEvent.click(within(dialog).getByRole('button', { name: 'Cut' }))
    // The core is asked for the quietest places first; here nobody answers.
    await waitFor(() => expect(edits).toHaveLength(1))
    const s = useStudio.getState()
    const items = s.sequences.get(s.currentSequence!)!.tracks.map((t) => t.items.map((i) => `${i.start}-${P.itemEnd(i)}`).join(' '))
    expect(items).toEqual(['0-30 30-60', '0-90', '0-30 30-60'])
    expect(edits.map((e) => e.name)).toEqual(['Cut from the video'])
    expect(screen.queryByRole('dialog')).toBeNull()
  })

  it('a locked track takes no edits, and an undo shows its words in the line being edited', () => {
    open(track('K', [cap('a', 0, 30, 'One')], { locked: true }))
    fireEvent.doubleClick(rows()[0]!)
    fireEvent.change(screen.getByRole('textbox', { name: 'Caption text' }), { target: { value: 'No' } })
    fireEvent.blur(screen.getByRole('textbox', { name: 'Caption text' }))
    expect(edits).toEqual([])
    expect(screen.getByRole<HTMLTextAreaElement>('textbox', { name: 'Caption text' }).value).toBe('One')
    act(() => {
      const s = useStudio.getState()
      const seq = s.sequences.get(s.currentSequence!)!
      useStudio.setState({ sequences: new Map([[seq.id, { ...seq, tracks: [track('K', [cap('a', 0, 30, 'Older')])] }]]) })
    })
    expect(screen.getByRole<HTMLTextAreaElement>('textbox', { name: 'Caption text' }).value).toBe('Older')
  })
})

// Markers and the in / out range on the timeline's ruler (RulerMarks.tsx), and the timeline following the playhead.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react'
import type { Marker, Op, Sequence } from '@ovs/project'
import { useStudio } from '../src/store'
import type { TimelineView } from '../src/timeline/useTimelineView'
import type { View } from '../src/timeline/hitTest'
import { useMarks } from '../src/timeline/marks'
import { RulerMarks } from '../src/timeline/RulerMarks'
import { inSight, pageTo } from '../src/timeline/useFollow'
import { useState } from 'react'
import { buildFixture } from './fixtures'

let sent: Op[][] = []
let seq: Sequence
let setView: (next: (v: View) => View) => void
let view: View
const st = () => useStudio.getState()
const mark = (id: string, at: number, label = '', extra: Partial<Marker> = {}): Marker => ({ id, at, label, kind: 'marker', ...extra })

/** One frame a pixel, 400 px wide, from frame 0; the fixture's cuts are at 0, 50, 100, 120, 180, 250, 300, 400. */
function Host() {
  const [v, put] = useState<View>({ startFrame: 0, framesPerPx: 1, scrollY: 0 })
  view = v
  setView = put
  const tv = { view: v, size: { w: 400, h: 200, dpr: 1 }, setView: put, canvas: { current: null } } as unknown as TimelineView
  const s = useStudio((x) => x.sequences.get(x.currentSequence!)!)
  return (
    <div className="timeline-wrap" tabIndex={0} data-testid="wrap">
      <RulerMarks sequence={s} fps={30} tv={tv} />
    </div>
  )
}
function open(markers: Marker[]) {
  const fx = buildFixture()
  seq = { ...fx.sequences.get(fx.seqId)!, markers }
  sent = []
  useMarks.setState({ open: null })
  useStudio.setState({
    project: fx.project, sequences: new Map([[seq.id, seq]]), currentSequence: seq.id, playhead: 0, controlEdit: null, playing: false, lang: 'en',
    range: null, agentWork: { editing: [], stopped: null }, applyLocal: async (ops: Op[]) => void sent.push(ops),
    holdLocal: (_id, make) => void (held = make(new Map([[seq.id, seq]]), held.length > 0)),
    sendHeld: async () => void (held.length && sent.push(held), (held = [])),
  })
  return render(<Host />)
}
let held: Op[] = []
/** The markers as an edit made elsewhere leaves them. */
const now = (markers: Marker[]) => act(() => useStudio.setState({ sequences: new Map([[seq.id, { ...seq, markers }]]) }))
const btn = (name: RegExp) => screen.getByRole('button', { name })
const down = (el: Element, x: number, more = {}) => fireEvent.pointerDown(el, { button: 0, pointerId: 1, clientX: x, ...more })
const move = (x: number, more = {}) => fireEvent.pointerMove(window, { pointerId: 1, clientX: x, ...more })
const up = (x: number, more = {}) => fireEvent.pointerUp(window, { pointerId: 1, clientX: x, ...more })

beforeEach(() => {
  // jsdom has no PointerEvent: its pointer events carry no clientX or pointerId without one.
  if (!('PointerEvent' in window)) vi.stubGlobal('PointerEvent', class extends MouseEvent { pointerId: number; constructor(t: string, o: PointerEventInit = {}) { super(t, o); this.pointerId = o.pointerId ?? 0 } })
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
  useStudio.setState({ range: null, playing: false })
})

describe('markers on the ruler', () => {
  it('says what each is: kind, name and time; a name shows beside it where there is room', () => {
    open([mark('a', 60, 'Intro'), mark('b', 210, 'Second part', { kind: 'chapter' })])
    expect(btn(/Marker Intro · 00:00:02:00/).textContent).toBe('Intro')
    expect(btn(/Chapter Second part · 00:00:07:00/).className).toContain('chapter')
  })

  it('says what of the ruler is covered, for the times under it: flags, names as wide as they are, the range’s ends', () => {
    const width = vi.spyOn(HTMLElement.prototype, 'offsetWidth', 'get').mockImplementation(function (this: HTMLElement) {
      // (The time of a marker on the move is out of the flow.)
      return 17 + 10 * (this.querySelector('.tl-mark-name')?.textContent ?? '').length
    })
    try {
      open([mark('a', 60), mark('b', 210, 'Name')])
      const covered = () => useMarks.getState().covered
      expect(covered()).toEqual([[55, 66], [205, 256]])
      act(() => useStudio.setState({ range: { in: 300, out: 350 } }))
      expect(covered()).toEqual([[300, 308], [342, 350], [55, 66], [205, 256]])
      // A drag takes it along.
      down(btn(/Marker · /), 60)
      move(100, { altKey: true })
      expect(covered()[2]).toEqual([95, 106])
      up(100, { altKey: true })
      cleanup()
      expect(covered()).toEqual([])
    } finally {
      width.mockRestore()
    }
  })

  it('a click goes there and edits nothing', () => {
    open([mark('a', 60)])
    down(btn(/Marker/), 60)
    up(61)
    expect(st().playhead).toBe(60)
    expect(sent).toEqual([])
  })

  it('a drag moves it, as one edit; it catches a cut within 8 px, and not with Alt', () => {
    open([mark('a', 60)])
    down(btn(/Marker/), 60)
    move(90)
    move(155)
    expect(sent).toEqual([])
    expect(btn(/00:00:05:05/)).toBeTruthy()
    up(155)
    expect(sent).toEqual([[{ op: 'setMarker', sequence: seq.id, marker: 'a', patch: { at: 155 } }]])
    down(btn(/Marker/), 60)
    move(176)
    up(176)
    expect(sent[1]).toEqual([{ op: 'setMarker', sequence: seq.id, marker: 'a', patch: { at: 180 } }])
    down(btn(/Marker/), 60)
    move(176, { altKey: true })
    up(176, { altKey: true })
    expect(sent[2]).toEqual([{ op: 'setMarker', sequence: seq.id, marker: 'a', patch: { at: 176 } }])
  })

  it('with Snapping off a drag catches nothing', () => {
    open([mark('a', 60)])
    useStudio.setState({ snapping: false })
    down(btn(/Marker/), 60)
    move(176)
    up(176)
    useStudio.setState({ snapping: true })
    expect(sent).toEqual([[{ op: 'setMarker', sequence: seq.id, marker: 'a', patch: { at: 176 } }]])
  })

  it('Escape gives the drag up', () => {
    open([mark('a', 60)])
    down(btn(/Marker/), 60)
    move(155)
    fireEvent.keyDown(window, { key: 'Escape' })
    expect(btn(/00:00:02:00/)).toBeTruthy()
    up(155)
    expect(sent).toEqual([])
  })

  it('a double click or Enter opens its name and colour; Enter keeps both as one edit', () => {
    open([mark('a', 60, 'Old')])
    fireEvent.doubleClick(btn(/Marker/))
    const field = screen.getByRole('textbox', { name: 'Name' })
    expect(document.activeElement).toBe(field)
    fireEvent.change(field, { target: { value: 'New ' } })
    fireEvent.click(screen.getByRole('radio', { name: 'Red' }))
    fireEvent.keyDown(field, { key: 'Enter' })
    expect(sent).toEqual([[{ op: 'setMarker', sequence: seq.id, marker: 'a', patch: { label: 'New', color: '#a8433f' } }]])
    expect(useMarks.getState().open).toBeNull()
  })

  it('a chapter’s window copies the chapters for YouTube, and says what is missing', async () => {
    const wrote = vi.fn(async (_: string) => undefined)
    vi.stubGlobal('navigator', { ...navigator, clipboard: { writeText: wrote } })
    open([mark('a', 60, 'Two', { kind: 'chapter' }), mark('b', 0, 'One', { kind: 'chapter' }), mark('c', 90, 'A note')])
    fireEvent.doubleClick(btn(/A note/))
    expect(screen.queryByRole('button', { name: 'Copy chapters' })).toBeNull()
    fireEvent.keyDown(screen.getByRole('textbox', { name: 'Name' }), { key: 'Escape' })
    fireEvent.doubleClick(btn(/Two/))
    expect(screen.getByText('YouTube needs three chapters or more.')).toBeTruthy()
    // With the name as it is being written.
    fireEvent.change(screen.getByRole('textbox', { name: 'Name' }), { target: { value: 'Three' } })
    await act(async () => void fireEvent.click(btn(/Copy chapters/)))
    expect(wrote).toHaveBeenCalledWith('00:00 One\n00:02 Three')
    expect(btn(/^Copied$/)).toBeTruthy()
    expect(sent).toEqual([])
  })

  it('a marker becomes a chapter in its window, and a chapter a marker; Escape gives it up', () => {
    open([mark('a', 60, 'Two'), mark('b', 0, 'One', { kind: 'chapter' })])
    vi.stubGlobal('innerHeight', 700)
    const tall = vi.spyOn(Element.prototype, 'scrollHeight', 'get').mockImplementation(function (this: Element) {
      return this.querySelector('.copy-chapters') ? 300 : 100
    })
    const rect = vi.spyOn(Element.prototype, 'getBoundingClientRect').mockReturnValue({ left: 60, right: 70, top: 500, bottom: 513, width: 10, height: 13 } as DOMRect)
    fireEvent.doubleClick(btn(/Marker Two/))
    expect(parseFloat(screen.getByRole('dialog').style.top)).toBeGreaterThan(513)
    const kind = (name: string) => screen.getByRole('radio', { name }) as HTMLInputElement
    expect([kind('Marker').checked, kind('Chapter').checked]).toEqual([true, false])
    fireEvent.click(kind('Chapter'))
    // Its flag and its window are a chapter's at once, and the taller window is placed anew.
    expect(parseFloat(screen.getByRole('dialog').style.top)).toBeLessThan(700 - 300)
    expect(btn(/Chapter Two/).className).toContain('chapter')
    expect(btn(/Copy chapters/)).toBeTruthy()
    fireEvent.keyDown(screen.getByRole('textbox', { name: 'Name' }), { key: 'Escape' })
    expect(sent).toEqual([])
    fireEvent.doubleClick(btn(/Marker Two/))
    fireEvent.click(kind('Chapter'))
    fireEvent.click(btn(/^Done$/))
    expect(sent).toEqual([[{ op: 'setMarker', sequence: seq.id, marker: 'a', patch: { kind: 'chapter' } }]])
    fireEvent.doubleClick(btn(/Chapter One/))
    fireEvent.click(kind('Marker'))
    fireEvent.click(btn(/^Done$/))
    expect(sent[1]).toEqual([{ op: 'setMarker', sequence: seq.id, marker: 'b', patch: { kind: 'marker' } }])
    tall.mockRestore()
    rect.mockRestore()
  })

  it('Escape in it keeps nothing; a click elsewhere keeps what was written; nothing new is no edit', () => {
    open([mark('a', 60, 'Old')])
    const write = (value: string) => {
      fireEvent.keyDown(btn(/Marker Old/), { key: 'Enter' })
      fireEvent.change(screen.getByRole('textbox', { name: 'Name' }), { target: { value } })
    }
    write('Mistake')
    fireEvent.keyDown(screen.getByRole('textbox', { name: 'Name' }), { key: 'Escape' })
    expect(sent).toEqual([])
    write('Old')
    fireEvent.mouseDown(document.body)
    expect(sent).toEqual([])
    write('Kept')
    fireEvent.mouseDown(document.body)
    expect(sent).toEqual([[{ op: 'setMarker', sequence: seq.id, marker: 'a', patch: { label: 'Kept' } }]])
  })

  it('from the keyboard: arrows go from marker to marker, comma and full stop move it, Delete removes it', () => {
    open([mark('a', 60, 'A'), mark('b', 210, 'B')])
    // One stop for Tab, whatever their number.
    expect(btn(/Marker A/).tabIndex).toBe(0)
    expect(btn(/Marker B/).tabIndex).toBe(-1)
    fireEvent.keyDown(btn(/Marker A/), { key: 'ArrowRight' })
    expect(st().playhead).toBe(210)
    expect(btn(/Marker B/).tabIndex).toBe(0)
    fireEvent.keyDown(btn(/Marker B/), { key: ',', code: 'Comma' })
    fireEvent.keyUp(btn(/Marker B/), { key: ',' })
    fireEvent.keyDown(btn(/Marker B/), { key: '>', code: 'Period', shiftKey: true })
    fireEvent.keyUp(btn(/Marker B/), { key: '>' })
    fireEvent.keyDown(btn(/Marker B/), { key: 'Delete' })
    expect(sent.map((o) => o[0])).toEqual([
      { op: 'setMarker', sequence: seq.id, marker: 'b', patch: { at: 209 } },
      { op: 'setMarker', sequence: seq.id, marker: 'b', patch: { at: 220 } },
      { op: 'removeMarker', sequence: seq.id, marker: 'b' },
    ])
  })

  it('a held full stop is one edit; a held Delete takes one marker', () => {
    open([mark('a', 60, 'A'), mark('b', 210, 'B')])
    for (let i = 1; i <= 5; i++) {
      fireEvent.keyDown(btn(/Marker A/), { key: '.', code: 'Period', repeat: i > 1 })
      now([mark('a', 60 + i, 'A'), mark('b', 210, 'B')])
    }
    expect(sent).toEqual([])
    fireEvent.keyUp(btn(/Marker A/), { key: '.' })
    expect(sent).toEqual([[{ op: 'setMarker', sequence: seq.id, marker: 'a', patch: { at: 65 } }]])
    sent = []
    fireEvent.keyDown(btn(/Marker A/), { key: 'Delete' })
    now([mark('b', 210, 'B')])
    fireEvent.keyDown(btn(/Marker B/), { key: 'Delete', repeat: true })
    expect(sent).toEqual([[{ op: 'removeMarker', sequence: seq.id, marker: 'a' }]])
  })

  it('what was not changed in it follows an agent’s edit and does not take it back', () => {
    open([mark('a', 60, 'Old')])
    fireEvent.doubleClick(btn(/Marker/))
    now([mark('a', 60, 'Agent name')])
    const field = screen.getByRole('textbox', { name: 'Name' }) as HTMLInputElement
    expect(field.value).toBe('Agent name')
    fireEvent.keyDown(field, { key: 'Enter' })
    expect(sent).toEqual([])
    fireEvent.doubleClick(btn(/Marker/))
    fireEvent.click(screen.getByRole('radio', { name: 'Red' }))
    now([mark('a', 60, 'Another')])
    fireEvent.keyDown(screen.getByRole('textbox', { name: 'Name' }), { key: 'Enter' })
    expect(sent).toEqual([[{ op: 'setMarker', sequence: seq.id, marker: 'a', patch: { color: '#a8433f' } }]])
  })

  it('while an agent works a marker still takes the playhead, and nothing else', () => {
    open([mark('a', 60)])
    act(() => useStudio.setState({ agentWork: { editing: [{ actor: 'x', runId: 'r', description: '', sinceSec: 0 }], stopped: null } }))
    down(btn(/Marker/), 60)
    move(155)
    up(155)
    fireEvent.doubleClick(btn(/Marker/))
    fireEvent.keyDown(btn(/Marker/), { key: 'Delete' })
    expect(st().playhead).toBe(60)
    expect(sent).toEqual([])
    expect(useMarks.getState().open).toBeNull()
  })
})

describe('the range on the ruler', () => {
  it('its ends are sliders: the arrows move them a frame, with Shift ten, and Delete clears the range', () => {
    open([])
    act(() => useStudio.setState({ range: { in: 60, out: 210 } }))
    const start = screen.getByRole('slider', { name: 'In point' })
    expect(start.getAttribute('aria-valuetext')).toBe('00:00:02:00')
    fireEvent.keyDown(start, { key: 'ArrowRight' })
    fireEvent.keyDown(screen.getByRole('slider', { name: 'Out point' }), { key: 'ArrowLeft', shiftKey: true })
    expect(st().range).toEqual({ in: 61, out: 200 })
    fireEvent.keyDown(start, { key: 'Delete' })
    expect(st().range).toBeNull()
    expect(sent).toEqual([])
  })

  it('an end is dragged, never past the other; Escape puts it back', () => {
    open([])
    act(() => useStudio.setState({ range: { in: 60, out: 210 } }))
    const start = screen.getByRole('slider', { name: 'In point' })
    down(start, 62)
    move(152)
    up(152)
    expect(st().range).toEqual({ in: 150, out: 210 })
    down(start, 150)
    move(390)
    expect(screen.getByRole('slider', { name: 'In point' }).getAttribute('aria-valuenow')).toBe('209')
    fireEvent.keyDown(window, { key: 'Escape' })
    expect(st().range).toEqual({ in: 150, out: 210 })
  })
})

describe('following the playhead', () => {
  const v = { startFrame: 0, framesPerPx: 1, scrollY: 0 }
  it('turns to a page that starts just before the playhead; backwards, to one that ends just after it', () => {
    expect(inSight(v, 400, 400)).toBe(true)
    expect(pageTo(v, 400, 300, 'forward')).toBe(v)
    expect(pageTo(v, 400, 401, 'forward').startFrame).toBe(381)
    expect(pageTo({ ...v, startFrame: 1000 }, 400, 999, 'back').startFrame).toBe(619)
    expect(pageTo(v, 400, 1000, 'jump').startFrame).toBe(800)
    expect(pageTo({ ...v, startFrame: 500 }, 400, 3, 'forward').startFrame).toBe(0)
  })

  it('while playing the view moves on when the playhead leaves it, not after the user scrolled away', () => {
    open([])
    act(() => useStudio.setState({ playing: true, playhead: 390 }))
    act(() => st().setPlayhead(401))
    expect(view.startFrame).toBe(381)
    act(() => setView((o) => ({ ...o, startFrame: 1500 })))
    act(() => st().setPlayhead(402))
    expect(view.startFrame).toBe(1500)
    // Back in sight, by hand: it is followed again.
    act(() => setView((o) => ({ ...o, startFrame: 300 })))
    act(() => st().setPlayhead(701))
    expect(view.startFrame).toBe(681)
    // The next playback starts by showing where it plays.
    act(() => setView((o) => ({ ...o, startFrame: 1500 })))
    act(() => useStudio.setState({ playing: false }))
    act(() => useStudio.setState({ playing: true }))
    expect(view.startFrame).toBe(681)
  })

  it('paused, a playhead moved out of sight is brought to the middle; a scroll by hand stays', () => {
    open([])
    act(() => st().setPlayhead(1000))
    expect(view.startFrame).toBe(800)
    act(() => setView((o) => ({ ...o, startFrame: 0 })))
    expect(view.startFrame).toBe(0)
  })
})

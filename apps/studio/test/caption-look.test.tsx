// @vitest-environment jsdom
// How captions look: the preview draws a look with the drawing the render shares, and the inspector sets it for one line
// or for the whole track.
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react'
import { createPortal } from 'react-dom'
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import * as P from '@ovs/project'
import type { CaptionLook, Op, Track } from '@ovs/project'
import { MESSAGES } from '../src/i18n/prefs'
import { HUMAN, useStudio } from '../src/store'
import { layersAt } from '../src/preview/player'
import { addLinePlan } from '../src/words/addLine'
import { CaptionInspector } from '../src/words/CaptionInspector'
import { CaptionLayer } from '../src/words/CaptionLayer'
import { PRESETS, presetLook } from '../src/words/look'
import { refused } from './publicOps'

type Line = P.CaptionItem
const cap = (id: string, start: number, look?: CaptionLook): Line => ({ id, type: 'caption', start, version: 1, duration: 30, text: id, style: 'default', ...(look ? { look } : {}) })
const track = (id: string, items: Track['items'], o: Partial<Track> = {}): Track => ({ id, kind: 'caption', name: id, muted: false, items, ...o })
const first = useStudio.getState()
let edits: { name: string | undefined; ops: Op[] }[]

function open(selection: string[], ...tracks: Track[]) {
  const made = P.createProject('T')
  const seq = { ...made.sequence, tracks }
  edits = []
  useStudio.setState({
    ...first,
    project: made.project,
    sequences: new Map([[seq.id, seq]]),
    currentSequence: seq.id,
    selection,
    applyLocal: async (ops: Op[], name?: string) => {
      expect(refused(ops)).toBeNull()
      const s = useStudio.getState()
      const done = P.applyOps({ project: s.project!, sequences: s.sequences }, ops, HUMAN, new Map())
      if (!done.ok) throw new Error(done.error.message)
      edits.push({ name, ops })
      useStudio.setState({ sequences: done.state.sequences })
    },
  } as never)
  const shown = render(<CaptionInspector />)
  // The choice between track and line outlives the panel: every test starts on the track.
  const all = screen.queryByRole('radio', { name: 'Whole track' })
  if (all) fireEvent.click(all)
  return shown
}
const now = () => {
  const s = useStudio.getState()
  return s.sequences.get(s.currentSequence!)!
}
const lookNow = (id: string) => (now().tracks.flatMap((t) => t.items).find((i) => i.id === id) as Line).look
beforeEach(() => localStorage.clear())
afterEach(() => {
  cleanup()
  useStudio.setState(first, true)
})

describe('the preview of a caption', () => {
  it('has the look the resolver gives, and none when there is none', () => {
    const made = P.createProject('T')
    const seq = { ...made.sequence, tracks: [track('K', [cap('a', 0)], { look: { size: 40 } }), track('L', [cap('b', 0)])] }
    const src = { project: made.project, sequences: new Map([[seq.id, seq]]), currentSequence: seq.id }
    expect(layersAt(0, src).map((l) => (l.type === 'caption' ? l.look : 0))).toEqual([{ size: 40 }, undefined])
  })

  it('is drawn at the size of the project and scaled to the stage', () => {
    const { container, rerender } = render(<CaptionLayer text="안녕" look={{ size: 80 }} z={3} W={1920} H={1080} stageW={960} />)
    const frame = container.firstElementChild as HTMLElement
    expect(frame.style.transform).toBe('scale(0.5)')
    expect(frame.style.width).toBe('1920px')
    expect(frame.textContent).toBe('안녕')
    expect(container.innerHTML).toMatch(/font-size: 80px/)
    rerender(<CaptionLayer text="둘" look={{}} z={3} W={1920} H={1080} stageW={960} />)
    expect(frame.textContent).toBe('둘')
    expect(container.innerHTML).toMatch(/font-size: 56px/)
  })
})

describe('a line that comes on while the video plays', () => {
  it('is drawn again once its place on the stage has it: before that no letter has a size', async () => {
    const place = document.createElement('div')
    render(createPortal(<CaptionLayer text="later" look={{}} z={3} W={1920} H={1080} stageW={960} />, place))
    const drawn = place.querySelector('.caption-frame > div')!.firstElementChild
    expect(drawn!.textContent).toBe('later')
    document.body.append(place)
    await Promise.resolve()
    expect(place.querySelector('.caption-frame > div')!.firstElementChild).not.toBe(drawn)
    place.remove()
  })
})

describe('a new line', () => {
  const plan = (...tracks: Track[]) => planIn({ width: 1920, height: 1080 }, ...tracks)
  const planIn = (size: { width: number; height: number }, ...tracks: Track[]) => {
    const seq = { ...P.createProject('T').sequence, tracks }
    const made = addLinePlan(seq, null, 0, { fps: 30, ...size })
    if (typeof made === 'string' || 'locked' in made) throw new Error('no line')
    return made.ops
  }
  it('gives an empty track a look, so new captions are the styled ones; a track with old lines keeps theirs', () => {
    expect(plan(track('K', []))[0]).toMatchObject({ op: 'setTrack', track: 'K', patch: { look: {} } })
    expect(plan(track('K', [cap('a', 300)])).map((o) => o.op)).toEqual(['addItem'])
    expect(plan(track('K', [], { look: { size: 40 } })).map((o) => o.op)).toEqual(['addItem'])
    expect(plan()[0]).toMatchObject({ op: 'addTrack', patch: { look: {} } })
    expect((plan()[0] as { patch: { look: object } }).patch.look).toEqual({})
  })
  it('of a tall picture stands higher, clear of what the apps lay over its foot; a square one as ever', () => {
    const tall = { width: 1080, height: 1920 }
    expect(planIn(tall)[0]).toMatchObject({ op: 'addTrack', patch: { look: { dy: -230 } } })
    expect(planIn(tall, track('K', []))[0]).toMatchObject({ op: 'setTrack', patch: { look: { dy: -230 } } })
    // What is there stays as it is.
    expect(planIn(tall, track('K', [], { look: {} })).map((o) => o.op)).toEqual(['addItem'])
    expect((planIn({ width: 1080, height: 1080 })[0] as { patch: { look: object } }).patch.look).toEqual({})
  })
})

describe('the caption inspector', () => {
  it('shows nothing without a caption', () => {
    expect(open([], track('K', [cap('a', 0)])).container.innerHTML).toBe('')
  })

  it('sets the look of the whole track first, and of one line when asked', () => {
    open(['a'], track('K', [cap('a', 0), cap('b', 30)]))
    fireEvent.click(screen.getByRole('radio', { name: 'Top' }))
    expect(edits).toEqual([{ name: 'Caption look', ops: [expect.objectContaining({ op: 'setTrack', track: 'K', patch: { look: { place: 'top' } } })] }])
    fireEvent.click(screen.getByRole('radio', { name: 'This line' }))
    fireEvent.click(screen.getByRole('radio', { name: 'Middle' }))
    expect(lookNow('a')).toEqual({ place: 'middle' })
    expect(lookNow('b')).toBeUndefined()
    expect(now().tracks[0]!.look).toEqual({ place: 'top' })
  })

  it('changes every line chosen in one edit, and puts them back to the look of the track', () => {
    open(['a', 'b'], track('K', [cap('a', 0, { size: 90 }), cap('b', 30), cap('c', 60)], { look: {} }))
    fireEvent.click(screen.getByRole('radio', { name: '2 lines' }))
    fireEvent.click(screen.getByRole('radio', { name: 'Left' }))
    expect(edits).toHaveLength(1)
    expect([lookNow('a'), lookNow('b'), lookNow('c')]).toEqual([{ size: 90, align: 'left' }, { align: 'left' }, undefined])
    fireEvent.click(screen.getByRole('button', { name: 'Same as track' }))
    expect([lookNow('a'), lookNow('b')]).toEqual([undefined, undefined])
  })

  it('a style changes how the words look and leaves where they are', () => {
    open(['a'], track('K', [cap('a', 0)], { look: { place: 'top', dx: 20, width: 60, color: '#ff0000', shadow: true } }))
    fireEvent.click(screen.getByRole('button', { name: 'Box' }))
    const frame = { width: 1920, height: 1080 }
    expect(now().tracks[0]!.look).toEqual({ place: 'top', dx: 20, width: 60, ...presetLook('box', frame) })
    // Each is shown in letters that can be read.
    const shown = [...document.querySelectorAll<HTMLElement>('.words-preset [style*="font-size"]')].map((n) => parseInt(n.style.fontSize))
    expect(shown).toHaveLength(PRESETS.length)
    expect(Math.min(...shown)).toBeGreaterThanOrEqual(16)
    expect(Math.max(...shown)).toBeLessThanOrEqual(28)
  })

  it('a longer name in another language is drawn smaller, to stay on one line of its tile; ours keep their size', () => {
    const presets = MESSAGES.en.words.look.presets
    const size = (name: string): number => {
      const inner = screen.getByRole('button', { name }).querySelector<HTMLElement>('[style*="font-size"]')
      return Number.parseFloat(inner!.style.fontSize)
    }
    open(['a'], track('K', [cap('a', 0)]))
    const yellow = size('Yellow')
    act(() => useStudio.setState({ lang: 'ko' }))
    expect(size(MESSAGES.ko.words.look.presets.yellow)).toBe(yellow)
    act(() => useStudio.setState({ lang: 'en' }))
    presets.yellow = 'Amarillo claro'
    try {
      cleanup()
      open(['a'], track('K', [cap('a', 0)]))
      expect(size('Amarillo claro')).toBeCloseTo(yellow / 2)
    } finally {
      presets.yellow = 'Yellow'
    }
  })
  it('every style is one the project takes, on a wide and on a tall picture', () => {
    for (const { id } of PRESETS)
      for (const f of [{ width: 1920, height: 1080 }, { width: 1080, height: 1920 }, { width: 160, height: 90 }, { width: 7680, height: 4320 }]) expect(P.CaptionLookSchema.safeParse(presetLook(id, f)).success, `${id} ${f.width}`).toBe(true)
  })

  it('a number is held to what it may be, and one that is no number changes nothing', () => {
    open(['a'], track('K', [cap('a', 0)], { look: {} }))
    const size = screen.getByRole('spinbutton', { name: 'Size' }) as HTMLInputElement
    expect(size.value).toBe('56')
    fireEvent.change(size, { target: { value: '9999' } })
    fireEvent.blur(size)
    expect(now().tracks[0]!.look).toEqual({ size: 400 })
    fireEvent.change(size, { target: { value: '' } })
    fireEvent.blur(size)
    expect(now().tracks[0]!.look).toEqual({ size: 400 })
  })

  it('a locked track takes no edits', () => {
    open(['a'], track('K', [cap('a', 0)], { look: {}, locked: true }))
    expect((screen.getByRole('radio', { name: 'Top' }) as HTMLInputElement).disabled).toBe(true)
    expect((screen.getByRole('button', { name: 'Box' }) as HTMLButtonElement).disabled).toBe(true)
  })
})

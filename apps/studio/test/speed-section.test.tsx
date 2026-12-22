// The Speed section of the Properties card (stage 2 of Open-VFX-Studio-dev
// specs/2026-12-17-effects-keyframes-speed-design.md, "Clip speed"; plans/2026-12-17-clip-speed Task 14): one keyframable
// percentage (keys in speed frames) and Reverse. Every change is one edit through withSpeed and the ops.
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { act, cleanup, fireEvent, render, screen, within } from '@testing-library/react'
import { applyOps, itemEnd, withSpeed, type ClipItem, type Item, type Keyed, type Op } from '@ovs/project'
import { speedKeyFrame, speedTimelineFrame } from '@ovs/project/resolve'
import { PropertiesPanel } from '../src/panels/PropertiesPanel'
import { JobsPanel, jobLine } from '../src/panels/JobsPanel'
import { en } from '../src/i18n/en'
import { ko } from '../src/i18n/ko'
import { useStudio, type Job } from '../src/store'
import { buildFixture } from './fixtures'

let applied: Op[][] = []
const realApply = useStudio.getState().applyLocal

beforeEach(() => {
  applied = []
  const fx = buildFixture()
  // clipB: start 100, source 30..330 (300 frames) of asset b (900 frames, with sound), alone on its track.
  useStudio.setState({
    project: fx.project,
    sequences: fx.sequences,
    currentSequence: fx.seqId,
    playhead: 150,
    selection: ['clipB'],
    lang: 'en',
    agentWork: { editing: [], stopped: null },
    applyLocal: async (ops: Op[]) => {
      applied.push(ops)
    },
  })
})
afterEach(() => {
  cleanup()
  useStudio.setState({ applyLocal: realApply })
})

const seqId = () => useStudio.getState().currentSequence!
const clipB = (): ClipItem => {
  const st = useStudio.getState()
  return st.sequences.get(seqId())!.tracks.flatMap((t) => t.items).find((i) => i.id === 'clipB') as ClipItem
}
/** Changes the shown sequence's tracks, as an applied edit would. */
function editTracks(fn: (items: Item[], trackId: string) => Item[]) {
  const st = useStudio.getState()
  const seq = st.sequences.get(seqId())!
  const tracks = seq.tracks.map((t) => ({ ...t, items: fn(t.items, t.id) }))
  act(() => useStudio.setState({ sequences: new Map([[seq.id, { ...seq, tracks }]]) }))
}
const patchB = (patch: Record<string, unknown>) => editTracks((items) => items.map((i) => (i.id === 'clipB' ? ({ ...i, ...patch } as Item) : i)))
/** clipB at a speed, as the engine would store it (withSpeed, no room). */
const speedB = (speed: Keyed) => editTracks((items) => items.map((i) => (i.id === 'clipB' ? withSpeed(i as ClipItem, speed, null) : i)))
/** Another clip (plain, 100 frames) on clipB's track, starting at `start`. */
const clipAfterB = (start: number) =>
  editTracks((items, trackId) => (trackId === 't2' ? [...items, { ...withSpeed(items[0] as ClipItem, 1, null), id: 'clipC', start, in: 0, out: 100 }] : items))

/** The last edit run through the ops engine on the shown state: each clip's [start, end, in, out] after it. The edit
 *  must apply (no Overlap, no refusal). */
function engineRun(): Record<string, [number, number, number, number]> {
  const st = useStudio.getState()
  const r = applyOps({ project: st.project!, sequences: st.sequences }, applied.at(-1)!, { kind: 'human', name: 'user' }, new Map())
  if (!r.ok) throw new Error(`the engine refused the edit: ${r.error.code}: ${r.error.message}`)
  const out: Record<string, [number, number, number, number]> = {}
  for (const t of r.state.sequences.get(seqId())!.tracks) for (const i of t.items) if (i.type === 'clip') out[i.id] = [i.start, itemEnd(i), i.in, i.out]
  return out
}

const field = () => screen.getByTestId('prop-speed-field') as HTMLInputElement
const type = (v: string) => {
  fireEvent.change(field(), { target: { value: v } })
  fireEvent.keyDown(field(), { key: 'Enter' })
}
const reverse = () => within(screen.getByRole('region', { name: 'Speed' })).getByRole('button', { name: 'Reverse' })

describe('Speed section', () => {
  it('typing 50 makes one setItem with the length doubled', () => {
    render(<PropertiesPanel />)
    expect(field().value).toBe('100')
    type('50')
    expect(applied).toEqual([[{ op: 'setItem', sequence: seqId(), item: 'clipB', patch: { speed: 0.5, speedFrom: 30, duration: 600 }, expect: 1 }]])
    expect(engineRun().clipB).toEqual([100, 700, 30, 330])
  })

  it('a clip followed by another one stops at it', () => {
    clipAfterB(500)
    render(<PropertiesPanel />)
    type('50')
    expect(applied).toEqual([[{ op: 'setItem', sequence: seqId(), item: 'clipB', patch: { speed: 0.5, speedFrom: 30, duration: 400 }, expect: 1 }]])
    // It ends where the next one starts; its source range shortens (no ripple).
    expect(engineRun()).toMatchObject({ clipB: [100, 500, 30, 230], clipC: [500, 600, 0, 100] })
  })

  it('a typed speed is held to 10 % .. 1600 %; the slider ends at 400 %', () => {
    render(<PropertiesPanel />)
    const slider = screen.getByTestId('prop-speed-slider') as HTMLInputElement
    expect([slider.min, slider.max, slider.step]).toEqual(['10', '400', '1'])
    type('5000')
    expect((applied.at(-1)![0] as { patch: { speed: number } }).patch.speed).toBe(16)
    type('1')
    expect((applied.at(-1)![0] as { patch: { speed: number } }).patch.speed).toBe(0.1)
  })

  it('Reverse makes the speed negative and keeps 100 %', () => {
    render(<PropertiesPanel />)
    expect(reverse().getAttribute('aria-pressed')).toBe('false')
    fireEvent.click(reverse())
    expect(applied).toEqual([[{ op: 'setItem', sequence: seqId(), item: 'clipB', patch: { speed: -1, speedFrom: 330, duration: 300 }, expect: 1 }]])
    expect(engineRun().clipB).toEqual([100, 400, 30, 330])
    speedB(-1)
    expect(field().value).toBe('100')
    expect(reverse().getAttribute('aria-pressed')).toBe('true')
    // The percentage is the size; a reversed clip stays reversed.
    type('200')
    expect((applied.at(-1)![0] as { patch: { speed: number } }).patch.speed).toBe(-2)
    // Reverse again: forward at the same size.
    speedB(-2)
    fireEvent.click(reverse())
    expect((applied.at(-1)![0] as { patch: { speed: number } }).patch.speed).toBe(2)
  })

  it('Reverse sits on the rows\' grid, under the slider (its label cell empty)', () => {
    render(<PropertiesPanel />)
    const row = reverse().closest('.prop-row')!
    expect(row).toBeTruthy()
    const first = row.firstElementChild!
    expect(first.classList.contains('prop-label')).toBe(true)
    expect(first.textContent).toBe('')
    expect(row.children[1]!.contains(reverse())).toBe(true)
  })

  it('Reverse flips every key of a ramp', () => {
    speedB({ keys: [{ f: 0, v: 0.5 }, { f: 100, v: 2, ease: 'in' }] })
    render(<PropertiesPanel />)
    fireEvent.click(reverse())
    const patch = (applied[0]![0] as { patch: { speed: Keyed } }).patch
    expect(patch.speed).toEqual({ keys: [{ f: 0, v: -0.5 }, { f: 100, v: -2, ease: 'in' }] })
  })

  it('the diamond on a slowed clip adds a speed key at its speed frame', () => {
    // A start trimmed 6 frames in: speed frames run 6 ahead of the clip's own frames.
    speedB(0.5)
    patchB({ speedCut: 6, start: 100 })
    render(<PropertiesPanel />)
    expect(field().value).toBe('50')
    fireEvent.click(screen.getByTestId('prop-speed-key'))
    const f = speedKeyFrame(clipB(), 150 - 100)
    expect(f).toBe(56)
    const want = withSpeed(clipB(), { keys: [{ f, v: 0.5 }] }, null)
    expect(applied).toEqual([
      [{ op: 'setItem', sequence: seqId(), item: 'clipB', patch: { speed: want.speed, speedFrom: want.speedFrom, speedCut: null, duration: want.duration }, expect: 1 }],
    ])
    // The key stays on the playhead's frame (withSpeed restarts the map and moves the key with it).
    expect(speedTimelineFrame(want, (want.speed as { keys: { f: number }[] }).keys[0]!.f)).toBe(150)
  })

  it('a speed key is shown and jumped to in timeline frames', () => {
    patchB({ speed: { keys: [{ f: 20, v: 0.5 }, { f: 60, v: 0.5 }] }, speedFrom: 30, speedCut: 10, duration: 600 })
    render(<PropertiesPanel />)
    // Playhead 150 is speed frame 60: its key.
    expect(screen.getByTestId('prop-speed-key').getAttribute('aria-pressed')).toBe('true')
    fireEvent.click(screen.getByTestId('prop-speed-prev'))
    expect(useStudio.getState().playhead).toBe(110)
    fireEvent.click(screen.getByTestId('prop-speed-next'))
    expect(useStudio.getState().playhead).toBe(150)
  })

  it('back to 100 % takes speed off in one edit, and the clip ends at the next one when it would run into it', () => {
    speedB(0.5)
    render(<PropertiesPanel />)
    type('100')
    expect(applied.at(-1)).toEqual([{ op: 'setItem', sequence: seqId(), item: 'clipB', patch: { speed: null }, expect: 1 }])
    expect(engineRun().clipB).toEqual([100, 400, 30, 330])
    cleanup()
    // At 2x over 300 frames the clip is 150 long (showing 30..328); a clip right after it leaves no room for 299.
    speedB(2)
    clipAfterB(250)
    render(<PropertiesPanel />)
    type('100')
    expect(applied.at(-1)).toEqual([{ op: 'setItem', sequence: seqId(), item: 'clipB', patch: { speed: null }, expect: 1 }])
    expect(engineRun()).toMatchObject({ clipB: [100, 250, 30, 180], clipC: [250, 350, 0, 100] })
  })

  it('a linked copy ends with its original when going back to 100 % shortens it', () => {
    speedB(2)
    clipAfterB(250)
    // The copy follows its original's timing (the engine mirrors it); it sits on a track of its own.
    const st = useStudio.getState()
    const seq = st.sequences.get(seqId())!
    const copy = { ...clipB(), id: 'copyB', linkedTo: 'clipB' } as Item
    act(() => useStudio.setState({ sequences: new Map([[seq.id, { ...seq, tracks: [...seq.tracks, { id: 't5', kind: 'video', name: 't5', muted: false, items: [copy] }] }]]) }))
    render(<PropertiesPanel />)
    type('100')
    expect(applied.at(-1)).toHaveLength(1)
    expect(engineRun()).toMatchObject({ clipB: [100, 250, 30, 180], copyB: [100, 250, 30, 180] })
  })

  it('touching the slider without moving it, or typing the same speed, changes nothing', () => {
    speedB({ keys: [{ f: 0, v: 0.5 }, { f: 100, v: 2 }] })
    render(<PropertiesPanel />)
    const slider = screen.getByTestId('prop-speed-slider')
    fireEvent.pointerDown(slider)
    fireEvent.pointerUp(slider)
    expect(applied).toEqual([])
    cleanup()
    // A plain clip typed to the 100 % it already plays at: nothing to send.
    speedB(1)
    expect(clipB().speed).toBeUndefined()
    render(<PropertiesPanel />)
    type('100')
    expect(applied).toEqual([])
  })

  it('is there for clips of video and of sound only, not scenes or pictures', () => {
    render(<PropertiesPanel />)
    expect(screen.getByRole('region', { name: 'Speed' })).toBeTruthy()
    // After Effects (which come right after Position and size).
    const headings = [...document.querySelectorAll('.props-panel > section')].map((s) => s.getAttribute('aria-label'))
    expect(headings.indexOf('Speed')).toBe(headings.indexOf('Effects') + 1)
    cleanup()
    useStudio.setState({ selection: ['scene1'] })
    render(<PropertiesPanel />)
    expect(screen.queryByRole('region', { name: 'Speed' })).toBeNull()
    cleanup()
    const st = useStudio.getState()
    const b = st.project!.assets.b!
    useStudio.setState({ selection: ['clipB'], project: { ...st.project!, assets: { ...st.project!.assets, b: { ...b, kind: 'image' } } } })
    render(<PropertiesPanel />)
    expect(screen.getByRole('region', { name: 'Position and size' })).toBeTruthy()
    expect(screen.queryByRole('region', { name: 'Speed' })).toBeNull()
    cleanup()
    useStudio.setState({ project: { ...st.project!, assets: { ...st.project!.assets, b: { ...b, kind: 'audio' } } } })
    render(<PropertiesPanel />)
    expect(screen.getByRole('region', { name: 'Speed' })).toBeTruthy()
  })

  it('waits while an agent works', () => {
    useStudio.setState({ agentWork: { editing: [{ actor: 'Claude', runId: 'r1', description: 'Cut', sinceSec: 1 }], stopped: null } })
    render(<PropertiesPanel />)
    expect(field().disabled).toBe(true)
    expect((reverse() as HTMLButtonElement).disabled).toBe(true)
  })

  it('shows in Korean', () => {
    useStudio.setState({ lang: 'ko' })
    render(<PropertiesPanel />)
    const section = screen.getByRole('region', { name: '속도' })
    expect(within(section).getByRole('group', { name: '속도' })).toBeTruthy()
    expect(within(section).getByRole('button', { name: '역재생' })).toBeTruthy()
  })
})

describe('speed media in the Jobs panel', () => {
  // A reversed preview or a speed sound is made for playback: it reads like a proxy (the clip's file, in the user's
  // language), and the panel counts it among the files being prepared instead of a row per hashed cache file.
  const job = (id: string, state: string, label: string): Job =>
    ({ id, kind: 'speed-preview', label, subject: 'clip.mp4', state, progress: 0.5, etaSec: null, error: null, result: null, log: [] }) as unknown as Job

  it('names the clip, in English and Korean', () => {
    const j = job('s1', 'running', 'Speed sound 0a1b2c.wav')
    expect(jobLine(j, en)).toBe('Preparing clip.mp4 for playback')
    expect(jobLine(j, ko)).toBe('재생 준비: clip.mp4')
  })

  it('is counted with the files being prepared for playback, and gone once made', () => {
    useStudio.setState({ jobs: [job('s1', 'running', 'Speed sound 0a1b2c.wav'), job('s2', 'done', 'Reversed preview 3d4e.mp4')] })
    render(<JobsPanel />)
    expect(screen.queryByText(/Speed sound|Reversed preview/)).toBeNull()
    expect(screen.getByText('Preparing 1 file for playback')).toBeTruthy()
  })
})

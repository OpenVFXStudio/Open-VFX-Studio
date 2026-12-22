// The mixer and its meters (sound/): the numbers, the strips and what a fader does.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, within } from '@testing-library/react'
import type { ClipItem, Op, Sequence, Track } from '@ovs/project'
import { faderDb, faderPart, heardTracks } from '../src/sound/faders'
import { liveSequences, useLive } from '../src/sound/live'
import { meterPart, meterStep, RESTING } from '../src/sound/meter'
import { Mixer } from '../src/sound/Mixer'
import { onCommandKey } from '../src/timeline/commands'
import { useWorkspace } from '../src/workspace/state'
import { useStudio } from '../src/store'
import { buildFixture } from './fixtures'

describe('a meter', () => {
  it('jumps to a peak, falls slowly and keeps the peak line for a moment', () => {
    let r = meterStep(RESTING, 0.5, 0.016)
    expect(r.db).toBeCloseTo(-6.02, 2)
    r = meterStep(r, 0, 0.5)
    expect(r.db).toBeCloseTo(-19.02, 2)
    expect(r.hold).toBeCloseTo(-6.02, 2)
    r = meterStep(r, 0, 1)
    expect(r.hold).toBeLessThan(-6.02)
    for (let i = 0; i < 40; i++) r = meterStep(r, 0, 0.1)
    expect(r).toMatchObject({ db: -Infinity, hold: -Infinity, over: false })
  })
  it('lights up over full scale and stays lit; full scale itself is not over', () => {
    expect(meterStep(RESTING, 1, 0.016).over).toBe(false)
    const r = meterStep(RESTING, 1.2, 0.016)
    expect(r.over).toBe(true)
    expect(meterStep(r, 0, 5).over).toBe(true)
  })
  it('runs from the floor to full scale', () => {
    expect([meterPart(-Infinity), meterPart(-60), meterPart(0), meterPart(6)]).toEqual([0, 0, 1, 1])
    expect(meterPart(-12)).toBeGreaterThan(0.6)
  })
})

describe('a fader', () => {
  it('goes there and back, in tenths of a dB, and holds on to 0', () => {
    for (const db of [-60, -40, -12, -3.5, 0, 6, 12]) expect(faderDb(faderPart(db))).toBeCloseTo(db, 1)
    expect(faderDb(faderPart(0.2))).toBe(0)
  })
})

const clip = (id: string, asset: string, start = 0): ClipItem => ({ id, type: 'clip', start, version: 1, asset, in: 0, out: 30, volumeDb: 0, transform: { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 } })
const track = (id: string, kind: Track['kind'], items: Track['items'], o: Partial<Track> = {}): Track => ({ id, kind, name: id, muted: false, items, ...o })
let sent: Op[][]
let seq: Sequence
beforeEach(() => {
  const fx = buildFixture()
  const a = Object.values(fx.project.assets)[0]!
  const project = { ...fx.project, assets: { v: { ...a, id: 'v', hasAudio: true }, still: { ...a, id: 'still', hasAudio: false }, m: { ...a, id: 'm', kind: 'audio' as const, hasAudio: true } } }
  seq = { ...fx.sequences.get(fx.seqId)!, tracks: [track('V1', 'video', [clip('p', 'v')]), track('V2', 'video', [clip('q', 'still')]), track('Voice', 'audio', [clip('x', 'm')]), track('Music', 'audio', [clip('y', 'm')], { volumeDb: -6, pan: 0.3 }), track('CC', 'caption', [])] }
  sent = []
  useStudio.setState({ project, sequences: new Map([[seq.id, seq]]), currentSequence: seq.id, applyLocal: vi.fn(async (ops: Op[]) => void sent.push(ops)) })
  useLive.setState({ live: null })
})
afterEach(cleanup)
const strip = (name: string) => within(screen.getByRole('group', { name }))

describe('the mixer', () => {
  it('shows sound tracks, then pictures that have sound; captions and silent pictures have no strip', () => {
    expect(heardTracks(seq, useStudio.getState().project!.assets).map((t) => t.track.id)).toEqual(['Voice', 'Music', 'V1'])
  })

  it('a dragged fader is heard at once and is one edit when it is let go', () => {
    render(<Mixer />)
    const fader = strip('Track A2: Music').getByRole('slider', { name: 'Volume' }) as HTMLInputElement
    expect(fader.getAttribute('aria-valuetext')).toBe('-6.0 dB')
    fireEvent.pointerDown(fader)
    for (const db of [-8, -10, -12]) fireEvent.change(fader, { target: { value: String(Math.round(faderPart(db) * 1000)) } })
    expect(sent).toEqual([])
    const heard = liveSequences(useStudio.getState().sequences, useLive.getState().live).get(seq.id)!.tracks[3]!
    expect(heard.volumeDb).toBeCloseTo(-12, 0)
    expect(heard.pan).toBe(0.3)
    fireEvent.pointerUp(fader)
    expect(sent).toEqual([[{ op: 'setTrack', sequence: seq.id, track: 'Music', patch: { volumeDb: heard.volumeDb } }]])
    expect(useLive.getState().live).toBeNull()
  })

  it('goes back to the middle and to 0 dB on a double click, and moves by keys', () => {
    render(<Mixer />)
    const music = strip('Track A2: Music')
    fireEvent.doubleClick(music.getByRole('slider', { name: 'Left / right' }))
    fireEvent.doubleClick(music.getByRole('slider', { name: 'Volume' }))
    const voice = strip('Track A1: Voice').getByRole('slider', { name: 'Volume' })
    fireEvent.keyDown(voice, { key: 'ArrowDown' })
    fireEvent.keyDown(voice, { key: 'ArrowDown' })
    fireEvent.keyUp(voice, { key: 'ArrowDown' })
    expect(sent.map((o) => (o[0] as { patch: object }).patch)).toEqual([{ pan: 0 }, { volumeDb: 0 }, { volumeDb: -1 }])
  })

  it('takes a level in numbers, and sets the master', () => {
    render(<Mixer />)
    const field = strip('Master').getByRole('textbox', { name: 'Volume in dB' })
    fireEvent.change(field, { target: { value: '-3,5' } })
    fireEvent.keyDown(field, { key: 'Enter' })
    expect(sent).toEqual([[{ op: 'setMaster', sequence: seq.id, volumeDb: -3.5 }]])
    fireEvent.change(field, { target: { value: '99' } })
    fireEvent.keyDown(field, { key: 'Escape' })
    fireEvent.blur(field)
    expect(sent).toHaveLength(1)
  })

  it('has the switches of the track headers', () => {
    render(<Mixer />)
    fireEvent.click(strip('Track A1: Voice').getByRole('button', { name: 'Hear only track Voice' }))
    fireEvent.click(strip('Track A1: Voice').getByRole('button', { name: /mute/i }))
    expect(sent.map((o) => (o[0] as { patch: object }).patch)).toEqual([{ solo: true }, { muted: true }])
  })

  it('a locked track keeps its faders where they are', () => {
    useStudio.setState({ sequences: new Map([[seq.id, { ...seq, tracks: seq.tracks.map((t) => (t.id === 'Voice' ? { ...t, locked: true } : t)) }]]) })
    render(<Mixer />)
    expect((strip('Track A1: Voice').getByRole('slider', { name: 'Volume' }) as HTMLInputElement).disabled).toBe(true)
  })

  it('opens and closes by its command', () => {
    useWorkspace.getState().setUnder(null)
    act(() => onCommandKey(new KeyboardEvent('keydown', { key: 'M', code: 'KeyM', shiftKey: true })))
    expect(useWorkspace.getState().under).toBe('mixer')
    act(() => onCommandKey(new KeyboardEvent('keydown', { key: 'M', code: 'KeyM', shiftKey: true })))
    expect(useWorkspace.getState().under).toBe(null)
  })
})

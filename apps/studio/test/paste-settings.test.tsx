// Paste settings on the screen: Alt+V after a copy, the dialog's ticks (kept for the next time), and one edit that puts
// them on every chosen clip.
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import type { Item, Op } from '@ovs/project'
import { t } from '../src/i18n'
import { useStudio } from '../src/store'
import * as edit from '../src/timeline/act'
import { command, onCommandKey } from '../src/timeline/commands'
import { PasteDialog } from '../src/timeline/PasteDialog'
import { closePasteSettings, keptTicks } from '../src/timeline/pasteSettings'
import { buildFixture } from './fixtures'

let applied: { ops: Op[]; name?: string }[] = []
const realApply = useStudio.getState().applyLocal
const T = { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 }

function put(id: string, patch: Record<string, unknown>) {
  const st = useStudio.getState()
  const seq = st.sequences.get(st.currentSequence!)!
  const tracks = seq.tracks.map((x) => ({ ...x, items: x.items.map((i) => (i.id === id ? ({ ...i, ...patch } as Item) : i)) }))
  useStudio.setState({ sequences: new Map([[seq.id, { ...seq, tracks }]]) })
}
beforeEach(() => {
  localStorage.clear()
  applied = []
  const fx = buildFixture()
  useStudio.setState({ project: fx.project, sequences: fx.sequences, currentSequence: fx.seqId, playhead: 0, selection: ['clipB'], clipboard: null, linking: false, lang: 'en', agentWork: { editing: [], stopped: null }, applyLocal: async (ops: Op[], name?: string) => void applied.push({ ops, ...(name ? { name } : {}) }) })
  put('clipB', { transform: { ...T, x: 40, opacity: { keys: [{ f: 30, v: 0 }, { f: 50, v: 1 }] } }, color: { exposure: 1 }, volumeDb: -6 })
  window.addEventListener('keydown', onCommandKey)
})
afterEach(() => {
  window.removeEventListener('keydown', onCommandKey)
  closePasteSettings()
  cleanup()
  useStudio.setState({ applyLocal: realApply })
})
const box = (name: string) => screen.getByRole<HTMLInputElement>('checkbox', { name: new RegExp(`^${name}`) })
const altV = () => fireEvent.keyDown(document.body, { key: 'v', code: 'KeyV', altKey: true })
const patches = () => applied.at(-1)!.ops.map((o) => (o as unknown as { patch: Record<string, unknown> }).patch)

describe('Paste settings', () => {
  it('is not there until a clip with settings of its own was copied', () => {
    expect(command('pasteSettings').enabled(useStudio.getState())).toBe(false)
    useStudio.setState({ selection: ['clipA'] })
    put('clipA', { transform: T, volumeDb: 0 })
    edit.copy()
    expect(command('pasteSettings').enabled(useStudio.getState())).toBe(false)
    useStudio.setState({ selection: ['clipB'] })
    edit.copy()
    useStudio.setState({ selection: [] })
    expect(command('pasteSettings').enabled(useStudio.getState())).toBe(false)
    useStudio.setState({ selection: ['clipA'] })
    expect(command('pasteSettings').enabled(useStudio.getState())).toBe(true)
  })

  it('Alt+V asks which parts; Paste makes one edit with the ticked ones', () => {
    render(<PasteDialog />)
    edit.copy()
    useStudio.setState({ selection: ['clipA'] })
    altV()
    expect(screen.getByRole('dialog', { name: t().pasted.title })).toBeTruthy()
    expect([box('Place').checked, box('Colour').checked, box('Keyframes').checked]).toEqual([true, true, true])
    // Nothing to take: grey and not ticked, and Speed is not ticked at first.
    expect([box('Crop').disabled, box('Crop').checked, box('Speed').checked]).toEqual([true, false, false])
    fireEvent.click(box('Colour'))
    fireEvent.click(screen.getByRole('button', { name: t().pasted.go }))
    expect(applied).toHaveLength(1)
    expect(applied[0]!.name).toBe('Paste settings')
    expect(patches()[0]).toMatchObject({ transform: { x: 40 }, volumeDb: -6 })
    expect(patches()[0]).not.toHaveProperty('color')
    expect((patches()[0] as { transform: { opacity: unknown } }).transform.opacity).toHaveProperty('keys')
  })

  it('remembers the ticks, also of a part that is grey this time', () => {
    render(<PasteDialog />)
    edit.copy()
    useStudio.setState({ selection: ['clipA'] })
    altV()
    fireEvent.click(box('Colour'))
    fireEvent.click(box('Keyframes'))
    fireEvent.keyDown(screen.getByRole('dialog'), { key: 'Escape' })
    expect(applied).toHaveLength(0)
    const kept = keptTicks()
    expect([kept.has('color'), kept.has('keys'), kept.has('crop'), kept.has('speed')]).toEqual([false, false, true, false])
    altV()
    expect(box('Colour').checked).toBe(false)
    // Without keys: the value under the playhead when it was copied (it was not on the clip: the middle one).
    fireEvent.click(screen.getByRole('button', { name: t().pasted.go }))
    expect((patches()[0] as { transform: { opacity: unknown } }).transform.opacity).toBe(1)
  })

  it('Keyframes is grey when none of the ticked parts has any', () => {
    render(<PasteDialog />)
    edit.copy()
    useStudio.setState({ selection: ['clipA'] })
    altV()
    expect(box('Keyframes').disabled).toBe(false)
    fireEvent.click(box('Opacity'))
    expect(box('Keyframes').disabled).toBe(true)
  })
})

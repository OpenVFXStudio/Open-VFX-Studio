// Exchange a clip's file on the screen: which clip a file can go in, the question when it is too short, and what is said
// about what belonged to the old picture. The plan itself: packages/project plan cases.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import type { Asset, Item, Op } from '@ovs/project'
import { t } from '../src/i18n'
import { useStudio } from '../src/store'
import { command } from '../src/timeline/commands'
import { closeExchange, clipFor, exchange, useExchange } from '../src/timeline/exchange'
import { ExchangeDialog } from '../src/timeline/ExchangeDialog'
import { buildFixture } from './fixtures'

let applied: { ops: Op[]; name?: string }[] = []
const showToast = vi.fn()
const real = useStudio.getState()
const x = () => t().pasted.exchange

const items = () => useStudio.getState().sequences.get(useStudio.getState().currentSequence!)!.tracks.flatMap((k) => k.items)
const the = (id: string) => items().find((i) => i.id === id)! as Item & { type: 'clip' }
function put(id: string, patch: Record<string, unknown>) {
  const st = useStudio.getState()
  const seq = st.sequences.get(st.currentSequence!)!
  const tracks = seq.tracks.map((k) => ({ ...k, items: k.items.map((i) => (i.id === id ? ({ ...i, ...patch } as Item) : i)) }))
  useStudio.setState({ sequences: new Map([[seq.id, { ...seq, tracks }]]) })
}
function file(id: string, over: Partial<Asset>): Asset {
  const st = useStudio.getState()
  const a = { ...st.project!.assets[the('clipA').asset]!, id, path: `media/${id}.mp4`, ...over } as Asset
  useStudio.setState({ project: { ...st.project!, assets: { ...st.project!.assets, [id]: a } } })
  return a
}
beforeEach(() => {
  applied = []
  showToast.mockClear()
  const fx = buildFixture()
  useStudio.setState({ project: fx.project, sequences: fx.sequences, currentSequence: fx.seqId, playhead: 0, selection: ['clipA'], linking: true, lang: 'en', agentWork: { editing: [], stopped: null }, showToast, applyLocal: async (ops: Op[], name?: string) => void applied.push({ ops, ...(name ? { name } : {}) }) })
})
afterEach(() => {
  closeExchange()
  cleanup()
  useStudio.setState({ applyLocal: real.applyLocal, showToast: real.showToast })
})
const patch = () => (applied.at(-1)!.ops.at(-1) as unknown as { patch: Record<string, unknown> }).patch

describe('Exchange a clip’s file', () => {
  it('is for one clip and a file it can show', () => {
    const long = file('long', { durationFrames: 9999 })
    const song = file('song', { kind: 'audio', hasAudio: true, durationFrames: 9999 })
    const s = useStudio.getState
    expect(clipFor(s(), long)).toBe('clipA')
    expect(clipFor(s(), song)).toBeNull()
    expect(clipFor(s(), { ...long, missing: true })).toBeNull()
    useStudio.setState({ selection: ['clipA', 'clipB'] })
    expect(clipFor(s(), long)).toBeNull()
    useStudio.setState({ selection: [] })
    expect(clipFor(s(), long)).toBeNull()
    // In a browser there is no picker: the file comes from Media.
    expect(command('exchange').enabled(s())).toBe(false)
  })

  it('one edit, with a name; nothing is said when nothing was lost', () => {
    file('long', { durationFrames: 9999 })
    exchange('clipA', 'long')
    expect(applied).toHaveLength(1)
    expect(applied[0]!.name).toBe('Replace clip')
    expect(patch()).toMatchObject({ asset: 'long', in: 0 })
    expect(showToast).not.toHaveBeenCalled()
  })

  it('starts where the file’s marked part does', () => {
    file('marked', { durationFrames: 9999, marks: { in: 4, out: 5 } })
    exchange('clipA', 'marked')
    expect(patch()).toMatchObject({ asset: 'marked', in: 4 * useStudio.getState().project!.fps })
  })
  it('says what was made for the old picture and is gone', () => {
    file('long', { durationFrames: 9999 })
    put('clipA', { steady: { amount: 0.5, zoom: 1.1 }, sound: { clean: 1 } })
    exchange('clipA', 'long')
    expect(showToast.mock.calls.at(-1)![0]).toBe(x().takenOff([x().taken.steady, x().taken.noise]))
  })

  it('asks when the file is too short: shorten, slow down or leave it', () => {
    const c = the('clipA')
    const need = c.out - c.in
    file('tiny', { durationFrames: need / 2 })
    render(<ExchangeDialog />)
    const open = () => {
      exchange('clipA', 'tiny')
      return screen.findByRole('dialog', { name: x().short })
    }
    return open()
      .then((d) => {
        expect(d.textContent).toContain('tiny.mp4')
        expect(applied).toHaveLength(0)
        fireEvent.click(screen.getByRole('button', { name: t().conversations.cancel }))
        expect(useExchange.getState().short).toBeNull()
        return open()
      })
      .then(() => {
        fireEvent.click(screen.getByRole('button', { name: x().slow }))
        expect(patch()).toMatchObject({ asset: 'tiny', speed: 0.5, duration: need })
        return open()
      })
      .then(() => {
        fireEvent.click(screen.getByRole('button', { name: x().cut }))
        expect(patch()).toMatchObject({ asset: 'tiny', in: 0, out: need / 2 })
      })
  })
})

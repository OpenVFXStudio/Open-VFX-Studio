// Motion blur in transitions, in the preview: what the stage draws for one frame, which is also what the render's
// parity test gets (crates/ovs-render/tests/motion_blur.rs).
import { readFileSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { renderToStaticMarkup } from 'react-dom/server'
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react'
import { afterEach, describe, expect, it } from 'vitest'
import type { ClipItem, Op, Transition } from '@ovs/project'
import { cutLook, cutProgress, cutScale, cutStep, type CutSettings, type LayerCut } from '@ovs/project/cuts'
import { CutInspector } from '../src/panels/CutInspector'
import { CutStage } from '../src/preview/CutStage'
import { useStudio } from '../src/store'
import { buildFixture } from './fixtures'

const [W, H] = [320, 180]
/** Frame `frame` of a transition 12 frames long, by the stage itself, with nothing in its two sides. */
function drawn(kind: string, settings: CutSettings, frame: number) {
  const cut = (side: 'from' | 'to'): LayerCut => ({ id: 't', kind, side, start: 0, end: 12, settings }) as LayerCut
  const look = cutLook(kind, settings, cutProgress(cut('from'), frame), cutStep(cut('from')))
  const markup = renderToStaticMarkup(<CutStage groups={[{ key: 't@0', z: 0, blend: 'normal', look }]} stageW={W} stageH={H}>{null}</CutStage>)
  return { from: cutScale(cut('from'), frame), to: cutScale(cut('to'), frame), markup }
}
const CASES: Array<[string, CutSettings, number]> = [
  ['push', { motionBlur: 50 }, 5],
  ['push', { direction: 'down', motionBlur: 100 }, 6],
  ['push', { direction: 'right', motionBlur: 100 }, 1],
  ['whip', { direction: 'right', motionBlur: 100 }, 4],
  ['wipe', { motionBlur: 100 }, 4],
  ['wipe', { direction: 'up-left', softness: 20, motionBlur: 100 }, 7],
  ['zoom', { motionBlur: 50 }, 3],
  ['zoom', { amount: 300, motionBlur: 100 }, 5],
  ['zoom', { amount: 200, motionBlur: 100 }, 9],
]

describe('motion blur in the inspector', () => {
  const realApply = useStudio.getState().applyLocal
  afterEach(() => {
    cleanup()
    useStudio.setState({ applyLocal: realApply, cuts: [] })
  })
  const open = (kind: string, sent: Op[][], lang: 'en' | 'ko' = 'en') => {
    const fx = buildFixture()
    const seq = fx.sequences.get(fx.seqId)!
    const track = seq.tracks.find((t) => t.items.some((i) => i.id === 'clipB'))!
    const clip = { ...(track.items.find((i) => i.id === 'clipB') as ClipItem), start: 0, in: 20, out: 60 }
    const transition: Transition = { to: 'after', kind, length: 10 }
    const tracks = [{ ...track, items: [{ ...clip, transition }, { ...clip, id: 'after', start: 40 }] }]
    act(() => useStudio.setState({ project: fx.project, sequences: new Map([[seq.id, { ...seq, tracks }]]), currentSequence: seq.id, selection: [], cuts: ['clipB'], lang, agentWork: { editing: [], stopped: null }, applyLocal: async (ops: Op[]) => void sent.push(ops) }))
    render(<CutInspector />)
  }
  it('is one number of the transitions that move, 0 until it is set', () => {
    const sent: Op[][] = []
    open('push', sent)
    const field = screen.getByTestId('prop-cut-motionBlur-field') as HTMLInputElement
    expect(field.value).toBe('0')
    expect(screen.getByText('Motion blur')).toBeTruthy()
    fireEvent.change(field, { target: { value: '50' } })
    fireEvent.keyDown(field, { key: 'Enter' })
    expect(JSON.stringify(sent.at(-1))).toContain('"settings":{"motionBlur":50}')
  })
  it('is not there for a dissolve, and has its Korean name', () => {
    open('dissolve', [])
    expect(screen.queryByText('Motion blur')).toBeNull()
    cleanup()
    open('zoom', [], 'ko')
    expect(screen.getByText('움직임 흐림')).toBeTruthy()
  })
})

describe('motion blur on the stage', () => {
  /** The file holds what is drawn now. UPDATE_CUT=1 writes it again. */
  it('is what the parity test is given', () => {
    const file = join(process.cwd(), 'conformance/cut/motion-blur.json').replace(/apps[\\/]studio[\\/]/, '')
    const rows = CASES.map(([kind, settings, frame]) => ({ kind, settings, frame, ...drawn(kind, settings, frame) }))
    const text = `[\n${rows.map((r) => `  ${JSON.stringify(r)}`).join(',\n')}\n]\n`
    if (process.env.UPDATE_CUT) writeFileSync(file, text)
    expect(readFileSync(file, 'utf8').replace(/\r\n/g, '\n')).toBe(text)
  })

  it('draws a transition without it as before, and only the side that shows of a zoom', () => {
    expect(drawn('push', {}, 5).markup).not.toContain('<filter')
    expect(drawn('zoom', {}, 5).markup).not.toContain('<filter')
    const early = drawn('zoom', { motionBlur: 100 }, 2).markup
    expect(early).toContain('id="ovs-cut-0-from"')
    expect(early).not.toContain('ovs-cut-0-to')
    const middle = drawn('zoom', { motionBlur: 100 }, 5).markup
    expect(middle.match(/<feDisplacementMap/gi)).toHaveLength(8)
  })
})

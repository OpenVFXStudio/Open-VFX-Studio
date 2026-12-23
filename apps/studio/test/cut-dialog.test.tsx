// "Cut it from the video" (words/CutDialog.tsx): the cut goes where the core hears the words end.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import type { Op } from '@ovs/project'
import { useStudio } from '../src/store'
import { CutDialog } from '../src/words/CutDialog'
import { linesOf } from '../src/words/lines'
import { buildFixture } from './fixtures'

const sent: Op[][] = []
const realApply = useStudio.getState().applyLocal
let answer: () => Response
const asked = vi.fn()
beforeEach(() => {
  sent.length = 0
  asked.mockClear()
  vi.stubGlobal('fetch', async (url: string, init?: RequestInit) => {
    if (String(url).includes('cut-edges')) asked(JSON.parse(String(init!.body)))
    return answer()
  })
  const fx = buildFixture()
  useStudio.setState({ project: fx.project, sequences: fx.sequences, currentSequence: fx.seqId, selection: [], playhead: 0, lang: 'en', agentWork: { editing: [], stopped: null }, applyLocal: async (ops: Op[]) => void sent.push(ops) })
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
  useStudio.setState({ applyLocal: realApply, project: null, sequences: new Map(), currentSequence: null })
})

/** The fixture's one line, 120 to 180, cut from the video. */
async function cut() {
  const s = useStudio.getState()
  const lines = linesOf(s.sequences.get(s.currentSequence!)!.tracks, null)
  render(<CutDialog lines={lines} onClose={() => {}} />)
  fireEvent.click(screen.getByRole('button', { name: 'Cut' }))
  await waitFor(() => expect(sent).toHaveLength(1))
  return sent[0]!
}

describe('cutting a line from the video', () => {
  it('goes where the core hears it end, with a frame of fade at the join', async () => {
    answer = () => new Response(JSON.stringify({ ranges: [{ start: 117, end: 183 }] }), { status: 200 })
    const ops = await cut()
    expect(asked).toHaveBeenCalledWith(expect.objectContaining({ ranges: [{ start: 120, end: 180 }] }))
    expect(ops).toContainEqual(expect.objectContaining({ op: 'splitItem', item: 'clipB', at: 117 }))
    expect(ops).toContainEqual(expect.objectContaining({ op: 'setItem', item: 'clipB', patch: { soundFadeOut: 1 } }))
    expect(ops.filter((o) => 'item' in o && o.item === 'cap1').map((o) => o.op)).toEqual(['deleteItem'])
    expect(useStudio.getState().playhead).toBe(117)
  })

  it('without an answer it goes by the times of the line', async () => {
    answer = () => new Response('{}', { status: 500 })
    expect(await cut()).toContainEqual(expect.objectContaining({ op: 'splitItem', item: 'clipB', at: 120 }))
  })
})

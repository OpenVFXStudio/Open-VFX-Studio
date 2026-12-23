// @vitest-environment jsdom
// The word being said, in the inspector of a caption: how it stands out, and the two ways lines get the times of their
// words: shared out evenly, or heard by a speech model that is installed.
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import * as P from '@ovs/project'
import type { Op, Track } from '@ovs/project'
import { api } from '../src/api'
import { forgetModels, useNeeds } from '../src/needs/state'
import { HUMAN, useStudio } from '../src/store'
import { CaptionInspector } from '../src/words/CaptionInspector'
import { refused } from './publicOps'

const cap = (id: string, start: number, text = 'one two'): P.CaptionItem => ({ id, type: 'caption', start, version: 1, duration: 30, text, style: 'default' })
const track = (items: Track['items'], o: Partial<Track> = {}): Track => ({ id: 'K', kind: 'caption', name: 'K', muted: false, items, ...o })
const first = useStudio.getState()
let edits: (string | undefined)[]
let models: unknown[]

async function open(selection: string[], ...tracks: Track[]) {
  const made = P.createProject('T')
  const seq = { ...made.sequence, tracks }
  edits = []
  const talk = { id: 'talk', path: 'talk.wav', kind: 'audio', duration: 900, srcFps: null, width: null, height: null, hasAudio: true }
  useStudio.setState({
    ...first,
    project: { ...made.project, assets: { talk } },
    sequences: new Map([[seq.id, seq]]),
    currentSequence: seq.id,
    selection,
    applyLocal: async (ops: Op[], name?: string) => {
      expect(refused(ops)).toBeNull()
      const s = useStudio.getState()
      const done = P.applyOps({ project: s.project!, sequences: s.sequences }, ops, HUMAN, new Map())
      if (!done.ok) throw new Error(done.error.message)
      edits.push(name)
      useStudio.setState({ sequences: done.state.sequences })
    },
  } as never)
  await act(async () => void render(<CaptionInspector />))
  fireEvent.click(screen.getByRole('radio', { name: 'Whole track' }))
}
const line = (id: string) => {
  const s = useStudio.getState()
  return s.sequences.get(s.currentSequence!)!.tracks.flatMap((t) => t.items).find((i) => i.id === id) as P.CaptionItem
}
const look = () => {
  const s = useStudio.getState()
  return s.sequences.get(s.currentSequence!)!.tracks.find((t) => t.id === 'K')!.look
}
const speech = { id: 'hears', name: 'Hears', kind: 'captions', installed: true, inputs: [{ id: 'sound', type: 'asset', label: 'Sound' }] }
beforeEach(() => {
  models = []
  forgetModels()
  vi.spyOn(api, 'get').mockImplementation((async () => ({ gpu: { vendor: 'none', name: '', vramGb: 0 }, models })) as never)
})
afterEach(() => {
  cleanup()
  vi.restoreAllMocks()
  useStudio.setState(first, true)
})

describe('the word being said', () => {
  it('stands out in a colour, a box or a size, with the words as they are said when asked', async () => {
    await open(['a'], track([cap('a', 0)], { look: {} }))
    expect(screen.queryByText(/no word times/)).toBeNull()
    fireEvent.click(screen.getByRole('radio', { name: 'Box' }))
    fireEvent.click(screen.getByRole('checkbox', { name: 'Word by word' }))
    expect(look()).toEqual({ spoken: 'box', reveal: true })
    fireEvent.click(screen.getByRole('radio', { name: 'None' }))
    expect(look()).toEqual({ spoken: 'none', reveal: true })
  })

  it('says how many lines have no word times and shares them out evenly, in one edit', async () => {
    const timed = { ...cap('c', 60), words: [{ text: 'one', start: 3, end: 9 }, { text: ' two', start: 20, end: 28 }] }
    await open(['a'], track([cap('a', 0), cap('b', 30, '안녕하세요 여러분'), timed, cap('d', 90, ' ')], { look: { spoken: 'color' } }))
    screen.getByText('2 lines have no word times.')
    // No speech model here: the button says what it needs, and offers the way that needs none.
    screen.getByRole('button', { name: 'From sound: needs a model' })
    fireEvent.click(screen.getByRole('button', { name: 'From sound' }))
    expect(useNeeds.getState().need).toMatchObject({ job: 'speech-to-text', other: { name: 'Spread evenly' } })
    fireEvent.click(screen.getByRole('button', { name: 'Spread evenly' }))
    expect(edits).toEqual(['Word times'])
    expect(line('a').words).toEqual(P.evenWords('one two', 30))
    expect(line('b').words!.map((w) => w.text)).toEqual(['안녕하세요', ' 여러분'])
    expect(line('c').words).toEqual(timed.words)
    expect(screen.queryByText(/no word times/)).toBeNull()
  })

  it('only the chosen line is spoken of when the look is for it', async () => {
    await open(['a'], track([cap('a', 0), cap('b', 30)], { look: { spoken: 'size' } }))
    fireEvent.click(screen.getByRole('radio', { name: 'This line' }))
    screen.getByText('1 line has no word times.')
  })

  it('asks a speech model that is installed for the times, with the file heard under the lines', async () => {
    models = [{ ...speech, id: 'other', installed: false }, speech]
    const post = vi.spyOn(api, 'post').mockResolvedValue({ id: 'j1', kind: 'generate', state: 'queued' } as never)
    const sound = { id: 's', type: 'clip', start: 0, version: 1, asset: 'talk', in: 0, out: 300 } as never
    await open(['a'], track([cap('a', 0)], { look: { spoken: 'color' } }), { id: 'A', kind: 'audio', name: 'A', muted: false, items: [sound] })
    await act(async () => void fireEvent.click(screen.getByRole('button', { name: 'From sound' })))
    expect(post.mock.calls).toEqual([['/api/generate', { model: 'hears', inputs: { sound: 'talk' }, sequence: useStudio.getState().currentSequence, wordsOf: 'K', actor: HUMAN }]])
    expect(edits).toEqual([])
  })
})

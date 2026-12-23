// Pauses and ums (spec: 2026-12-23-pauses): a list to hear and to tick; only what is ticked is cut, in one step.
import { existsSync, readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import type { Op, Range, Sequence } from '@ovs/project'
import { forgetModels } from '../src/needs/state'
import { PausesPanel } from '../src/pauses/PausesPanel'
import { openPauses, through, usePauses } from '../src/pauses/state'
import { usePart } from '../src/preview/part'
import { useStudio } from '../src/store'
import { buildFixture } from './fixtures'

const ANSWER = {
  tracks: ['t1'],
  music: ['t2'],
  speaks: true,
  pauses: [
    { start: 60, end: 90, before: 'so I went', after: 'home' },
    { start: 100, end: 112, before: 'home', after: 'and' },
    { start: 150, end: 240 },
  ],
  unheard: [],
  language: 'en',
  words: ['um'],
  fillers: [{ start: 130, end: 150, text: 'Um,', before: 'and', after: 'then' }],
}
const LISTS = { lists: { en: ['um', 'uh'], ko: ['음'] }, changed: [] as string[] }
let answer: unknown
let models: unknown[]
let gets: URL[]
let sent: { path: string; body: any }[]
let ops: Op[][]
const realApply = useStudio.getState().applyLocal

beforeEach(() => {
  answer = ANSWER
  models = []
  gets = []
  sent = []
  ops = []
  forgetModels()
  const f = buildFixture()
  usePauses.setState({ kind: 'pauses', clips: null, atLeast: 0.7, breath: 0.3, ticked: new Set(), language: null })
  usePart.setState({ part: null })
  useStudio.setState({ project: f.project, sequences: f.sequences, currentSequence: f.seqId, selection: [], playhead: 0, jobs: [], lang: 'en', agentWork: { editing: [], stopped: null }, applyLocal: async (o: Op[]) => void ops.push(o) } as never)
  vi.stubGlobal('fetch', async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = new URL(String(input), 'http://x')
    const reply = (v: unknown) => new Response(JSON.stringify(v), { status: 200 })
    if (init?.body) sent.push({ path: url.pathname, body: JSON.parse(String(init.body)) })
    if (url.pathname === '/api/audio/pauses') {
      gets.push(url)
      return reply(answer)
    }
    if (url.pathname === '/api/audio/fillers') return reply(init?.method === 'PUT' ? { lists: { ...LISTS.lists, en: sent.at(-1)!.body.words ?? LISTS.lists.en }, changed: sent.at(-1)!.body.words ? ['en'] : [] } : LISTS)
    if (url.pathname === '/api/audio/cut-edges') return reply({ ranges: sent.at(-1)!.body.ranges.map((r: Range) => ({ start: r.start + 4, end: r.end - 4 })) })
    if (url.pathname === '/api/models') return reply({ gpu: null, models })
    return reply({})
  })
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
  useStudio.setState({ applyLocal: realApply, project: null, sequences: new Map(), currentSequence: null })
})

const rows = () => screen.queryAllByTestId('pause')
const boxes = () => rows().map((r) => within(r).getByRole<HTMLInputElement>('checkbox'))
const cutButton = () => screen.getByRole<HTMLButtonElement>('button', { name: 'Cut' })
async function open() {
  render(<PausesPanel />)
  await waitFor(() => expect(rows().length).toBeGreaterThan(0))
}

describe('the list of pauses', () => {
  it('has nothing ticked, and nothing to cut before something is', async () => {
    await open()
    // The one of 0.4 s is under the shortest length shown.
    expect(boxes().map((b) => b.checked)).toEqual([false, false])
    expect(cutButton().disabled).toBe(true)
    expect(rows()[0]!.textContent).toContain('so I went')
    expect(screen.getByText('Nothing ticked')).toBeTruthy()
  })

  it('a filter by length shows more, and what it hides is not cut', async () => {
    await open()
    act(() => usePauses.setState({ atLeast: 0.3 }))
    expect(rows()).toHaveLength(3)
    fireEvent.click(boxes()[1]!)
    expect(cutButton().disabled).toBe(false)
    act(() => usePauses.setState({ atLeast: 0.7 }))
    expect(cutButton().disabled).toBe(true)
    // Its tick is still there when it is shown again.
    act(() => usePauses.setState({ atLeast: 0.3 }))
    expect(boxes()[1]!.checked).toBe(true)
  })

  it('a press plays a row with a second round it, a second press stops', async () => {
    await open()
    const play = within(rows()[0]!).getByRole('button')
    fireEvent.click(play)
    expect(usePart.getState().part).toMatchObject({ from: 30, to: 120 })
    expect(play.getAttribute('aria-pressed')).toBe('true')
    fireEvent.click(play)
    expect(usePart.getState().part).toBeNull()
    expect(boxes()[0]!.checked).toBe(false)
  })

  it('ticks all that is shown, and cuts the ticked ones with a breath in one step', async () => {
    await open()
    fireEvent.click(screen.getByRole('checkbox', { name: 'Tick all' }))
    expect(screen.getByText('2 ticked · 4 s')).toBeTruthy()
    fireEvent.click(cutButton())
    const dialog = await screen.findByRole('dialog')
    expect(dialog.textContent).toContain('so I went … home')
    // Music stays, everything else goes, until the person says otherwise.
    const ticks = Object.fromEntries(within(dialog).getAllByRole<HTMLInputElement>('checkbox').map((b) => [b.parentElement!.textContent!.slice(0, 2), b.checked]))
    expect(ticks).toMatchObject({ V1: true, V2: false })
    expect(ops).toHaveLength(0)
    fireEvent.click(within(dialog).getByRole('button', { name: 'Cut' }))
    await waitFor(() => expect(ops).toHaveLength(1))
    const asked = sent.filter((s) => s.path === '/api/audio/cut-edges').at(-1)!.body
    expect(asked).toMatchObject({ ranges: [{ start: 60, end: 90 }, { start: 150, end: 240 }], breath: 0.3 })
    expect(asked.tracks).not.toContain('t2')
    expect(ops[0]).toContainEqual(expect.objectContaining({ op: 'splitItem', item: 'clipA', at: 64 }))
    expect(ops[0]!.some((o) => 'item' in o && o.item === 'clipB')).toBe(false)
    expect(usePauses.getState().ticked.size).toBe(0)
  })

  it('while an agent works it is heard, not cut', async () => {
    await open()
    fireEvent.click(boxes()[0]!)
    act(() => useStudio.setState({ agentWork: { editing: [{ side: 'ovs' }], stopped: null } } as never))
    expect(cutButton().disabled).toBe(true)
    expect(within(rows()[0]!).getByRole<HTMLButtonElement>('button').disabled).toBe(false)
  })

  it('says what it is when there is none', async () => {
    answer = { ...ANSWER, speaks: false, pauses: [] }
    render(<PausesPanel />)
    expect(await screen.findByText('Nobody speaks here.')).toBeTruthy()
  })
})

describe('in a low window', () => {
  let dir = process.cwd()
  while (!existsSync(join(dir, 'apps/studio/src/styles.css')) && dirname(dir) !== dir) dir = dirname(dir)
  const css = readFileSync(join(dir, 'apps/studio/src/styles/pauses.css'), 'utf8')
  const rule = (selector: string) => css.split(/\r?\n(?=\S)/).find((r) => r.startsWith(selector + ' {')) ?? ''

  it('what does not fit scrolls, and Cut stays in sight', () => {
    expect(rule('.pauses')).toMatch(/overflow: hidden auto/)
    expect(rule('.pauses-end')).toMatch(/position: sticky/)
    expect(rule('.pauses-end')).toMatch(/bottom: 0/)
    expect(rule('.pauses-end')).toMatch(/background: var\(/)
  })
  it('the room of an empty list goes first', () => {
    expect(rule('.pauses-none:empty')).toMatch(/min-height: 0/)
  })
})

describe('where it looks', () => {
  it('in the clips chosen when it is opened, whatever is chosen later', async () => {
    useStudio.setState({ selection: ['clipA', 'scene1'] })
    openPauses()
    await open()
    expect(useStudio.getState().tab).toBe('pauses')
    expect(gets[0]!.searchParams.get('clips')).toBe('clipA')
    act(() => useStudio.getState().setSelection([]))
    expect(screen.getByRole<HTMLInputElement>('radio', { name: 'Chosen clips' }).checked).toBe(true)
    fireEvent.click(screen.getByRole('radio', { name: 'Whole timeline' }))
    await waitFor(() => expect(gets).toHaveLength(2))
    expect(gets[1]!.searchParams.get('clips')).toBeNull()
  })

  it('a tick stays on a row that is still there after a change of the timeline', async () => {
    await open()
    boxes().forEach((b) => fireEvent.click(b))
    answer = { ...ANSWER, pauses: ANSWER.pauses.slice(0, 1) }
    const s = useStudio.getState()
    const seq = s.sequences.get(s.currentSequence!)!
    act(() => useStudio.setState({ sequences: new Map([[seq.id, { ...seq }]]) }))
    // Until the answer about it is there, nothing can be cut by the old times.
    expect(cutButton().disabled).toBe(true)
    await waitFor(() => expect(rows()).toHaveLength(1))
    expect(boxes()[0]!.checked).toBe(true)
    expect(usePauses.getState().ticked.size).toBe(1)
  })

  it('music runs on: what is ducked, has its beats marked, or never falls silent', () => {
    const track = (id: string, more: object = {}, item: object = {}) => ({ id, kind: 'audio', name: id, muted: false, items: [{ id: `${id}i`, type: 'clip', start: 0, ...item }], ...more })
    const seq = { id: 's', tracks: [track('voice'), track('ducked', { duck: { by: 10, fade: 0.4 } }), track('beat', {}, { beats: true }), track('bed'), track('locked', { locked: true }), track('stays', { ripple: false })] } as unknown as Sequence
    expect(through(seq, ['bed'])).toEqual(['voice'])
  })
})

describe('ums', () => {
  const toUms = async () => {
    await open()
    fireEvent.click(screen.getByRole('radio', { name: 'Ums 1' }))
  }
  it('are listed with what is said round them, and the ticks of both kinds are cut together', async () => {
    await open()
    fireEvent.click(boxes()[1]!)
    fireEvent.click(screen.getByRole('radio', { name: 'Ums 1' }))
    expect(rows()[0]!.textContent).toContain('Um,')
    fireEvent.click(boxes()[0]!)
    fireEvent.click(cutButton())
    await screen.findByRole('dialog')
    // The um and the pause after it touch: one cut.
    await waitFor(() => expect(sent.filter((s) => s.path === '/api/audio/cut-edges').at(-1)?.body.ranges).toEqual([{ start: 130, end: 240 }]))
  })

  it('looks for the words of the language, which can be changed and put back', async () => {
    await toUms()
    const words = await screen.findByRole<HTMLInputElement>('textbox', { name: 'Words to find' })
    expect(words.value).toBe('um, uh')
    expect(screen.queryByRole('button', { name: 'Reset' })).toBeNull()
    fireEvent.change(words, { target: { value: 'um, you know，um' } })
    fireEvent.blur(words)
    await waitFor(() => expect(sent.at(-1)).toEqual({ path: '/api/audio/fillers', body: { language: 'en', words: ['um', 'you know'] } }))
    await waitFor(() => expect(gets).toHaveLength(2))
    fireEvent.click(await screen.findByRole('button', { name: 'Reset' }))
    await waitFor(() => expect(sent.at(-1)!.body).toEqual({ language: 'en', words: null }))
    fireEvent.change(screen.getByRole('combobox', { name: 'Language' }), { target: { value: 'ko' } })
    await waitFor(() => expect(gets.at(-1)!.searchParams.get('language')).toBe('ko'))
  })

  it('need words: files nobody has listened to are counted, with the mark of the model it needs', async () => {
    answer = { ...ANSWER, fillers: [], sounds: [], unheard: ['a'] }
    render(<PausesPanel />)
    fireEvent.click(await screen.findByRole('radio', { name: 'Ums' }))
    expect(await screen.findByText('1 file not searched for ums yet')).toBeTruthy()
    expect(await screen.findByRole('button', { name: 'Find ums' })).toBeTruthy()
    // Not said to be none: nobody has looked.
    expect(screen.queryByText(/None found|can be missed/)).toBeNull()
  })

  it('are looked for in a file that was heard for its words alone, by a model that is there', async () => {
    models = [{ id: 'whisper', name: 'Whisper', kind: 'captions', capabilities: ['speech-to-text'], installed: true, inputs: [{ id: 'audio', type: 'asset' }] }]
    answer = { ...ANSWER, noUms: ['a'] }
    render(<PausesPanel />)
    fireEvent.click(await screen.findByRole('radio', { name: 'Ums 1' }))
    fireEvent.click(await screen.findByRole('button', { name: 'Find ums' }))
    await waitFor(() => expect(sent.find((s) => s.path === '/api/generate')?.body).toMatchObject({ model: 'whisper', inputs: { audio: 'a' }, wordsOf: 'ums' }))
  })
})

describe('the sounds without a word', () => {
  it('are a list of their own, nothing in it ticked, and the ums say that some can be missed', async () => {
    answer = { ...ANSWER, sounds: [{ start: 40, end: 50, before: 'so', after: 'I' }] }
    await open()
    fireEvent.click(screen.getByRole('radio', { name: 'Ums 1' }))
    expect(screen.getByText('Some ums can be missed. Look in Sounds too.')).toBeTruthy()
    fireEvent.click(screen.getByRole('radio', { name: 'Sounds 1' }))
    expect(boxes().map((b) => b.checked)).toEqual([false])
    fireEvent.click(boxes()[0]!)
    expect(boxes()[0]!.getAttribute('aria-label')).toMatch(/^Sound at /)
    fireEvent.click(cutButton())
    expect((await screen.findByRole('dialog')).textContent).toContain('so … I')
  })
})

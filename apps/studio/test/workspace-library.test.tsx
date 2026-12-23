// The library's Effects (workspace/EffectsLibrary.tsx) and Sound (workspace/SoundLibrary.tsx).
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import type { Op } from '@ovs/project'
import { EffectsLibrary } from '../src/workspace/EffectsLibrary'
import { SoundLibrary } from '../src/workspace/SoundLibrary'
import { resetEffectCatalog } from '../src/effectCatalog'
import { useStudio } from '../src/store'
import { buildFixture } from './fixtures'

const card = (use: string, title: string, more: object = {}) => ({ use, title, settings: [{ name: 'amount', type: 'number', default: 4 }], ...more })
let ops: Op[][]
let kept: ReturnType<typeof card>[]
let posts: { url: string; body: Record<string, unknown> }[]
beforeEach(() => {
  ops = []
  kept = [card('kept:1', 'My grain')]
  posts = []
  resetEffectCatalog()
  const f = buildFixture()
  const assets = { ...f.project.assets, w: { ...f.project.assets.a!, id: 'w', path: 'media/wind.wav', kind: 'audio', durationFrames: 90 } }
  useStudio.setState({ dir: 'C:/p', project: { ...f.project, assets }, sequences: f.sequences, currentSequence: f.seqId, playhead: 5000, selection: [], lang: 'en', toast: null, applyLocal: async (o: Op[]) => void ops.push(o) } as never)
  vi.stubGlobal('fetch', async (url: string, init?: { method?: string; body?: string }) => {
    const ok = (v: unknown) => new Response(JSON.stringify(v), { status: 200 })
    if (init?.method === 'POST') {
      posts.push({ url, body: JSON.parse(init.body ?? '{}') })
      if (url === '/api/presets/channels') return ok({ settings: { strength: 20 }, channels: {} })
      return ok({ path: 'effects/glow.html', header: { title: 'Glow', settings: [{ name: 'amount', type: 'number', default: 4 }] } })
    }
    if (url === '/api/effects') return ok({ builtin: [card('builtin:glow', 'Glow', { about: 'Light spills over' })], kept, project: [] })
    return ok({ mediaToken: 't' })
  })
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})
const tile = (name: string) => screen.getByRole('button', { name: `Add effect: ${name}` })

describe('Effects', () => {
  it('waits for the list with its shape, not with words', () => {
    vi.stubGlobal('fetch', () => new Promise(() => undefined))
    const { container } = render(<EffectsLibrary />)
    expect(container.querySelector('.skeleton[aria-busy=true]')).toBeTruthy()
    expect([...container.querySelectorAll('.lib-note')].map((n) => n.textContent)).not.toContain('Loading effects…')
  })

  it('lists the presets and the pages by where they come from, and finds them by name or by what they do', async () => {
    render(<EffectsLibrary />)
    await waitFor(() => expect(tile('Glow')).toBeTruthy())
    expect(within(screen.getByRole('region', { name: 'Built in' })).getByRole('button', { name: 'Add effect: Shake' })).toBeTruthy()
    expect(within(screen.getByRole('region', { name: 'Kept' })).getByRole('button', { name: 'Add effect: My grain' })).toBeTruthy()
    fireEvent.change(screen.getByRole('searchbox', { name: 'Search effects' }), { target: { value: 'spills' } })
    expect(screen.getAllByRole('button', { name: /^Add effect:/ }).map((b) => b.getAttribute('aria-label'))).toEqual(['Add effect: Glow'])
  })

  it('a transition the user kept is not among the effects', async () => {
    kept.push(card('kept:2', 'My wipe', { settings: [{ name: 'progress', kind: 'number', default: 0 }, { name: 'side', kind: 'choice', options: ['from', 'to'], default: 'from' }] }))
    render(<EffectsLibrary />)
    await waitFor(() => expect(tile('My grain')).toBeTruthy())
    expect(screen.queryByRole('button', { name: 'Add effect: My wipe' })).toBeNull()
  })

  it('a click adds it to every picture clip selected, each in its own edit after the effects it has', async () => {
    useStudio.setState({ selection: ['clipA', 'clipB'] })
    render(<EffectsLibrary />)
    await waitFor(() => expect(tile('Glow')).toBeTruthy())
    fireEvent.click(tile('Glow'))
    await waitFor(() => expect(ops).toHaveLength(1))
    // One gesture is one undo step.
    expect(ops[0]!.map((o) => (o as { item: string }).item)).toEqual(['clipA', 'clipB'])
    const patch = (ops[0]![0] as unknown as { patch: { effects: { effect: string; settings: unknown }[] } }).patch
    expect(patch.effects.at(-1)).toMatchObject({ effect: 'effects/glow.html', on: true, settings: { amount: 4 } })
    expect(posts.filter((p) => p.url === '/api/effects/use')).toHaveLength(1)
  })

  it('a double click adds it once', async () => {
    useStudio.setState({ selection: ['clipA'] })
    render(<EffectsLibrary />)
    await waitFor(() => expect(tile('Glow')).toBeTruthy())
    fireEvent.click(tile('Glow'), { detail: 1 })
    fireEvent.click(tile('Glow'), { detail: 2 })
    await waitFor(() => expect(ops).toHaveLength(1))
    expect(posts.filter((p) => p.url === '/api/effects/use')).toHaveLength(1)
  })

  it('with no clip selected it says what to do and adds nothing', async () => {
    render(<EffectsLibrary />)
    fireEvent.click(tile('Shake'))
    expect(useStudio.getState().toast).toBe('Select a video or image clip, or drag an effect onto one.')
    expect(ops).toEqual([])
  })
})

describe('Sound', () => {
  it('lists the sound files; one plays here, the + adds after the last clip, a double click at the playhead', async () => {
    const play = vi.fn(async () => undefined)
    HTMLMediaElement.prototype.play = play
    HTMLMediaElement.prototype.pause = () => undefined
    render(<SoundLibrary />)
    const rows = screen.getAllByTestId('sound-item')
    expect(rows.map((r) => r.dataset.asset)).toEqual(['w'])
    fireEvent.click(within(rows[0]!).getByRole('button', { name: 'Play wind.wav' }))
    await waitFor(() => expect(play).toHaveBeenCalled())
    expect(within(rows[0]!).getByRole('button', { name: 'Stop wind.wav' })).toBeTruthy()
    fireEvent.doubleClick(rows[0]!)
    expect((ops[0]!.at(-1) as unknown as { item: { start: number } }).item.start).toBe(5000)
    fireEvent.click(within(rows[0]!).getByRole('button', { name: 'Add to timeline' }))
    expect((ops[1]!.at(-1) as unknown as { item: { start: number } }).item.start).toBeLessThan(5000)
  })
})

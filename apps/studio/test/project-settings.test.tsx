// The project's size and frame rate in the inspector (workspace/ProjectSettings.tsx).
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { nothingPlaced } from '@ovs/project'
import { api } from '../src/api'
import { useStudio } from '../src/store'
import { ProjectSettings } from '../src/workspace/ProjectSettings'
import { inShape, pixels, SHAPES, shapeOf } from '../src/workspace/projectSize'

const shape = (id: string) => SHAPES.find((s) => s.id === id)!
const sequence = (over: object = {}) => ({ id: 'q', name: 'Main', tracks: [{ id: 't', kind: 'video', name: 'V1', muted: false, items: [] }], markers: [], comments: [], ...over })
const project = { schema: 1, id: 'p', name: 'Demo', fps: 30, width: 1920, height: 1080, sampleRate: 48000, mainSequence: 'q', sequenceIds: ['q'], assets: {}, settings: { loudnessLufs: -14 } }

describe('projectSize', () => {
  it('a shape keeps the short side', () => {
    expect(SHAPES.map((s) => inShape(s, { width: 1920, height: 1080 }))).toEqual([
      { width: 1920, height: 1080 },
      { width: 1080, height: 1920 },
      { width: 1080, height: 1080 },
      { width: 1080, height: 1350 },
      { width: 2560, height: 1080 },
    ])
    expect(inShape(shape('16:9'), { width: 1080, height: 1920 })).toEqual({ width: 1920, height: 1080 })
  })
  it('names the shape a size has', () => {
    const names = ([[1920, 1080], [854, 480], [1080, 1920], [2560, 1080], [2520, 1080], [3440, 1440], [1000, 700]] as const).map(([width, height]) => shapeOf({ width, height })?.id ?? null)
    expect(names).toEqual(['16:9', '16:9', '9:16', '21:9', '21:9', '21:9', null])
  })
  it('takes whole pixels from 16 to 8192', () => {
    expect(['16', ' 8192 ', '15', '8193', '10.5', '', 'x'].map(pixels)).toEqual([16, 8192, null, null, null, null, null])
  })
  it('knows an empty timeline', () => {
    expect(nothingPlaced([sequence()] as never)).toBe(true)
    expect(nothingPlaced([sequence(), sequence({ markers: [{}] })] as never)).toBe(false)
    expect(nothingPlaced([sequence({ tracks: [{ items: [{}] }] })] as never)).toBe(false)
  })
})

describe('ProjectSettings', () => {
  let post: ReturnType<typeof vi.spyOn>
  beforeEach(() => {
    post = vi.spyOn(api, 'post').mockResolvedValue({})
    useStudio.setState({ project: project as never, sequences: new Map([['q', sequence() as never]]), lang: 'en', toast: null })
  })
  afterEach(() => {
    cleanup()
    vi.restoreAllMocks()
  })
  const sent = () => post.mock.calls.map((c: unknown[]) => (c[1] as { ops: unknown }).ops)

  it('a shape changes the size at once', async () => {
    render(<ProjectSettings />)
    expect(screen.getByRole('button', { name: /^16:9/ }).getAttribute('aria-pressed')).toBe('true')
    fireEvent.click(screen.getByRole('button', { name: /^9:16/ }))
    await waitFor(() => expect(sent()).toEqual([[{ op: 'setProject', patch: { width: 1080, height: 1920 } }]]))
    fireEvent.click(screen.getByRole('button', { name: /^16:9/ }))
    expect(sent()).toHaveLength(1)
  })

  it('typed numbers wait for Apply or Enter, both sides as one step', async () => {
    render(<ProjectSettings />)
    const [w, h] = screen.getAllByRole('textbox') as HTMLInputElement[]
    expect(screen.queryByRole('button', { name: 'Apply' })).toBeNull()
    fireEvent.change(w!, { target: { value: '2048' } })
    fireEvent.change(h!, { target: { value: '9' } })
    expect((screen.getByRole('button', { name: 'Apply' }) as HTMLButtonElement).disabled).toBe(true)
    expect(screen.getByText('Whole numbers from 16 to 8192.')).toBeTruthy()
    fireEvent.change(h!, { target: { value: '858' } })
    expect(sent()).toEqual([])
    fireEvent.submit(h!.closest('form')!)
    await waitFor(() => expect(sent()).toEqual([[{ op: 'setProject', patch: { width: 2048, height: 858 } }]]))
  })

  it('Escape puts the numbers back, and so does another size', () => {
    render(<ProjectSettings />)
    const w = screen.getAllByRole('textbox')[0] as HTMLInputElement
    fireEvent.change(w, { target: { value: '5' } })
    fireEvent.keyDown(w, { key: 'Escape' })
    expect(w.value).toBe('1920')
    act(() => useStudio.setState({ project: { ...project, width: 1080, height: 1920 } as never }))
    expect(w.value).toBe('1080')
  })

  it('the frame rate changes on an empty timeline, and says why it cannot otherwise', async () => {
    render(<ProjectSettings />)
    const rate = within(screen.getByRole('radiogroup', { name: 'Frame rate' }))
    fireEvent.click(rate.getByRole('radio', { name: '24' }))
    await waitFor(() => expect(sent()).toEqual([[{ op: 'setProject', patch: { fps: 24 } }]]))
    act(() => useStudio.setState({ sequences: new Map([['q', sequence({ markers: [{ id: 'm', at: 0 }] }) as never]]) }))
    expect(rate.getAllByRole('radio').every((r) => (r as HTMLInputElement).disabled)).toBe(true)
    expect(screen.getByText(/Only while every timeline is empty/)).toBeTruthy()
  })

  it('a rate that is none of the usual ones stays one to choose', () => {
    useStudio.setState({ project: { ...project, fps: 23.976 } as never })
    render(<ProjectSettings />)
    expect(within(screen.getByRole('radiogroup', { name: 'Frame rate' })).getAllByRole('radio').map((o) => o.parentElement!.textContent)).toEqual(['23.976', '24', '25', '30', '50', '60'])
  })

  it('says so when the core refuses', async () => {
    post.mockRejectedValue(new TypeError('Failed to fetch'))
    render(<ProjectSettings />)
    fireEvent.click(screen.getByRole('button', { name: /^1:1/ }))
    await waitFor(() => expect(useStudio.getState().toast).toBeTruthy())
  })
})

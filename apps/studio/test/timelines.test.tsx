// Several timelines in one project (Open-VFX-Studio-dev specs/2026-12-23-timelines.md): the button on the timeline's bar,
// what goes with the open one, and what follows the core.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import type { Sequence } from '@ovs/project'
import { ConfirmDialog } from '../src/ui/ConfirmDialog'
import { EditsPanel } from '../src/panels/EditsPanel'
import { RenderDialog } from '../src/panels/RenderDialog'
import { onCommandKey } from '../src/timeline/commands'
import { TimelineSwitch } from '../src/timeline/TimelineSwitch'
import { copyName, freeName, stepTimeline } from '../src/timeline/timelines'
import { sizeQuery } from '../src/timeline/frame'
import { sizeOps } from '../src/workspace/projectSize'
import { useStudio } from '../src/store'

const seq = (id: string, name: string, items: object[] = []): Sequence => ({ id, name, tracks: [{ id: `${id}-v`, kind: 'video', name: 'V1', muted: false, items }], markers: [], comments: [] }) as never
const main = seq('q1', 'Main')
const short = seq('q2', 'Short', [{ id: 'c', type: 'clip', start: 0, in: 0, out: 90 }])

let posts: { url: string; body: Record<string, unknown> }[] = []
const show = (...all: Sequence[]) =>
  useStudio.setState({
    lang: 'en',
    dir: 'C:/v',
    project: { id: 'p', name: 'Film', width: 1920, height: 1080, fps: 30, mainSequence: all[0]!.id, sequenceIds: all.map((q) => q.id), assets: {} } as never,
    sequences: new Map(all.map((q) => [q.id, q])),
    currentSequence: all[0]!.id,
    agentWork: { editing: [], stopped: null } as never,
    selection: [],
    comments: [],
    range: null,
    playhead: 0,
  })

beforeEach(() => {
  posts = []
  vi.stubGlobal('fetch', async (url: string, init?: RequestInit) => {
    if (init?.method === 'POST') posts.push({ url: String(url), body: JSON.parse(String(init.body)) })
    return new Response('{}', { status: 200 })
  })
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
  useStudio.setState({ project: null, sequences: new Map(), currentSequence: null, comments: [], confirm: null })
})

const button = () => screen.getByTestId('timeline-switch')
const sent = () => posts.filter((p) => p.url === '/api/timelines').map(({ body: { actor: _, ...b } }) => b)

describe('the timelines on the bar', () => {
  it('is only an icon with one timeline, and has nothing to switch or delete', () => {
    show(main)
    render(<TimelineSwitch />)
    expect(button().textContent).toBe('')
    expect(button().getAttribute('aria-label')).toBe('Timelines')
    fireEvent.click(button())
    expect(screen.getAllByRole('menuitem').map((i) => i.textContent)).toEqual(['New timeline', 'Duplicate', 'Rename', 'Vertical (Shorts, Reels)9:16', 'Square1:1', 'Portrait (Instagram)4:5'])
  })

  it('names the open one with several, and opens another at once', async () => {
    show(main, short)
    render(<TimelineSwitch />)
    expect(button().textContent).toBe('Main')
    fireEvent.click(button())
    const [first, second] = screen.getAllByRole('menuitemradio')
    expect([first!.getAttribute('aria-checked'), second!.getAttribute('aria-checked')]).toEqual(['true', 'false'])
    fireEvent.click(second!)
    expect(useStudio.getState().currentSequence).toBe('q2')
    expect(button().textContent).toBe('Short')
    await waitFor(() => expect(sent()).toEqual([{ do: 'open', timeline: 'q2' }]))
  })

  it('makes and copies with names of the language in use, that no other has', async () => {
    show(main, seq('q2', 'Timeline 2'))
    render(<TimelineSwitch />)
    fireEvent.click(button())
    fireEvent.click(screen.getByRole('menuitem', { name: 'New timeline' }))
    await waitFor(() => expect(sent()).toEqual([{ do: 'new', name: 'Timeline 3' }]))
    fireEvent.click(button())
    fireEvent.click(screen.getByRole('menuitem', { name: 'Duplicate' }))
    await waitFor(() => expect(sent()[1]).toEqual({ do: 'duplicate', timeline: 'q1', name: 'Main copy' }))
    expect(freeName([main])).toBe('Timeline 2')
    expect(copyName([main, seq('x', 'Main copy')], main)).toBe('Main copy 2')
  })

  it('makes a version in another shape, with the short side it has', async () => {
    show(main, short)
    render(<TimelineSwitch />)
    fireEvent.click(button())
    fireEvent.click(screen.getByRole('menuitem', { name: /9:16/ }))
    await waitFor(() => expect(sent()).toEqual([{ do: 'duplicate', timeline: 'q1', name: 'Main 9:16', width: 1080, height: 1920 }]))
  })

  it('what is offered for a new version goes with it, and stays while it is there', () => {
    show(main, short)
    const offer = { label: 'Follow people', run: () => undefined }
    useStudio.getState().showToast('9:16 version made.', { offer, timeline: 'q3' })
    // The core's word of it can come after the answer.
    act(() => useStudio.setState({ sequences: new Map([['q1', main], ['q2', short], ['q3', seq('q3', 'Main 9:16')]]) }))
    expect(useStudio.getState().toast).toBe('9:16 version made.')
    act(() => useStudio.setState({ sequences: new Map([['q1', main], ['q2', short]]) }))
    expect([useStudio.getState().toast, useStudio.getState().toastAbout]).toEqual([null, null])
  })

  it('renames in its place: Enter keeps, Escape gives up', async () => {
    show(main, short)
    render(<TimelineSwitch />)
    const type = (key: string, name: string) => {
      fireEvent.click(button())
      fireEvent.click(screen.getByRole('menuitem', { name: 'Rename' }))
      const field = screen.getByLabelText('Timeline name') as HTMLInputElement
      expect(field.value).toBe('Main')
      fireEvent.change(field, { target: { value: name } })
      fireEvent.keyDown(field, { key })
    }
    type('Escape', 'No')
    type('Enter', ' Film ')
    await waitFor(() => expect(sent()).toEqual([{ do: 'rename', timeline: 'q1', name: 'Film' }]))
  })

  it('deletes at once, and asks first when it is a clip in another', async () => {
    show(short, main)
    render(
      <>
        <TimelineSwitch />
        <ConfirmDialog />
      </>,
    )
    const del = () => {
      fireEvent.click(button())
      fireEvent.click(screen.getByRole('menuitem', { name: 'Delete' }))
    }
    del()
    await waitFor(() => expect(sent()).toEqual([{ do: 'delete', timeline: 'q2' }]))
    act(() => show(short, seq('q1', 'Main', [{ id: 'n', type: 'sequence', start: 0, sequence: 'q2', in: 0, out: 30 }])))
    del()
    await screen.findByText('Short is also a clip in Main. Delete it there too?')
    expect(sent()).toHaveLength(1)
    fireEvent.click(screen.getByRole('button', { name: 'Delete' }))
    await waitFor(() => expect(sent()[1]).toEqual({ do: 'delete', timeline: 'q2', evenIfUsed: true }))
  })

  it('waits while an agent works, but another can be looked at', () => {
    show(main, short)
    useStudio.setState({ agentWork: { editing: [{ actor: 'Claude', runId: 'r', description: '', sinceSec: 1 }], stopped: null, heardAt: Date.now() } as never })
    render(<TimelineSwitch />)
    fireEvent.click(button())
    expect(screen.getByRole('menuitem', { name: 'New timeline' }).getAttribute('aria-disabled')).toBe('true')
    fireEvent.click(screen.getByRole('menuitemradio', { name: 'Short' }))
    expect(useStudio.getState().currentSequence).toBe('q2')
  })

  it('Ctrl+Page Down and Page Up go round them', () => {
    show(main, short)
    const press = (key: string) => onCommandKey(new KeyboardEvent('keydown', { key, ctrlKey: true, cancelable: true }))
    press('PageDown')
    expect(useStudio.getState().currentSequence).toBe('q2')
    press('PageDown')
    expect(useStudio.getState().currentSequence).toBe('q1')
    press('PageUp')
    expect(useStudio.getState().currentSequence).toBe('q2')
  })
})

describe('what goes with the open timeline', () => {
  it('a size is that of the open one when there are several', () => {
    show(main)
    expect(sizeOps({ width: 1080, height: 1920 }, useStudio.getState())).toEqual([{ op: 'setProject', patch: { width: 1080, height: 1920 } }])
    show(main, short)
    useStudio.setState({ currentSequence: 'q2' })
    expect(sizeOps({ height: 1920 }, useStudio.getState())).toEqual([{ op: 'setSequence', sequence: 'q2', patch: { size: { width: 1920, height: 1920 } } }])
    expect(sizeOps({ fps: 24 }, useStudio.getState())).toEqual([{ op: 'setProject', patch: { fps: 24 } }])
  })

  it('its pages are told a size of its own', () => {
    show(main, { ...short, size: { width: 1080, height: 1920 } })
    expect(sizeQuery(useStudio.getState())).toBe('')
    useStudio.setState({ currentSequence: 'q2' })
    expect(sizeQuery(useStudio.getState())).toBe('&size=1080x1920')
  })

  it('each keeps its playhead; what was chosen and a play end', () => {
    show(main, short)
    const st = useStudio.getState()
    st.setPlayhead(50)
    useStudio.setState({ selection: ['x'], playing: true })
    st.setCurrentSequence('q2')
    expect(useStudio.getState()).toMatchObject({ playhead: 0, selection: [], playing: false })
    useStudio.getState().setPlayhead(20)
    st.setCurrentSequence('q1')
    expect(useStudio.getState().playhead).toBe(50)
    st.setCurrentSequence('q2')
    expect(useStudio.getState().playhead).toBe(20)
  })

  it('stepped through fast, the last press wins, whatever the core says late', async () => {
    show(main, short, seq('q3', 'Third'))
    const plain = globalThis.fetch
    const answers: (() => void)[] = []
    vi.stubGlobal('fetch', async (url: string, init?: RequestInit) => {
      const r = await plain(url, init)
      if (String(url) === '/api/timelines') await new Promise<void>((go) => answers.push(go))
      return r
    })
    const now = () => useStudio.getState().currentSequence
    const says = (sequence: string) => useStudio.getState().handleEvent({ type: 'timeline', sequence })
    stepTimeline(1)
    await waitFor(() => expect(answers).toHaveLength(1))
    stepTimeline(1)
    expect(now()).toBe('q3')
    says('q2')
    expect(now()).toBe('q3')
    answers[0]!()
    // One at a time, so the core ends on the last one too.
    await waitFor(() => expect(answers).toHaveLength(2))
    expect(sent().map((b) => b.timeline)).toEqual(['q2', 'q3'])
    says('q3')
    answers[1]!()
    await act(async () => void (await new Promise((r) => setTimeout(r))))
    expect(now()).toBe('q3')
    says('q1')
    expect(now()).toBe('q1')
  })

  it('one that somebody else opened after it is followed', async () => {
    show(main, short, seq('q3', 'Third'))
    stepTimeline(1)
    useStudio.getState().handleEvent({ type: 'timeline', sequence: 'q2' })
    useStudio.getState().handleEvent({ type: 'timeline', sequence: 'q3' })
    await waitFor(() => expect(useStudio.getState().currentSequence).toBe('q3'))
  })

  it('follows the one the core says is open', () => {
    show(main, short)
    useStudio.getState().handleEvent({ type: 'timeline', sequence: 'q2' })
    expect(useStudio.getState().currentSequence).toBe('q2')
  })

  it('the export is of it, and with several its file says so', async () => {
    show(main, short)
    useStudio.setState({ currentSequence: 'q2' })
    render(<RenderDialog onClose={() => {}} />)
    expect((screen.getByLabelText('Save to') as HTMLInputElement).value).toBe('C:/v/Film - Short.mp4')
    fireEvent.click(screen.getByRole('button', { name: 'Export' }))
    await waitFor(() => expect(posts.find((p) => p.url === '/api/render')?.body).toMatchObject({ outFile: 'C:/v/Film - Short.mp4', sequence: 'q2' }))
  })

  it('comments of the others stand under their name, and a click opens theirs', () => {
    show(main, short)
    const comment = (id: string, sequence: string, at: number) => ({ id, sequence, at, itemIds: [], text: id, author: 'user', status: 'pending', createdAt: '' })
    useStudio.setState({ comments: [comment('there', 'q2', 30), comment('here', 'q1', 10)] as never })
    render(<EditsPanel />)
    expect(screen.getAllByTestId('edit-row').map((r) => r.querySelector('.row-text')!.textContent)).toEqual(['here', 'there'])
    expect(screen.getByRole('heading').textContent).toBe('Short')
    fireEvent.click(screen.getByText('there'))
    expect(useStudio.getState()).toMatchObject({ currentSequence: 'q2', playhead: 30 })
  })
})

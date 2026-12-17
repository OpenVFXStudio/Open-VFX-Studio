import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { createProject, type Op } from '@ovs/project'
import { Timeline } from '../src/timeline/Timeline'
import { useStudio } from '../src/store'

afterEach(cleanup)

describe('Timeline component keyboard edits', () => {
  const posts: { url: string; body: { ops?: Op[]; entryId?: string } }[] = []
  let seqId = ''
  beforeEach(() => {
    posts.length = 0
    const p = createProject('T')
    seqId = p.sequence.id
    const trackId = p.sequence.tracks[0]!.id
    const seq = { ...p.sequence, tracks: p.sequence.tracks.map((t) => (t.id === trackId ? { ...t, items: [{ id: 'c1', type: 'clip', start: 0, version: 3, asset: 'a', in: 0, out: 100, volumeDb: 0, transform: { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 } }] } : t)) }
    const project = { ...p.project, assets: { a: { id: 'a', path: 'a.mp4', kind: 'video', durationFrames: 300, srcFps: 30, width: 1920, height: 1080, hasAudio: true, vfr: false, proxy: null, meta: {} } } }
    HTMLCanvasElement.prototype.getContext = (() => null) as never
    vi.stubGlobal('fetch', async (url: string, init?: { method?: string; body?: string }) => {
      const u = String(url)
      const ok = (v: unknown) => new Response(JSON.stringify(v), { status: 200 })
      if (init?.method === 'POST') {
        posts.push({ url: u, body: JSON.parse(init.body ?? '{}') })
        return ok(u === '/api/undo' ? { undone: 1, conflicts: [] } : { rev: 1, touched: {} })
      }
      if (u === '/api/project') return ok({ dir: '/p', project, rev: 0 })
      if (u.startsWith('/api/sequence/')) return ok({ ...seq, rev: 0 })
      if (u === '/api/history?summary=1') return ok({ entries: [{ id: 'h1', actor: { kind: 'human', name: 'user' }, runId: null, description: 'Move', at: '', undone: false }], runs: [] })
      return ok({ jobs: [], comments: [], agents: [] })
    })
  })
  afterEach(() => vi.unstubAllGlobals())

  it('Delete removes the selection with expect; S splits at the playhead; Ctrl+Z undoes the last human entry', async () => {
    await useStudio.getState().load()
    render(<Timeline />)
    const tl = screen.getByTestId('timeline')
    useStudio.getState().setSelection(['c1'])
    useStudio.getState().setPlayhead(40)
    fireEvent.keyDown(tl, { key: 's' })
    await waitFor(() => expect(posts.some((p) => p.url === '/api/ops')).toBe(true))
    // The studio makes the right part's id itself, so the core keeps the same one (live check L3).
    expect(posts.at(-1)!.body.ops).toEqual([{ op: 'splitItem', sequence: seqId, item: 'c1', at: 40, expect: 3, rightId: expect.stringMatching(/^i/) }])
    fireEvent.keyDown(tl, { key: 'Delete' })
    await waitFor(() => expect(posts.filter((p) => p.url === '/api/ops')).toHaveLength(2))
    expect(posts.at(-1)!.body.ops).toEqual([{ op: 'deleteItem', sequence: seqId, item: 'c1', expect: 4 }]) // displayed version after the split
    fireEvent.keyDown(tl, { key: 'z', ctrlKey: true })
    await waitFor(() => expect(posts.some((p) => p.url === '/api/undo')).toBe(true))
    expect(posts.find((p) => p.url === '/api/undo')!.body.entryId).toBe('h1')
  })

  it("a selected clip's speed label is said in words to screen readers, with the clip's name", async () => {
    await useStudio.getState().load()
    const st = useStudio.getState()
    const seq = st.sequences.get(seqId)!
    const tracks = seq.tracks.map((t) => ({ ...t, items: t.items.map((i) => ({ ...i, speed: -2, speedFrom: 100, duration: 50 })) }))
    useStudio.setState({ sequences: new Map([[seqId, { ...seq, tracks } as typeof seq]]), lang: 'en' })
    render(<Timeline />)
    const tl = screen.getByTestId('timeline')
    expect(tl.getAttribute('aria-describedby')).toBeNull()
    useStudio.getState().setSelection(['c1'])
    await waitFor(() => expect(tl.getAttribute('aria-describedby')).toBe('timeline-speed-note'))
    expect(document.getElementById('timeline-speed-note')!.textContent).toBe('a.mp4: 200% reversed')
    useStudio.setState({ lang: 'ko' })
    await waitFor(() => expect(document.getElementById('timeline-speed-note')!.textContent).toBe('a.mp4: 200% 역재생'))
  })

  it('while an agent works, edit keys wait and Ctrl+Z does not undo', async () => {
    await useStudio.getState().load()
    useStudio.setState({ agentWork: { editing: [{ actor: 'Claude', runId: 'r1', description: 'Cut', sinceSec: 1 }], stopped: null } })
    render(<Timeline />)
    const tl = screen.getByTestId('timeline')
    useStudio.getState().setSelection(['c1'])
    fireEvent.keyDown(tl, { key: 'Delete' })
    fireEvent.keyDown(tl, { key: 's' })
    fireEvent.keyDown(tl, { key: 'z', ctrlKey: true })
    await new Promise((r) => setTimeout(r, 50))
    expect(posts).toEqual([])
    useStudio.setState({ agentWork: { editing: [], stopped: null } })
  })

  it('while an agent works, the volume slider is greyed out', async () => {
    await useStudio.getState().load()
    useStudio.setState({ agentWork: { editing: [{ actor: 'Claude', runId: 'r1', description: 'Cut', sinceSec: 1 }], stopped: null } })
    useStudio.getState().setSelection(['c1'])
    render(<Timeline />)
    expect((screen.getByTestId('volume-slider') as HTMLInputElement).disabled).toBe(true)
    useStudio.setState({ agentWork: { editing: [], stopped: null } })
  })

  it('a keyed volume shows its value at the playhead and the slider keys it there', async () => {
    await useStudio.getState().load()
    const st = useStudio.getState()
    const seq = st.sequences.get(seqId)!
    const keyed = { keys: [{ f: 0, v: -12 }, { f: 40, v: 0 }] }
    const tracks = seq.tracks.map((t) => ({ ...t, items: t.items.map((i) => (i.id === 'c1' ? { ...i, volumeDb: keyed } : i)) }))
    useStudio.setState({ sequences: new Map([[seqId, { ...seq, tracks }]]), selection: ['c1'], playhead: 20 })
    render(<Timeline />)
    const slider = screen.getByTestId('volume-slider') as HTMLInputElement
    expect(slider.disabled).toBe(false)
    expect(Number(slider.value)).toBe(-6)
    fireEvent.change(slider, { target: { value: '-3' } })
    fireEvent.pointerUp(slider)
    await waitFor(() => expect(posts.some((p) => p.url === '/api/ops')).toBe(true))
    expect(posts.at(-1)!.body.ops).toEqual([{ op: 'setItem', sequence: seqId, item: 'c1', patch: { volumeDb: { keys: [{ f: 0, v: -12 }, { f: 20, v: -3 }, { f: 40, v: 0 }] } }, expect: 3 }])
  })

  it('touching the volume slider without moving it sends nothing, even where it cannot show the value exactly', async () => {
    await useStudio.getState().load()
    const st = useStudio.getState()
    const seq = st.sequences.get(seqId)!
    // At frame 20: -80 dB (below the slider's end), then -5.7 dB (between its 0.5 dB steps).
    for (const keys of [[{ f: 0, v: -80 }, { f: 40, v: -80 }], [{ f: 0, v: -11.4 }, { f: 40, v: 0 }]]) {
      cleanup()
      posts.length = 0
      const tracks = seq.tracks.map((t) => ({ ...t, items: t.items.map((i) => (i.id === 'c1' ? { ...i, volumeDb: { keys } } : i)) }))
      useStudio.setState({ sequences: new Map([[seqId, { ...seq, tracks }]]), selection: ['c1'], playhead: 20 })
      render(<Timeline />)
      const slider = screen.getByTestId('volume-slider')
      fireEvent.pointerUp(slider)
      fireEvent.keyUp(slider, { key: 'Tab' })
      await new Promise((r) => setTimeout(r, 20))
      expect(posts.filter((p) => p.url === '/api/ops')).toEqual([])
    }
  })

  it('while an agent works, the playhead still moves and clips can still be selected, but not dragged', async () => {
    // jsdom has no PointerEvent: a MouseEvent carries the coordinates.
    if (!('PointerEvent' in globalThis)) (globalThis as any).PointerEvent = class extends MouseEvent {}
    await useStudio.getState().load()
    useStudio.setState({ agentWork: { editing: [{ actor: 'Claude', runId: 'r1', description: 'Cut', sinceSec: 1 }], stopped: null }, playhead: 0, selection: [] })
    render(<Timeline />)
    const canvas = screen.getByTestId('timeline').querySelector('canvas')!
    canvas.getBoundingClientRect = () => ({ left: 0, top: 0, width: 800, height: 200, right: 800, bottom: 200, x: 0, y: 0, toJSON: () => ({}) })
    // The ruler moves the playhead.
    fireEvent.pointerDown(canvas, { clientX: 40, clientY: 5, pointerId: 1 })
    expect(useStudio.getState().playhead).toBe(40)
    // A clip is selected on click; dragging it does nothing.
    fireEvent.pointerDown(canvas, { clientX: 50, clientY: 22 + 20, pointerId: 1 })
    expect(useStudio.getState().selection).toEqual(['c1'])
    fireEvent.pointerMove(canvas, { clientX: 90, clientY: 42, pointerId: 1 })
    fireEvent.pointerUp(canvas, { clientX: 90, clientY: 42, pointerId: 1 })
    await new Promise((r) => setTimeout(r, 30))
    expect(posts.filter((x) => x.url === '/api/ops' || x.url === '/api/locks')).toEqual([])
    useStudio.setState({ agentWork: { editing: [], stopped: null } })
  })
})

describe('Timeline scroll bars', () => {
  beforeEach(() => {
    HTMLCanvasElement.prototype.getContext = (() => null) as never
    const p = createProject('T')
    useStudio.setState({ project: { ...p.project, assets: {} }, sequences: new Map([[p.sequence.id, p.sequence]]), currentSequence: p.sequence.id } as never)
  })
  it('shows a horizontal and a vertical bar, and scrolling one moves the timeline', () => {
    render(<Timeline />)
    const h = screen.getByTestId('timeline-hscroll')
    const v = screen.getByTestId('timeline-vscroll')
    expect(h).toBeTruthy()
    expect(v).toBeTruthy()
    h.scrollLeft = 120
    fireEvent.scroll(h)
    // The bar's spacer follows the view: scrolled to 120 px at 1 frame/px, the view starts at frame 120.
    expect(Number(screen.getByTestId('timeline').dataset.startFrame)).toBe(120)
  })
})

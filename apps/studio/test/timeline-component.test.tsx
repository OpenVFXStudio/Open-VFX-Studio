import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { createProject, type Op } from '@ovs/project'
import { Timeline } from '../src/timeline/Timeline'
import { useStudio } from '../src/store'
import { startLanguage } from '../src/i18n'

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

  it('an empty timeline says where to drop media on its picture track, clear of the lines between the tracks', async () => {
    await useStudio.getState().load()
    const seq = useStudio.getState().sequences.get(seqId)!
    render(<Timeline />)
    expect(screen.queryByText('Drop media here to start')).toBeNull()
    act(() => useStudio.setState({ sequences: new Map([[seqId, { ...seq, tracks: seq.tracks.map((t) => ({ ...t, items: [] })) } as typeof seq]]), lang: 'en' }))
    const words = screen.getByText('Drop media here to start')
    // The new project's rows: captions (28 px), the picture (60), sound; the ruler (26) is over them.
    expect([words.style.top, words.style.height]).toEqual(['54px', '60px'])
  })

  it('is drawn again when its canvas comes back empty (the graphics process ended and started again)', async () => {
    await useStudio.getState().load()
    render(<Timeline />)
    await new Promise((r) => setTimeout(r, 60))
    const asked = vi.spyOn(HTMLCanvasElement.prototype, 'getContext')
    fireEvent(screen.getByTestId('timeline-canvas'), new Event('contextrestored'))
    await waitFor(() => expect(asked).toHaveBeenCalledWith('2d'))
    asked.mockRestore()
  })

  it('is drawn again when the pictures of a file arrive after its clip was placed', async () => {
    await useStudio.getState().load()
    render(<Timeline />)
    await new Promise((r) => setTimeout(r, 60))
    const asked = vi.spyOn(HTMLCanvasElement.prototype, 'getContext')
    const project = useStudio.getState().project!
    useStudio.setState({ project: { ...project, assets: { a: { ...project.assets.a!, meta: { thumbs: 'cache/thumbs/a.jpg' } } } } })
    await waitFor(() => expect(asked).toHaveBeenCalledWith('2d'))
    asked.mockRestore()
  })

  it('the names on the clips take the letters of the language, as the page does, as soon as it changes', async () => {
    const css = readFileSync(join(__dirname, '../src/styles.css'), 'utf8')
    const style = document.head.appendChild(document.createElement('style'))
    style.textContent = [...css.matchAll(/^:root(?::lang\([\w-]+\))? \{\s+--ui: [^;]+;/gm)].map((m) => `${m[0]} }`).join('\n')
    const fonts: string[] = []
    const ctx = new Proxy({} as Record<string, unknown>, {
      get: (o, k: string) => (k in o ? o[k] : () => ({ width: 10 })),
      set: (o, k: string, v) => ((o[k] = v), k === 'font' && fonts.push(String(v)), true),
    })
    HTMLCanvasElement.prototype.getContext = (() => ctx) as never
    useStudio.setState({ language: 'ko' })
    const stop = startLanguage(useStudio, ['ko-KR'])
    try {
      await useStudio.getState().load()
      render(<Timeline />)
      await waitFor(() => expect(fonts.some((f) => f.includes('Malgun Gothic'))).toBe(true))
      for (const [language, font] of [['ja', 'Yu Gothic UI'], ['zh-Hans', 'Microsoft YaHei UI'], ['zh-Hant', 'Microsoft JhengHei UI']] as const) {
        fonts.length = 0
        useStudio.setState({ language })
        await waitFor(() => expect(fonts.length).toBeGreaterThan(0))
        expect(fonts.some((f) => f.includes(font)), language).toBe(true)
        expect(fonts.some((f) => f.includes('Malgun Gothic')), language).toBe(false)
      }
    } finally {
      stop()
      style.remove()
      useStudio.setState({ language: 'en', lang: 'en' })
      document.documentElement.lang = 'en'
    }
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

  it('what is on a locked track is selected, not edited, and Delete says why', async () => {
    await useStudio.getState().load()
    const seq = useStudio.getState().sequences.get(seqId)!
    const tracks = seq.tracks.map((t, i) => (i === 0 ? { ...t, locked: true as const } : t))
    useStudio.setState({ sequences: new Map([[seqId, { ...seq, tracks }]]), selection: ['c1'], playhead: 40, lang: 'en', toast: null })
    render(<Timeline />)
    const tl = screen.getByTestId('timeline')
    fireEvent.keyDown(tl, { key: 's' })
    fireEvent.keyDown(tl, { key: 'Delete' })
    await new Promise((r) => setTimeout(r, 30))
    expect(posts.filter((p) => p.url === '/api/ops')).toEqual([])
    expect(useStudio.getState().selection).toEqual(['c1'])
    expect(useStudio.getState().toast).toBe('Track V1 is locked.')
  })

  it('a click on a closed group goes to that time and selects what is there; a drag does nothing', async () => {
    if (!('PointerEvent' in globalThis)) (globalThis as any).PointerEvent = class extends MouseEvent {}
    await useStudio.getState().load()
    const seq = useStudio.getState().sequences.get(seqId)!
    const cap = (id: string, start: number) => ({ id, type: 'caption' as const, start, version: 1, duration: 50, text: id, style: 'default' })
    const kept = seq.tracks.filter((t) => t.kind !== 'caption')
    const tracks = [...kept, { id: 'k1', kind: 'caption' as const, name: 'CC', muted: false, items: [cap('a', 0)] }, { id: 'k2', kind: 'caption' as const, name: 'Captions 2', muted: false, items: [cap('b', 100)] }]
    useStudio.setState({ sequences: new Map([[seqId, { ...seq, tracks }]]), playhead: 0, selection: [] })
    render(<Timeline />)
    const canvas = screen.getByTestId('timeline-canvas')
    fireEvent.pointerDown(canvas, { clientX: 120, clientY: 40, pointerId: 1 })
    expect(useStudio.getState()).toMatchObject({ playhead: 120, selection: ['b'] })
    fireEvent.pointerMove(canvas, { clientX: 180, clientY: 40, pointerId: 1 })
    fireEvent.pointerUp(canvas, { clientX: 180, clientY: 40, pointerId: 1 })
    // Between the captions: only the time.
    fireEvent.pointerDown(canvas, { clientX: 80, clientY: 40, pointerId: 1 })
    expect(useStudio.getState()).toMatchObject({ playhead: 80, selection: [] })
    await new Promise((r) => setTimeout(r, 30))
    expect(posts.filter((p) => p.url === '/api/ops' || p.url === '/api/locks')).toEqual([])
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
    fireEvent.pointerDown(canvas, { clientX: 50, clientY: 26 + 28 + 20, pointerId: 1 })
    expect(useStudio.getState().selection).toEqual(['c1'])
    fireEvent.pointerMove(canvas, { clientX: 90, clientY: 26 + 28 + 20, pointerId: 1 })
    fireEvent.pointerUp(canvas, { clientX: 90, clientY: 26 + 28 + 20, pointerId: 1 })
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

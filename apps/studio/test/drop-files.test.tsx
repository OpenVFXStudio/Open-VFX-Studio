// Files dropped from the system's file manager (Explorer, Finder): imported, and on the timeline placed where dropped.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, createEvent, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { createProject, type Asset } from '@ovs/project'
import { dropOps, droppedPaths, useFileDrop } from '../src/dropFiles'
import { MediaPanel } from '../src/panels/MediaPanel'
import { Timeline } from '../src/timeline/Timeline'
import { useStudio } from '../src/store'

const video = (id: string, frames: number): Asset =>
  ({ id, path: `C:/clips/${id}.mp4`, kind: 'video', durationFrames: frames, srcFps: 30, width: 1920, height: 1080, hasAudio: false, vfr: false, proxy: null, meta: {} }) as Asset

describe('dropOps', () => {
  it('puts the dropped clips one after another from the drop point, on the track under the pointer', () => {
    const p = createProject('T')
    const v1 = p.sequence.tracks.find((t) => t.kind === 'video')!
    const ops = dropOps(p.sequence, [video('a', 90), video('b', 60)], 30, { at: 30, track: v1.id })
    const adds = ops.filter((o) => o.op === 'addItem') as { track: string; item: { start: number; asset: string } }[]
    expect(adds.map((o) => [o.item.asset, o.item.start, o.track])).toEqual([
      ['a', 30, v1.id],
      ['b', 120, v1.id],
    ])
  })
})

describe('droppedPaths', () => {
  it('asks the desktop shell for each dropped file\'s path, and has none outside it', () => {
    const files = [{ name: 'a.mp4' }, { name: 'b.mp4' }] as unknown as FileList
    expect(droppedPaths({ files } as unknown as DataTransfer)).toEqual([])
    vi.stubGlobal('ovsDesktop', { shell: 'electron', pathOf: (f: { name: string }) => `C:/clips/${f.name}` })
    expect(droppedPaths({ files } as unknown as DataTransfer)).toEqual(['C:/clips/a.mp4', 'C:/clips/b.mp4'])
    vi.unstubAllGlobals()
  })
})

describe('dropping files on OVS', () => {
  const posts: { url: string; body: any }[] = []
  let core: { project: { assets: Record<string, Asset> }; seq: unknown } = { project: { assets: {} }, seq: null }
  let seqId = ''
  let v1 = ''
  beforeEach(() => {
    posts.length = 0
    HTMLCanvasElement.prototype.getContext = (() => null) as never
    const p = createProject('T')
    seqId = p.sequence.id
    v1 = p.sequence.tracks.find((t) => t.kind === 'video')!.id
    const project = { ...p.project, assets: {} as Record<string, Asset> }
    core = { project, seq: p.sequence }
    useStudio.setState({ project, sequences: new Map([[seqId, p.sequence]]), currentSequence: seqId, tab: 'jobs' } as never)
    vi.stubGlobal('ovsDesktop', { shell: 'electron', pathOf: (f: { name: string }) => `C:/clips/${f.name}` })
    vi.stubGlobal('fetch', async (url: string, init?: { method?: string; body?: string }) => {
      const ok = (v: unknown) => new Response(JSON.stringify(v), { status: 200 })
      if (init?.method === 'POST') {
        const body = JSON.parse(init.body ?? '{}')
        posts.push({ url: String(url), body })
        if (url === '/api/import') {
          const assets = body.paths.map((_p: string, i: number) => video(`as${i}`, 90))
          for (const a of assets) core.project.assets[a.id] = a
          return ok({ assets })
        }
        return ok({ rev: 1, touched: {} })
      }
      if (url === '/api/project') return ok({ dir: '/p', project: core.project, rev: 0 })
      if (String(url).startsWith('/api/sequence/')) return ok({ ...(core.seq as object), rev: 0 })
      return ok({ jobs: [], comments: [], agents: [] })
    })
  })
  afterEach(() => {
    cleanup()
    vi.unstubAllGlobals()
  })
  const files = (...names: string[]) => ({ types: ['Files'], files: names.map((name) => ({ name })), getData: () => '', dropEffect: 'none' })

  it('on the timeline: imports them and places them at the drop point', async () => {
    await useStudio.getState().load()
    render(<Timeline />)
    const tl = screen.getByTestId('timeline')
    fireEvent.drop(tl, { dataTransfer: files('take 1.mp4', 'take 2.mp4'), clientX: 0, clientY: 0 })
    await waitFor(() => expect(posts.some((p) => p.url === '/api/ops')).toBe(true))
    expect(posts[0]).toMatchObject({ url: '/api/import', body: { paths: ['C:/clips/take 1.mp4', 'C:/clips/take 2.mp4'] } })
    const adds = posts.find((p) => p.url === '/api/ops')!.body.ops.filter((o: { op: string }) => o.op === 'addItem')
    expect(adds.map((o: { track: string; item: { asset: string } }) => [o.item.asset, o.track])).toEqual([
      ['as0', v1],
      ['as1', v1],
    ])
  })

  it('anywhere else: imports them into Media and shows the Media tab', async () => {
    function Host() {
      useFileDrop()
      return <div data-testid="elsewhere" />
    }
    render(<Host />)
    fireEvent.drop(screen.getByTestId('elsewhere'), { dataTransfer: files('take 1.mp4') })
    await waitFor(() => expect(useStudio.getState().tab).toBe('media'))
    expect(posts.map((p) => p.url)).toEqual(['/api/import'])
  })

  it('held over the window, the Media panel lights up, empty or not; over the timeline only the timeline does', async () => {
    function Host() {
      useFileDrop()
      return (
        <>
          <div data-testid="elsewhere" />
          <div data-testid="panel"><MediaPanel /></div>
          <Timeline />
        </>
      )
    }
    await useStudio.getState().load()
    render(<Host />)
    const lit = () => screen.getByTestId('panel').firstElementChild!.classList.contains('dropping')
    const else_ = screen.getByTestId('elsewhere')
    const over = (el: Element, dataTransfer: object = files('take 1.mp4')) => fireEvent.dragOver(el, { dataTransfer })
    // jsdom's own event has no relatedTarget.
    const leave = (to: Element | null) => fireEvent(else_, Object.defineProperty(createEvent.dragLeave(else_), 'relatedTarget', { value: to }))
    expect(lit()).toBe(false)
    over(else_)
    expect(lit()).toBe(true)
    over(screen.getByTestId('timeline'))
    expect(lit()).toBe(false)
    over(else_)
    // Out of the window, or Escape: nothing is entered instead.
    leave(screen.getByTestId('timeline'))
    expect(lit()).toBe(true)
    leave(null)
    expect(lit()).toBe(false)
    // What is dragged inside OVS is not a file.
    over(else_, { types: ['text/plain'], files: [], getData: () => '' })
    expect(lit()).toBe(false)
    act(() => useStudio.setState((s) => ({ project: { ...s.project!, assets: { a: video('a', 90) } } })))
    over(else_)
    expect(lit()).toBe(true)
    fireEvent.drop(else_, { dataTransfer: files('take 1.mp4') })
    expect(lit()).toBe(false)
  })

  it('with no project open, makes one of them', async () => {
    useStudio.setState({ project: null } as never)
    function Host() {
      useFileDrop()
      return <div data-testid="elsewhere" />
    }
    render(<Host />)
    fireEvent.drop(screen.getByTestId('elsewhere'), { dataTransfer: files('take 1.mp4') })
    await waitFor(() => expect(posts[0]).toMatchObject({ url: '/api/project/create', body: { files: ['C:/clips/take 1.mp4'] } }))
  })
})
